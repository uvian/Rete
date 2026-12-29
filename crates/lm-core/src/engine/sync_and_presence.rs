use super::*;

impl LimesCore {
    // -----------------------------------------------------------------------
    // 1. One-Time QR Pairing (Stream 0x05, DeviceCert-only) & Device Revocation
    // -----------------------------------------------------------------------

    /// Generates a short-lived one-time `PairingQrPayload` (120s TTL) on the primary desktop device.
    ///
    /// Pairing issues ONLY a signed `DeviceCert` and basic profile metadata—never `user_sk`.
    pub async fn create_pairing_qr(&self) -> Result<PairingQrPayload, CoreError> {
        if !self.has_master_user_key() {
            return Err(CoreError::NotPrimaryDevice);
        }

        let net = self.state.net()?;
        let quic_addr = net.quic_addr();
        let port = quic_addr.port();

        let mut direct_addrs = Vec::new();
        for nic in net.nic_snapshot().nics {
            let addr = SocketAddr::new(IpAddr::V4(nic.ip), port).to_string();
            if !direct_addrs.contains(&addr) {
                direct_addrs.push(addr);
            }
        }
        if direct_addrs.is_empty() {
            let fallback_ip = match quic_addr.ip() {
                IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
                other => other,
            };
            direct_addrs.push(SocketAddr::new(fallback_ip, port).to_string());
        }

        // Attach currently known online dual-homed bridges so cross-subnet Android devices can
        // immediately reach Stream 0x05 via Stream 0x03 E2EE relay even before gossip converges.
        let mut bridge_addrs = Vec::new();
        for peer in net.peers() {
            if peer.is_bridge {
                let s = peer.quic_addr.to_string();
                if !bridge_addrs.contains(&s) {
                    bridge_addrs.push(s);
                }
            }
        }

        let pairing_secret = generate_pairing_secret();
        let expires_at_ms =
            now_unix_ms().saturating_add(self.state.config.pairing_ttl_secs.saturating_mul(1000));

        {
            let mut guard = match self.state.active_pairing.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            *guard = Some(ActivePairingSession {
                pairing_secret: pairing_secret.clone(),
                expires_at_ms,
            });
        }

        let (user_id, device_id, dev_pk) = {
            let id = self
                .state
                .identity
                .read()
                .map_err(|_| CoreError::ShuttingDown)?;
            (id.user_id(), id.device_id(), id.device_cert().dev_pk)
        };

        Ok(PairingQrPayload {
            proto_version: PROTO_VERSION,
            user_id,
            device_id,
            dev_pk,
            direct_addrs,
            bridge_addrs,
            pairing_secret: *pairing_secret,
            expires_at_ms,
        })
    }

    /// Cancels and zeroizes any active unconsumed pairing QR secret.
    pub fn cancel_pairing_qr(&self) {
        if let Ok(mut guard) = self.state.active_pairing.lock() {
            *guard = None;
        }
    }

    /// Scans and executes Stream `0x05` one-time QR pairing from a joining device (Android/Secondary),
    /// adopting ONLY the issued `DeviceCert` + `user_pk` (never holding `user_sk`), updating local
    /// persistence and live network identity, and triggering an immediate same-account history sync.
    pub async fn pair_with_qr(&self, qr: &PairingQrPayload) -> Result<PairingResponse, CoreError> {
        let old_uid = self.user_id();
        let local_did = self.device_id();
        if qr.device_id == local_did {
            return Err(CoreError::PairingRejected(
                "不能绑定本机生成的配对码".to_string(),
            ));
        }
        if qr.user_id == old_uid {
            return Err(CoreError::PairingRejected(
                "本机已属于该账号，无需重复绑定".to_string(),
            ));
        }
        if self.has_master_user_key() {
            let local_did_hex = id_to_hex(&local_did);
            let devices = self
                .state
                .storage
                .list_devices_for_user(id_to_hex(&old_uid))
                .await?;
            if devices
                .iter()
                .any(|d| d.device_id != local_did_hex && !d.is_revoked)
            {
                return Err(CoreError::PairingRejected(
                    "当前主设备名下已绑定其他设备，请先移除下属设备后再加入其他账号".to_string(),
                ));
            }
        }

        if now_unix_ms()
            > qr.expires_at_ms
                .saturating_add(PAIRING_CLIENT_CLOCK_SKEW_MS)
        {
            return Err(CoreError::PairingExpired);
        }

        let request = {
            let id = self
                .state
                .identity
                .read()
                .map_err(|_| CoreError::ShuttingDown)?;
            PairingRequest {
                dev_pk: id.device_keypair().public_key(),
                dev_dh_pk: id.device_keypair().dh_public_key(),
                device_name: id.device_name().to_string(),
                device_type: id.device_type(),
            }
        };

        let direct_addrs: Vec<SocketAddr> = qr
            .direct_addrs
            .iter()
            .filter_map(|s| s.parse().ok())
            .collect();
        let bridge_addrs: Vec<SocketAddr> = qr
            .bridge_addrs
            .iter()
            .filter_map(|s| s.parse().ok())
            .collect();

        let net = self.state.net()?;
        let response = net
            .run_pairing_to_peer(
                qr.device_id,
                qr.dev_pk,
                &direct_addrs,
                &bridge_addrs,
                qr.pairing_secret,
                request,
            )
            .await
            .map_err(|err| match err {
                NetError::PairingRejected(reason) => CoreError::PairingRejected(reason),
                other => CoreError::Net(other),
            })?;

        // Verify cryptographically that the desktop signed a DeviceCert belonging to `qr.user_id`.
        let (cert_uid, _) = verify_device_cert(&response.device_cert)?;
        if cert_uid != qr.user_id {
            return Err(CoreError::PairingRejected(
                "issued DeviceCert user_id did not match QR payload".to_string(),
            ));
        }

        // Adopt paired identity (drops local user_sk -> least-privilege device!).
        let identity_path = self.state.storage.layout().identity_key_path();
        {
            let mut id = self
                .state
                .identity
                .write()
                .map_err(|_| CoreError::ShuttingDown)?;
            id.adopt_paired_cert(
                response.user_pk,
                response.device_cert.clone(),
                response.display_name.clone(),
                response.department.clone(),
                &identity_path,
            )?;
        }

        let new_uid = qr.user_id;
        self.state.register_verified_device_user(local_did, new_uid);
        self.state
            .register_verified_device_user(qr.device_id, new_uid);
        self.state.register_user_pk(new_uid, response.user_pk);

        if let Ok(mut prof) = self.state.profile.write() {
            prof.display_name = response.display_name.clone();
            prof.department = response.department.clone();
            prof.avatar_hash = response.avatar_hash;
            prof.profile_version = 0;
            prof.updated_at_ms = 0;
        }

        let now_ms = now_unix_ms() as i64;
        let uid_hex = id_to_hex(&new_uid);
        let did_hex = id_to_hex(&local_did);
        self.state
            .storage
            .upsert_peer(PeerRecord {
                user_id: uid_hex.clone(),
                display_name: response.display_name.clone(),
                department: response.department.clone(),
                avatar_hash: response.avatar_hash.map(|h| id_to_hex(&h)),
                remark: String::new(),
                status_text: String::new(),
                offline_notice: String::new(),
                profile_version: 0,
                is_blocked: false,
                is_self: true,
                updated_at: 0,
            })
            .await?;

        self.state
            .storage
            .upsert_device(DeviceRecord {
                device_id: did_hex,
                user_id: uid_hex,
                device_name: response.device_cert.device_name.clone(),
                device_type: device_type_to_kind(response.device_cert.device_type),
                pub_key: response.device_cert.dev_pk.to_vec(),
                dh_pub_key: response.device_cert.dev_dh_pk.to_vec(),
                cert_sig: response.device_cert.signature.to_vec(),
                issued_at: response.device_cert.issued_at as i64,
                is_revoked: false,
                last_seen_at: now_ms,
            })
            .await?;

        if old_uid != new_uid {
            let old_uid_hex = id_to_hex(&old_uid);
            if let Some(mut old_peer) = self.state.storage.get_peer(old_uid_hex.clone()).await?
                && old_peer.is_self
            {
                old_peer.is_self = false;
                self.state.storage.upsert_peer(old_peer).await?;
                if let Err(err) = self.state.storage.remove_contact(old_uid_hex, false).await {
                    warn!(%err, "failed removing stale old self contact after pairing");
                }
            }
        }

        // Update live UDP beacons and Stream 0x01 control profile immediately.
        net.adopt_paired_identity(
            new_uid,
            response.device_cert.clone(),
            response.display_name.clone(),
            response.department.clone(),
        );
        let _ = self.state.refresh_primary_device_flag().await;

        self.state.emit(CoreEvent::DevicePaired {
            user_id: new_uid,
            device_id: local_did,
            device_name: response.device_cert.device_name.clone(),
            device_type: response.device_cert.device_type,
        });

        // Catch up history & full profile asynchronously so pairing returns immediately once
        // the paired identity and DeviceCert are persisted.
        let bg_state = Arc::clone(&self.state);
        let peer_device_id = qr.device_id;
        let peer_dev_pk = qr.dev_pk;
        tokio::spawn(async move {
            if let Err(err) = sync_with_own_device_inner(&bg_state, peer_device_id).await {
                debug!(%err, "route-based post-pairing sync unavailable yet; trying direct QR addr");
                for addr in &direct_addrs {
                    if sync_with_own_device_at_inner(
                        &bg_state,
                        *addr,
                        Some(peer_dev_pk),
                        peer_device_id,
                    )
                    .await
                    .is_ok()
                    {
                        break;
                    }
                }
            }
            let _ = pull_peer_profile_inner(&bg_state, peer_device_id, true).await;
            push_multi_device_file_policy_to_device(Arc::clone(&bg_state), peer_device_id).await;
            push_multi_device_file_policy_to_own_devices(bg_state).await;
        });

        Ok(response)
    }

    /// Signs and broadcasts a `DeviceRevocation` notice invalidating a lost/compromised device.
    pub async fn revoke_device(
        &self,
        revoked_device_id: DeviceId,
    ) -> Result<DeviceRevocation, CoreError> {
        let now_ms = now_unix_ms();
        let rev = {
            let id = self
                .state
                .identity
                .read()
                .map_err(|_| CoreError::ShuttingDown)?;
            let user_kp = id.user_keypair()?;
            user_kp.sign_device_revocation(revoked_device_id, now_ms)?
        };

        if let Ok(mut set) = self.state.revoked_devices.write() {
            set.insert(revoked_device_id);
        }
        let _ = self
            .state
            .storage
            .revoke_device(id_to_hex(&revoked_device_id))
            .await?;
        let _ = self.state.refresh_primary_device_flag().await;

        let local_uid = self.user_id();
        self.state.emit(CoreEvent::DeviceRevoked {
            user_id: local_uid,
            device_id: revoked_device_id,
        });

        // Broadcast revocation to all currently reachable peers so they immediately refuse that device.
        if let Ok(net) = self.state.net() {
            for route in net.routes() {
                if route.device_id != revoked_device_id {
                    let _ = net
                        .send_control_frame_to_peer(
                            route.device_id,
                            ControlFrame::DeviceRevocation(rev.clone()),
                            false,
                        )
                        .await;
                }
            }
        }

        Ok(rev)
    }

    // -----------------------------------------------------------------------
    // 2. Same-Account Incremental Sync & Stream 0x04 Ephemeral Clipboard/Typing
    // -----------------------------------------------------------------------

    /// Pulls incremental history (`SyncScope::SelfAccount` with 10-minute clock-skew overlap)
    /// from another verified own device reachable via `RouteTable`.
    pub async fn sync_with_own_device(
        &self,
        peer_device_id: DeviceId,
    ) -> Result<SyncReport, CoreError> {
        sync_with_own_device_inner(&self.state, peer_device_id).await
    }

    /// Pulls incremental same-account history from a specific socket address (direct fallback).
    pub async fn sync_with_own_device_at(
        &self,
        addr: SocketAddr,
        expected_dev_pk: Option<PublicKeyBytes>,
        peer_device_id: DeviceId,
    ) -> Result<SyncReport, CoreError> {
        sync_with_own_device_at_inner(&self.state, addr, expected_dev_pk, peer_device_id).await
    }

    /// Pulls incremental history from all currently online own devices.
    pub async fn sync_same_account(&self) -> Result<SyncReport, CoreError> {
        let mut total = SyncReport {
            messages_inserted: 0,
            receipts_recorded: 0,
            recalls_applied: 0,
            batches: 0,
        };
        for did in self.state.own_other_online_devices() {
            if let Ok(rep) = sync_with_own_device_inner(&self.state, did).await {
                total.messages_inserted += rep.messages_inserted;
                total.receipts_recorded += rep.receipts_recorded;
                total.recalls_applied += rep.recalls_applied;
                total.batches += rep.batches;
            }
        }
        Ok(total)
    }

    /// Updates the team isolation passphrase (`network_id`), immediately applying
    /// `BLAKE3("limes-net:" || network_id)` across UDP discovery & QUIC Stream `0x01`.
    pub fn set_network_id(&self, network_id: String) {
        let hash = derive_network_hash(&network_id);
        if let Ok(mut id_guard) = self.state.network_id.write() {
            *id_guard = network_id;
        }
        if let Ok(mut h_guard) = self.state.network_hash.write() {
            *h_guard = hash;
        }
        if let Ok(net) = self.state.net() {
            net.update_network_hash(hash);
        }
    }

    pub fn network_id(&self) -> String {
        self.state
            .network_id
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Blocks or unblocks a colleague locally (`peers.is_blocked`), immediately enforcing rejection
    /// on Stream `0x01` handshakes, Stream `0x02` file offers, Stream `0x04` frames, and Nudges.
    pub async fn set_peer_blocked(&self, user_id: UserId, blocked: bool) -> Result<(), CoreError> {
        let now_ms = now_unix_ms() as i64;
        let uid_hex = id_to_hex(&user_id);
        if self
            .state
            .storage
            .get_peer(uid_hex.clone())
            .await?
            .is_none()
        {
            self.state
                .storage
                .upsert_peer(PeerRecord {
                    user_id: uid_hex.clone(),
                    display_name: uid_hex.chars().take(12).collect(),
                    department: String::new(),
                    avatar_hash: None,
                    remark: String::new(),
                    status_text: String::new(),
                    offline_notice: String::new(),
                    profile_version: 0,
                    is_blocked: blocked,
                    is_self: false,
                    updated_at: now_ms,
                })
                .await?;
        } else {
            self.state
                .storage
                .set_peer_blocked(uid_hex, blocked, now_ms)
                .await?;
        }

        if let Ok(mut set) = self.state.blocked_users.write() {
            if blocked {
                set.insert(user_id);
            } else {
                set.remove(&user_id);
            }
        }
        Ok(())
    }

    pub fn is_peer_blocked(&self, user_id: UserId) -> bool {
        self.state.is_user_blocked(&user_id)
    }

    /// Removes a non-self contact from local persistence (`peers`, `devices`, and optionally its
    /// `dm:<uid>` conversation + messages), evicts all of its in-memory routes / QUIC connections
    /// / caches, and broadcasts [`CoreEvent::ContactRemoved`].
    pub async fn remove_contact(
        &self,
        user_id: UserId,
        delete_chat_history: bool,
    ) -> Result<bool, CoreError> {
        if user_id == self.user_id() {
            return Err(CoreError::InvalidArgument(
                "cannot remove local self contact".to_string(),
            ));
        }

        let uid_hex = id_to_hex(&user_id);
        let mut device_ids: std::collections::HashSet<DeviceId> = std::collections::HashSet::new();

        if let Ok(devices) = self
            .state
            .storage
            .list_devices_for_user(uid_hex.clone())
            .await
        {
            for dev in devices {
                if let Ok(did) = hex_to_id(&dev.device_id) {
                    device_ids.insert(did);
                }
            }
        }
        if let Ok(map) = self.state.device_to_user.read() {
            for (&did, &uid) in map.iter() {
                if uid == user_id {
                    device_ids.insert(did);
                }
            }
        }
        if let Ok(map) = self.state.verified_device_to_user.read() {
            for (&did, &uid) in map.iter() {
                if uid == user_id {
                    device_ids.insert(did);
                }
            }
        }
        if let Ok(net) = self.state.net() {
            for route in net.routes() {
                if route.user_id == user_id {
                    device_ids.insert(route.device_id);
                }
            }
        }

        if delete_chat_history {
            let conv_id = dm_conv_id(&user_id);
            cancel_and_cleanup_transfers_for_conv(&self.state, &conv_id).await;
            crate::burn::cleanup_burn_media_for_conv(&self.state, &conv_id).await;
        }
        let removed = self
            .state
            .storage
            .remove_contact(uid_hex, delete_chat_history)
            .await?;

        if let Ok(mut set) = self.state.blocked_users.write() {
            set.remove(&user_id);
        }
        if let Ok(mut map) = self.state.peer_user_pks.write() {
            map.remove(&user_id);
        }
        if let Ok(mut map) = self.state.device_to_user.write() {
            map.retain(|did, uid| *uid != user_id && !device_ids.contains(did));
        }
        if let Ok(mut map) = self.state.verified_device_to_user.write() {
            map.retain(|did, uid| *uid != user_id && !device_ids.contains(did));
        }
        if let Ok(mut map) = self.state.nudge_sent_cooldown.lock() {
            map.remove(&user_id);
        }
        if let Ok(mut map) = self.state.nudge_recv_cooldown.lock() {
            map.remove(&user_id);
        }
        if let Ok(mut map) = self.state.auto_reply_cooldown.lock() {
            map.remove(&user_id);
        }

        let mut share_changed = false;
        if let Ok(mut share_mgr) = self.state.share_manager.lock() {
            for did in &device_ids {
                if share_mgr.remove_remote_device(did) {
                    share_changed = true;
                }
            }
        }

        if let Ok(net) = self.state.net() {
            for did in &device_ids {
                net.evict_peer(did).await;
            }
        }

        if share_changed {
            self.state.emit(CoreEvent::RemoteShareCabinetsUpdated);
        }
        if removed || !device_ids.is_empty() || delete_chat_history {
            self.state.emit(CoreEvent::ContactRemoved {
                user_id,
                deleted_chat_history: delete_chat_history,
            });
        }

        Ok(removed)
    }

    // -----------------------------------------------------------------------
    // 9. Presence, Profile / Status Text / Offline Notice Pre-Sync & Auto-Reply
    // -----------------------------------------------------------------------

    pub fn presence(&self) -> PresenceStatus {
        self.state.local_presence()
    }

    /// Updates local presence (`Online` / `Busy` / `Away` / `DoNotDisturb`), updates UDP beacons
    /// & Stream `0x01` profile, and pushes `ProfileSync` to online peers.
    pub async fn set_presence(&self, presence: PresenceStatus) -> Result<(), CoreError> {
        let now_ms = now_unix_ms().max(1);
        let ver = {
            let mut prof = self
                .state
                .profile
                .write()
                .map_err(|_| CoreError::ShuttingDown)?;
            prof.presence = presence;
            prof.profile_version = prof.profile_version.saturating_add(1);
            prof.updated_at_ms = now_ms.max(prof.updated_at_ms.saturating_add(1));
            prof.profile_version
        };
        if let Ok(net) = self.state.net() {
            net.update_local_profile(|p| {
                p.presence = presence;
                p.profile_version = ver;
            });
            net.update_discovery_profile(|p| {
                p.presence = presence;
                p.profile_version = ver;
            });
        }
        self.state.emit(CoreEvent::PresenceChanged { presence });
        push_profile_to_online_peers(&self.state, false).await;
        Ok(())
    }

    /// Updates local profile metadata (`display_name`, `department`, `status_text`,
    /// `offline_notice`, optional avatar), persists to SQLite/CAS, increments `profile_version`,
    /// refreshes UDP beacons, and pre-syncs `ProfileSync` to all currently online peers.
    ///
    /// Pass `avatar_bytes = Some(non_empty)` to replace the avatar (stored in pinned CAS),
    /// `avatar_bytes = Some(Vec::new())` to clear the custom avatar back to default initials,
    /// or `avatar_bytes = None` to keep the current avatar unchanged.
    pub async fn update_profile(
        &self,
        display_name: Option<String>,
        department: Option<String>,
        status_text: Option<String>,
        offline_notice: Option<String>,
        avatar_bytes: Option<Vec<u8>>,
    ) -> Result<ProfileSync, CoreError> {
        let now_ms = now_unix_ms() as i64;
        let avatar_update = match avatar_bytes {
            Some(bytes) if bytes.is_empty() => Some(None),
            Some(bytes) => {
                if bytes.len() > MAX_AVATAR_BYTES {
                    return Err(CoreError::InvalidArgument(
                        "avatar exceeds 512 KiB size limit".to_string(),
                    ));
                }
                let mime = detect_avatar_mime(&bytes).to_string();
                let (cas_rec, _) = self
                    .state
                    .storage
                    .put_cas_object(bytes, mime, true, now_ms)
                    .await?;
                Some(Some(hex_to_id(&cas_rec.hash)?))
            }
            None => None,
        };
        let include_avatar_bytes = matches!(avatar_update, Some(Some(_)));

        let updated_snap = {
            let mut prof = self
                .state
                .profile
                .write()
                .map_err(|_| CoreError::ShuttingDown)?;
            if let Some(dn) = display_name {
                prof.display_name = dn;
            }
            if let Some(dept) = department {
                prof.department = dept;
            }
            if let Some(st) = status_text {
                prof.status_text = st;
            }
            if let Some(notice) = offline_notice {
                prof.offline_notice = notice;
            }
            if let Some(next_hash) = avatar_update {
                prof.avatar_hash = next_hash;
            }
            prof.profile_version = prof.profile_version.saturating_add(1);
            prof.updated_at_ms = (now_ms.max(1) as u64).max(prof.updated_at_ms.saturating_add(1));
            prof.clone()
        };

        // Validate wire bounds before persisting/broadcasting.
        let sync_frame = self.state.build_profile_sync(false).await;
        sync_frame.validate()?;

        let uid_hex = id_to_hex(&self.user_id());
        self.state
            .storage
            .update_peer_profile(
                uid_hex,
                updated_snap.display_name.clone(),
                updated_snap.department.clone(),
                updated_snap.avatar_hash.map(|h| id_to_hex(&h)),
                updated_snap.status_text.clone(),
                updated_snap.offline_notice.clone(),
                updated_snap.profile_version as i64,
                updated_snap.updated_at_ms as i64,
            )
            .await?;

        if let Ok(mut id) = self.state.identity.write() {
            id.update_profile_names(
                updated_snap.display_name.clone(),
                updated_snap.department.clone(),
            );
            let _ = id.save_atomic(&self.state.storage.layout().identity_key_path());
        }

        if let Ok(net) = self.state.net() {
            net.update_local_profile(|p| {
                p.profile_version = updated_snap.profile_version;
            });
            net.update_discovery_profile(|p| {
                p.display_name = updated_snap.display_name.clone();
                p.department = updated_snap.department.clone();
                p.status_text = updated_snap.status_text.clone();
                p.profile_version = updated_snap.profile_version;
            });
            if net.nic_snapshot().is_bridge {
                net.trigger_gossip();
            }
        }

        self.state.emit(CoreEvent::SelfProfileUpdated {
            display_name: updated_snap.display_name,
            department: updated_snap.department,
            avatar_hash: updated_snap.avatar_hash.map(|h| id_to_hex(&h)),
            status_text: updated_snap.status_text,
            offline_notice: updated_snap.offline_notice,
            profile_version: updated_snap.profile_version,
            updated_at_ms: updated_snap.updated_at_ms,
        });

        let failed_devices = push_profile_to_online_peers(&self.state, include_avatar_bytes).await;
        if !failed_devices.is_empty() {
            let retry_state = Arc::clone(&self.state);
            let mut pending = failed_devices;
            tokio::spawn(async move {
                for delay_secs in PROFILE_PUSH_RETRY_DELAYS_SECS {
                    if pending.is_empty() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_secs(delay_secs)).await;
                    let Ok(net) = retry_state.net() else {
                        break;
                    };
                    let online_routes: HashMap<DeviceId, UserId> = net
                        .routes()
                        .into_iter()
                        .map(|r| (r.device_id, r.user_id))
                        .collect();
                    let still_online: Vec<DeviceId> = pending
                        .into_iter()
                        .filter(|did| {
                            online_routes.get(did).is_some_and(|uid| {
                                !retry_state.is_user_blocked(uid)
                                    && !retry_state.is_device_revoked(did)
                            })
                        })
                        .collect();
                    if still_online.is_empty() {
                        break;
                    }
                    pending =
                        push_profile_to_targets(&retry_state, still_online, include_avatar_bytes)
                            .await;
                }
            });
        }
        Ok(sync_frame)
    }

    /// Explicitly pulls `ProfileSync` from `peer_device_id` via `ProfileRequest`.
    pub async fn pull_peer_profile(
        &self,
        peer_device_id: DeviceId,
        need_avatar: bool,
    ) -> Result<ProfileSync, CoreError> {
        pull_peer_profile_inner(&self.state, peer_device_id, need_avatar).await
    }

    /// Updates away/busy/DND automatic reply settings (600s default cooldown, strict anti-loop).
    pub fn set_auto_reply(&self, config: AutoReplyConfig) {
        if let Ok(mut guard) = self.state.auto_reply_cfg.write() {
            *guard = config;
        }
    }

    pub fn auto_reply_config(&self) -> AutoReplyConfig {
        self.state
            .auto_reply_cfg
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Dynamically toggles whether incoming Nudges are accepted and updates capability flags.
    pub fn set_allow_nudge(&self, allow: bool) {
        self.state.allow_nudge.store(allow, Ordering::Release);
        if let Ok(net) = self.state.net() {
            net.update_local_profile(|p| {
                if allow {
                    p.capability_flags |= CAP_NUDGE;
                } else {
                    p.capability_flags &= !CAP_NUDGE;
                }
            });
            net.update_discovery_profile(|p| {
                if allow {
                    p.capability_flags |= CAP_NUDGE;
                } else {
                    p.capability_flags &= !CAP_NUDGE;
                }
            });
        }
    }

    pub fn allow_nudge(&self) -> bool {
        self.state.allow_nudge.load(Ordering::Acquire)
    }

    /// Dynamically toggles whether read receipts are broadcast to peers.
    pub fn set_send_read_receipts(&self, enabled: bool) {
        self.state
            .send_read_receipts
            .store(enabled, Ordering::Release);
    }

    pub fn send_read_receipts(&self) -> bool {
        self.state.send_read_receipts.load(Ordering::Acquire)
    }

    /// Dynamically updates desktop file auto-accept threshold policy.
    pub fn set_desktop_file_policy(
        &self,
        desktop_auto_accept_max_mb: u64,
        desktop_auto_accept_all: bool,
    ) {
        if let Ok(mut guard) = self.state.file_policy.write() {
            guard.desktop_auto_accept_max_mb = desktop_auto_accept_max_mb;
            guard.desktop_auto_accept_all = desktop_auto_accept_all;
        }
    }

    /// Returns a snapshot of the persisted/synced multi-device incoming file routing policy.
    pub fn get_multi_device_file_policy(&self) -> MultiDeviceFileSettingsConfig {
        self.state.get_multi_device_file_policy()
    }

    /// Computes and refreshes the active primary device for the local account.
    pub async fn effective_primary_device_id(&self) -> Option<DeviceId> {
        self.state.refresh_primary_device_flag().await
    }

    /// Updates, persists, refreshes `CAP_PRIMARY_DEVICE`, and broadcasts the same-account
    /// multi-device incoming file routing policy (LWW `updated_at_ms`).
    pub async fn update_multi_device_file_policy(
        &self,
        mode: MultiDeviceFileMode,
        primary_device_id: Option<DeviceId>,
        per_device_auto_receive: BTreeMap<DeviceId, bool>,
    ) -> Result<MultiDeviceFileSettingsConfig, CoreError> {
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let local_uid_hex = id_to_hex(&local_uid);

        if let Some(target_primary) = primary_device_id {
            if self
                .state
                .is_device_revoked_for_user(&local_uid, &target_primary)
            {
                return Err(CoreError::InvalidArgument(
                    "不能将已吊销设备设为主设备".to_string(),
                ));
            }
            let belongs_to_self = target_primary == local_did
                || self.state.verified_user_for_device(&target_primary) == Some(local_uid)
                || self
                    .state
                    .storage
                    .get_device(id_to_hex(&target_primary))
                    .await?
                    .is_some_and(|d| {
                        !d.is_revoked && d.user_id.eq_ignore_ascii_case(&local_uid_hex)
                    });
            if !belongs_to_self {
                return Err(CoreError::InvalidArgument(
                    "指定的主设备不属于当前账号或尚未完成配对验证".to_string(),
                ));
            }
        }

        let mut normalized_overrides: BTreeMap<String, bool> = BTreeMap::new();
        for (did, enabled) in per_device_auto_receive {
            if self.state.is_device_revoked_for_user(&local_uid, &did) {
                continue;
            }
            let canon = id_to_hex(&did);
            if normalized_overrides.len() < MAX_MULTI_DEVICE_POLICY_ENTRIES
                || normalized_overrides.contains_key(&canon)
            {
                normalized_overrides.insert(canon, enabled);
            }
        }

        let prev_ts = self.state.get_multi_device_file_policy().updated_at_ms;
        let updated_at_ms = now_unix_ms().max(prev_ts.saturating_add(1));
        let policy = MultiDeviceFileSettingsConfig {
            mode,
            primary_device_id: primary_device_id.map(|d| id_to_hex(&d)),
            per_device_auto_receive: normalized_overrides,
            updated_at_ms,
        };

        let mut cfg = self.state.storage.load_config()?;
        cfg.multi_device_file = policy.clone();
        self.state.storage.save_config(&cfg)?;

        if let Ok(mut guard) = self.state.multi_device_file_policy.write() {
            *guard = policy.clone();
        }
        let effective_primary_device_id = self.state.refresh_primary_device_flag().await;
        self.state.emit(CoreEvent::MultiDeviceFilePolicyUpdated {
            policy: policy.clone(),
            effective_primary_device_id,
        });

        let st_bg = Arc::clone(&self.state);
        tokio::spawn(async move {
            push_multi_device_file_policy_to_own_devices(st_bg).await;
        });

        Ok(policy)
    }

    /// Dynamically updates the active file receive root directory for subsequent incoming transfers.
    pub fn set_recv_root(&self, new_root: PathBuf) {
        if let Ok(net) = self.state.net() {
            net.set_recv_root(new_root);
        }
    }

    // -----------------------------------------------------------------------
    // 10. Client Access Password (App Lock) + 24-Char One-Time Recovery Code
    // -----------------------------------------------------------------------

    pub fn app_lock_status(&self) -> AppLockStatus {
        let enabled = storage_is_app_lock_enabled(&self.state.storage.layout().app_lock_path());
        let locked = enabled && self.state.app_locked.load(Ordering::Acquire);
        AppLockStatus { enabled, locked }
    }

    /// Enables or updates the client App Lock password (Argon2id salted hash), returning the
    /// one-time 24-character recovery code (`XXXX-XXXX-XXXX-XXXX-XXXX-XXXX`).
    pub async fn setup_app_lock(&self, password: String) -> Result<Zeroizing<String>, CoreError> {
        let path = self.state.storage.layout().app_lock_path();
        let code = tokio::task::spawn_blocking(move || storage_setup_app_lock(&path, &password))
            .await
            .map_err(|e| CoreError::TaskJoin(e.to_string()))??;

        // Freshly configured lock starts unlocked until the user locks or idle timeout fires.
        self.state.app_locked.store(false, Ordering::Release);
        self.state.emit(CoreEvent::AppLockChanged {
            enabled: true,
            locked: false,
        });
        Ok(code)
    }

    /// Locks the client UI while keeping `LimesCore` background discovery, message reception,
    /// file transfer, and dual-homed relay running uninterrupted.
    pub fn lock_app(&self) -> Result<(), CoreError> {
        if !storage_is_app_lock_enabled(&self.state.storage.layout().app_lock_path()) {
            return Err(CoreError::AppLockNotConfigured);
        }
        self.state.app_locked.store(true, Ordering::Release);
        self.state.emit(CoreEvent::AppLockChanged {
            enabled: true,
            locked: true,
        });
        Ok(())
    }

    /// Verifies `password` against the Argon2id hash and unlocks the UI if valid.
    pub async fn unlock_app(&self, password: String) -> Result<bool, CoreError> {
        let path = self.state.storage.layout().app_lock_path();
        let ok = tokio::task::spawn_blocking(move || storage_verify_app_lock(&path, &password))
            .await
            .map_err(|e| CoreError::TaskJoin(e.to_string()))?
            .map_err(map_app_lock_err)?;

        if ok {
            self.state.app_locked.store(false, Ordering::Release);
            self.state.emit(CoreEvent::AppLockChanged {
                enabled: true,
                locked: false,
            });
        }
        Ok(ok)
    }

    /// Disables App Lock after verifying `current_password`.
    pub async fn disable_app_lock(&self, current_password: String) -> Result<bool, CoreError> {
        let path = self.state.storage.layout().app_lock_path();
        let ok =
            tokio::task::spawn_blocking(move || storage_disable_app_lock(&path, &current_password))
                .await
                .map_err(|e| CoreError::TaskJoin(e.to_string()))?
                .map_err(map_app_lock_err)?;

        if ok {
            self.state.app_locked.store(false, Ordering::Release);
            self.state.emit(CoreEvent::AppLockChanged {
                enabled: false,
                locked: false,
            });
        }
        Ok(ok)
    }

    /// Resets App Lock offline using the one-time 24-character recovery code without touching
    /// any chat history. If `new_password` is `Some`, rotates to a fresh one-time recovery code.
    pub async fn reset_app_lock_with_recovery_code(
        &self,
        recovery_code: String,
        new_password: Option<String>,
    ) -> Result<AppLockResetResult, CoreError> {
        let path = self.state.storage.layout().app_lock_path();
        let res = tokio::task::spawn_blocking(move || {
            storage_reset_app_lock(&path, &recovery_code, new_password.as_deref())
        })
        .await
        .map_err(|e| CoreError::TaskJoin(e.to_string()))?
        .map_err(map_app_lock_err)?;

        match res {
            None => Ok(AppLockResetResult {
                valid: false,
                new_recovery_code: None,
            }),
            Some(new_code) => {
                let enabled = new_code.is_some();
                self.state.app_locked.store(false, Ordering::Release);
                self.state.emit(CoreEvent::AppLockChanged {
                    enabled,
                    locked: false,
                });
                Ok(AppLockResetResult {
                    valid: true,
                    new_recovery_code: new_code,
                })
            }
        }
    }

    // -----------------------------------------------------------------------
    // 11. V1.1-A LAN P2P Ed25519 Signed Auto-Update

    // -----------------------------------------------------------------------
    // LAN Clock Monitoring & Controlled Calibration (Stream 0x04)
    // -----------------------------------------------------------------------

    /// Returns the effective local clock authority snapshot evaluated at the current epoch time.
    pub fn local_clock_authority(&self) -> LocalClockAuthority {
        self.state.local_clock_authority()
    }

    /// Updates local OS clock provenance (e.g., `w32tm` inspection) and optional L1 manual
    /// reference toggle without modifying system time.
    pub fn set_local_clock_authority(
        &self,
        os_source_kind: ClockSourceKind,
        is_domain_joined: bool,
        manual_reference: Option<bool>,
    ) -> LocalClockAuthority {
        self.state
            .set_local_clock_authority(os_source_kind, is_domain_joined, manual_reference)
    }

    /// Records a successful user-confirmed local clock calibration timestamp, temporarily
    /// upgrading an `LocalCmos` L4 desktop to `LanCalibrated` L3 for 24 hours.
    pub fn mark_clock_calibrated(&self, calibrated_at_ms: u64) -> LocalClockAuthority {
        self.state.mark_clock_calibrated(calibrated_at_ms)
    }

    /// Probes all reachable online LAN peers over Stream `0x04` using four-timestamp SNTP-style
    /// frames (`3` samples per peer, `1500ms` timeout per sample), silently skipping unsupported
    /// older peers, and evaluates anti-drift consensus strictly over trusted higher-stratum peers.
    pub async fn probe_lan_clocks(
        &self,
        trusted_device_ids: Vec<DeviceId>,
    ) -> Result<ClockProbeReport, CoreError> {
        static PROBE_NONCE_SEQ: AtomicU64 = AtomicU64::new(1);

        let net = self.state.net()?;
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let local_authority = self.state.local_clock_authority();
        let trusted_set: HashSet<DeviceId> = trusted_device_ids.into_iter().collect();

        let mut seen = HashSet::new();
        let mut target_routes = Vec::new();
        for route in net.routes() {
            if route.device_id == local_did
                || !seen.insert(route.device_id)
                || self.state.is_device_revoked(&route.device_id)
                || self.state.is_user_blocked(&route.user_id)
            {
                continue;
            }
            target_routes.push(route);
        }

        let mut join_set = tokio::task::JoinSet::new();
        for route in target_routes {
            let state = Arc::clone(&self.state);
            let net = Arc::clone(&net);
            let is_explicitly_trusted = trusted_set.contains(&route.device_id);
            join_set.spawn(async move {
                let is_own_device = state
                    .is_verified_same_account_device(&route.device_id, &local_uid)
                    .await;
                let is_trusted = is_own_device || is_explicitly_trusted;
                let mut samples: Vec<ClockSample> = Vec::with_capacity(CLOCK_PROBE_SAMPLES);
                let mut observed_stratum: Option<u8> = None;
                let mut observed_source: Option<ClockSourceKind> = None;

                for _ in 0..CLOCK_PROBE_SAMPLES {
                    let t1 = now_unix_ms();
                    let nonce = PROBE_NONCE_SEQ
                        .fetch_add(1, Ordering::Relaxed)
                        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                        ^ t1;
                    let req = EphemeralFrame::ClockProbeRequest {
                        nonce,
                        client_send_ms: t1,
                    };
                    let res = tokio::time::timeout(
                        Duration::from_millis(CLOCK_PROBE_TIMEOUT_MS),
                        net.send_ephemeral_to_peer(route.device_id, req, true),
                    )
                    .await;
                    let t4 = now_unix_ms();

                    match res {
                        Ok(Ok(Some(EphemeralFrame::ClockProbeResponse {
                            nonce: r_nonce,
                            client_send_ms: r_t1,
                            server_recv_ms: t2,
                            server_send_ms: t3,
                            stratum,
                            source_kind,
                        }))) if r_nonce == nonce && r_t1 == t1 && stratum > 0 => {
                            observed_stratum = Some(stratum);
                            observed_source = Some(source_kind);
                            if let Some(sample) = compute_ntp_sample(t1, t2, t3, t4) {
                                samples.push(sample);
                            }
                        }
                        // Unsupported older peers, closed streams, decode failures, or timeouts
                        // are silently skipped without blocking the rest of the scan.
                        Ok(Ok(_)) | Ok(Err(_)) | Err(_) => {
                            if samples.is_empty() {
                                break;
                            }
                        }
                    }
                }

                let rejected_sample_count = samples
                    .iter()
                    .filter(|s| s.rtt_ms > MAX_ACCEPTABLE_RTT_MS)
                    .count();
                let aggregated = aggregate_peer_samples(&samples);
                let supported = observed_stratum.is_some();
                let eligible_as_reference = is_trusted
                    && aggregated.is_some()
                    && observed_stratum.is_some_and(|s| s > 0 && s < local_authority.stratum);

                let device_type = match route.device_type {
                    DeviceType::Desktop => "desktop",
                    DeviceType::Android => "android",
                }
                .to_string();

                let measurement = PeerClockMeasurement {
                    user_id: id_to_hex(&route.user_id),
                    device_id: id_to_hex(&route.device_id),
                    display_name: route.display_name,
                    device_name: route.device_name,
                    device_type,
                    is_own_device,
                    is_trusted,
                    supported,
                    stratum: observed_stratum,
                    source_kind: observed_source,
                    offset_ms: aggregated.map(|s| s.offset_ms),
                    rtt_ms: aggregated.map(|s| s.rtt_ms),
                    sample_count: samples.len(),
                    rejected_sample_count,
                    eligible_as_reference,
                };

                let consensus_input = match (aggregated, observed_stratum, observed_source) {
                    (Some(agg), Some(stratum), Some(source_kind)) => Some(ClockPeerInput {
                        device_id: measurement.device_id.clone(),
                        stratum,
                        source_kind,
                        offset_ms: agg.offset_ms,
                        rtt_ms: agg.rtt_ms,
                        is_own_device,
                        is_explicitly_trusted,
                    }),
                    _ => None,
                };

                (measurement, consensus_input)
            });
        }

        let mut peers = Vec::new();
        let mut inputs = Vec::new();
        while let Some(joined) = join_set.join_next().await {
            if let Ok((measurement, maybe_input)) = joined {
                peers.push(measurement);
                if let Some(input) = maybe_input {
                    inputs.push(input);
                }
            }
        }

        peers.sort_by(|a, b| {
            b.eligible_as_reference
                .cmp(&a.eligible_as_reference)
                .then_with(|| {
                    a.stratum
                        .unwrap_or(u8::MAX)
                        .cmp(&b.stratum.unwrap_or(u8::MAX))
                })
                .then_with(|| {
                    a.rtt_ms
                        .unwrap_or(u64::MAX)
                        .cmp(&b.rtt_ms.unwrap_or(u64::MAX))
                })
                .then_with(|| a.display_name.cmp(&b.display_name))
        });

        let checked_at_ms = now_unix_ms();
        let consensus = evaluate_clock_consensus(&local_authority, &inputs, checked_at_ms);

        Ok(ClockProbeReport {
            checked_at_ms,
            local_authority: local_authority.effective_at(checked_at_ms),
            consensus,
            peers,
        })
    }
}

// ---------------------------------------------------------------------------
// Sync & Profile Internal Helpers
// ---------------------------------------------------------------------------

pub(super) async fn sync_with_own_device_inner(
    state: &Arc<SharedCoreState>,
    peer_device_id: DeviceId,
) -> Result<SyncReport, CoreError> {
    let cursor_scope = format!("self:{}", id_to_hex(&peer_device_id));
    let saved_ts = state
        .storage
        .get_sync_cursor(cursor_scope.clone())
        .await?
        .map(|c| c.last_msg_ts.max(0) as u64)
        .unwrap_or(0);
    // Clock-skew-tolerant 10-minute overlap window.
    let mut since_ts = saved_ts.saturating_sub(SYNC_OVERLAP_WINDOW_MS);

    let net = state.net()?;
    let mut report = SyncReport {
        messages_inserted: 0,
        receipts_recorded: 0,
        recalls_applied: 0,
        batches: 0,
    };

    for _ in 0..32 {
        let req = SyncRequest {
            scope: SyncScope::SelfAccount,
            since_ts_ms: since_ts,
            limit: SYNC_PAGE_LIMIT,
        };
        let reply = net
            .send_control_frame_to_peer(peer_device_id, ControlFrame::SyncRequest(req), true)
            .await?;
        let batch = match reply {
            Some(ControlFrame::SyncBatch(b)) => b,
            None => break,
            other => {
                return Err(CoreError::UnexpectedReply {
                    expected: "SyncBatch",
                    actual: format!("{other:?}"),
                });
            }
        };
        let has_more = batch.has_more;
        let next_since = batch.next_since_ts_ms;
        let (ins, rcpt, rec) = state
            .apply_sync_batch(batch, &cursor_scope, peer_device_id)
            .await?;
        report.messages_inserted += ins;
        report.receipts_recorded += rcpt;
        report.recalls_applied += rec;
        report.batches += 1;

        if !has_more || next_since <= since_ts {
            break;
        }
        since_ts = next_since;
    }

    Ok(report)
}

pub(super) async fn sync_with_own_device_at_inner(
    state: &Arc<SharedCoreState>,
    addr: SocketAddr,
    expected_dev_pk: Option<PublicKeyBytes>,
    peer_device_id: DeviceId,
) -> Result<SyncReport, CoreError> {
    let cursor_scope = format!("self:{}", id_to_hex(&peer_device_id));
    let saved_ts = state
        .storage
        .get_sync_cursor(cursor_scope.clone())
        .await?
        .map(|c| c.last_msg_ts.max(0) as u64)
        .unwrap_or(0);
    let mut since_ts = saved_ts.saturating_sub(SYNC_OVERLAP_WINDOW_MS);

    let net = state.net()?;
    let mut report = SyncReport {
        messages_inserted: 0,
        receipts_recorded: 0,
        recalls_applied: 0,
        batches: 0,
    };

    for _ in 0..32 {
        let req = SyncRequest {
            scope: SyncScope::SelfAccount,
            since_ts_ms: since_ts,
            limit: SYNC_PAGE_LIMIT,
        };
        let reply = net
            .send_control_frame_to_addr(addr, expected_dev_pk, ControlFrame::SyncRequest(req), true)
            .await?;
        let batch = match reply {
            Some(ControlFrame::SyncBatch(b)) => b,
            None => break,
            other => {
                return Err(CoreError::UnexpectedReply {
                    expected: "SyncBatch",
                    actual: format!("{other:?}"),
                });
            }
        };
        let has_more = batch.has_more;
        let next_since = batch.next_since_ts_ms;
        let (ins, rcpt, rec) = state
            .apply_sync_batch(batch, &cursor_scope, peer_device_id)
            .await?;
        report.messages_inserted += ins;
        report.receipts_recorded += rcpt;
        report.recalls_applied += rec;
        report.batches += 1;

        if !has_more || next_since <= since_ts {
            break;
        }
        since_ts = next_since;
    }

    Ok(report)
}

pub(super) async fn sync_group_from_device_inner(
    state: &Arc<SharedCoreState>,
    group_id: &str,
    peer_device_id: DeviceId,
) -> Result<SyncReport, CoreError> {
    let cursor_scope = format!("grp:{group_id}");
    let saved_ts = state
        .storage
        .get_sync_cursor(cursor_scope.clone())
        .await?
        .map(|c| c.last_msg_ts.max(0) as u64)
        .unwrap_or(0);
    let mut since_ts = saved_ts.saturating_sub(SYNC_OVERLAP_WINDOW_MS);

    let net = state.net()?;
    let mut report = SyncReport {
        messages_inserted: 0,
        receipts_recorded: 0,
        recalls_applied: 0,
        batches: 0,
    };

    for _ in 0..32 {
        let req = SyncRequest {
            scope: SyncScope::Group {
                group_id: group_id.to_string(),
            },
            since_ts_ms: since_ts,
            limit: SYNC_PAGE_LIMIT,
        };
        let reply = net
            .send_control_frame_to_peer(peer_device_id, ControlFrame::SyncRequest(req), true)
            .await?;
        let batch = match reply {
            Some(ControlFrame::SyncBatch(b)) => b,
            None => break,
            other => {
                return Err(CoreError::UnexpectedReply {
                    expected: "SyncBatch",
                    actual: format!("{other:?}"),
                });
            }
        };
        let has_more = batch.has_more;
        let next_since = batch.next_since_ts_ms;
        let (ins, rcpt, rec) = state
            .apply_sync_batch(batch, &cursor_scope, peer_device_id)
            .await?;
        report.messages_inserted += ins;
        report.receipts_recorded += rcpt;
        report.recalls_applied += rec;
        report.batches += 1;

        if !has_more || next_since <= since_ts {
            break;
        }
        since_ts = next_since;
    }

    Ok(report)
}

pub(crate) async fn pull_peer_profile_inner(
    state: &Arc<SharedCoreState>,
    peer_device_id: DeviceId,
    need_avatar: bool,
) -> Result<ProfileSync, CoreError> {
    let net = state.net()?;
    let reply = net
        .send_control_frame_to_peer(
            peer_device_id,
            ControlFrame::ProfileRequest(ProfileRequest { need_avatar }),
            true,
        )
        .await?;
    let mut profile = match reply {
        Some(ControlFrame::ProfileSync(p)) => p,
        other => {
            return Err(CoreError::UnexpectedReply {
                expected: "ProfileSync",
                actual: format!("{other:?}"),
            });
        }
    };
    profile.validate()?;

    // If we requested metadata-only (`need_avatar = false`), check whether the peer has an avatar
    // we haven't cached locally yet; if so, pull the bytes immediately in one follow-up roundtrip.
    if !need_avatar
        && profile.avatar_bytes.as_deref().is_none_or(|b| b.is_empty())
        && let Some(hash) = profile.avatar_hash
    {
        let hex = id_to_hex(&hash);
        let cached = lm_storage::cas_object_path(&state.storage.layout().cas_dir(), &hex)
            .map(|p| p.is_file())
            .unwrap_or(false);
        if !cached
            && let Ok(Some(ControlFrame::ProfileSync(full))) = net
                .send_control_frame_to_peer(
                    peer_device_id,
                    ControlFrame::ProfileRequest(ProfileRequest { need_avatar: true }),
                    true,
                )
                .await
            && full.validate().is_ok()
        {
            profile = full;
        }
    }

    let outcome = state.apply_incoming_profile_sync(&profile).await?;

    // If we pulled from another own device and our local profile is strictly newer under LWW,
    // push our authoritative profile back so both devices converge automatically.
    if outcome.should_push_local_newer {
        let include_avatar = state.local_profile_snapshot().avatar_hash.is_some();
        let local_sync = state.build_profile_sync(include_avatar).await;
        let _ = net
            .send_control_frame_to_peer(
                peer_device_id,
                ControlFrame::ProfileSync(local_sync),
                false,
            )
            .await;
    }

    Ok(profile)
}

const PROFILE_PUSH_MAX_CONCURRENCY: usize = 16;
const PROFILE_PUSH_TIMEOUT_MS: u64 = 2_500;
const PROFILE_PUSH_RETRY_DELAYS_SECS: [u64; 2] = [2, 8];

async fn push_profile_to_targets(
    state: &Arc<SharedCoreState>,
    targets: Vec<DeviceId>,
    include_avatar: bool,
) -> Vec<DeviceId> {
    if targets.is_empty() {
        return Vec::new();
    }
    let Ok(net) = state.net() else {
        return Vec::new();
    };
    let profile = state.build_profile_sync(include_avatar).await;
    let semaphore = Arc::new(tokio::sync::Semaphore::new(PROFILE_PUSH_MAX_CONCURRENCY));
    let mut join_set = tokio::task::JoinSet::new();

    for did in targets {
        let net = Arc::clone(&net);
        let profile = profile.clone();
        let sem = Arc::clone(&semaphore);
        join_set.spawn(async move {
            let Ok(_permit) = sem.acquire_owned().await else {
                return Some(did);
            };
            let res = tokio::time::timeout(
                Duration::from_millis(PROFILE_PUSH_TIMEOUT_MS),
                net.send_control_frame_to_peer(did, ControlFrame::ProfileSync(profile), false),
            )
            .await;
            match res {
                Ok(Ok(_)) => None,
                Ok(Err(err)) => {
                    debug!(%err, device_id = %id_to_hex(&did), "profile push failed");
                    Some(did)
                }
                Err(_) => {
                    debug!(device_id = %id_to_hex(&did), "profile push timed out");
                    Some(did)
                }
            }
        });
    }

    let mut failed = Vec::new();
    while let Some(joined) = join_set.join_next().await {
        if let Ok(Some(did)) = joined {
            failed.push(did);
        }
    }
    failed
}

pub(super) async fn push_profile_to_online_peers(
    state: &Arc<SharedCoreState>,
    include_avatar: bool,
) -> Vec<DeviceId> {
    let Ok(net) = state.net() else {
        return Vec::new();
    };
    let local_did = state.local_device_id();
    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    for route in net.routes() {
        if route.device_id == local_did
            || !seen.insert(route.device_id)
            || state.is_user_blocked(&route.user_id)
            || state.is_device_revoked(&route.device_id)
        {
            continue;
        }
        targets.push(route.device_id);
    }
    push_profile_to_targets(state, targets, include_avatar).await
}
