use super::*;

impl LimesCore {
    // -----------------------------------------------------------------------

    /// Returns a snapshot of the current LAN signed auto-update state (shared release, discovered
    /// higher version, active download progress, or ready-to-install package).
    pub fn update_status(&self) -> UpdateStatusSnapshot {
        let mgr = match self.state.update_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        mgr.snapshot()
    }

    /// Imports and cryptographically verifies an installer package + `.rete-release.json` manifest
    /// (or legacy `.limes-release.json`, Ed25519 publisher signature + full-file BLAKE3). Only after
    /// both checks pass is the release staged locally and broadcast to capable LAN peers.
    pub async fn import_signed_release(
        &self,
        package_path: PathBuf,
        manifest_path: PathBuf,
    ) -> Result<ReleaseManifest, CoreError> {
        let updates_dir = self.state.storage.layout().updates_dir();
        let trusted_pks = {
            let mgr = match self.state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.trusted_publisher_pks.clone()
        };

        let verified = tokio::task::spawn_blocking(move || {
            stage_verified_release_sync(&updates_dir, &package_path, &manifest_path, &trusted_pks)
        })
        .await
        .map_err(|e| CoreError::TaskJoin(e.to_string()))??;

        let manifest = verified.manifest.clone();
        {
            let mut mgr = match self.state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.shared_release = Some(verified);
        }

        set_update_seeder_capability(&self.state, true);
        broadcast_update_announce(&self.state, manifest.clone()).await;
        self.state.emit(CoreEvent::UpdateStatusChanged);
        Ok(manifest)
    }

    /// Stops sharing the currently staged LAN release package and removes its staged files.
    pub async fn clear_shared_release(&self) -> Result<(), CoreError> {
        let prev = {
            let mut mgr = match self.state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.shared_release.take()
        };
        if let Some(rel) = prev {
            let _ = tokio::task::spawn_blocking(move || {
                let _ = std::fs::remove_file(&rel.package_path);
                let _ = std::fs::remove_file(&rel.manifest_path);
            })
            .await;
        }
        let still_seeding = {
            let mgr = match self.state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.ready_to_install.is_some()
        };
        set_update_seeder_capability(&self.state, still_seeding);
        self.state.emit(CoreEvent::UpdateStatusChanged);
        Ok(())
    }

    /// Actively queries all online capable (`CAP_SIGNED_UPDATE`) LAN peers for newer signed releases.
    pub async fn check_lan_updates(&self) -> Result<UpdateStatusSnapshot, CoreError> {
        if let Ok(net) = self.state.net() {
            let local_did = self.device_id();
            for route in net.routes() {
                if route.device_id == local_did
                    || self.state.is_user_blocked(&route.user_id)
                    || self.state.is_device_revoked(&route.device_id)
                {
                    continue;
                }
                let _ = query_peer_for_update(&self.state, route.device_id).await;
            }
        }
        Ok(self.update_status())
    }

    /// Requests the discovered verified update package from an online LAN seeder over QUIC Stream
    /// `0x02` (supporting direct LAN transfer, Stream `0x03` E2EE relay, and `.part` resume).
    pub async fn download_available_update(&self) -> Result<String, CoreError> {
        let (manifest, seeders, trusted_pks) = {
            let mgr = match self.state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if let Some(active) = &mgr.active_download {
                return Ok(active.transfer_id.clone());
            }
            if let Some(ready) = &mgr.ready_to_install
                && ready.package_path.is_file()
            {
                return Ok("already_ready".to_string());
            }
            let Some(m) = mgr.available_update.clone() else {
                return Err(CoreError::InvalidArgument(
                    "当前未发现可获取的新版本".to_string(),
                ));
            };
            (
                m,
                mgr.available_seeders.iter().copied().collect::<Vec<_>>(),
                mgr.trusted_publisher_pks.clone(),
            )
        };

        let updates_dir = self.state.storage.layout().updates_dir();
        let (final_path, bitmap_path) = download_paths_for_manifest(&updates_dir, &manifest);

        // Fast path: if the final installer already exists on disk and passes full dual verification, mark ready!
        if final_path.is_file() {
            let m_check = manifest.clone();
            let p_check = final_path.clone();
            let pks_check = trusted_pks.clone();
            let verified_ok = tokio::task::spawn_blocking(move || {
                verify_release_package_file(&m_check, &p_check, &pks_check)
            })
            .await
            .map_err(|e| CoreError::TaskJoin(e.to_string()))?;
            if verified_ok.is_ok() {
                let manifest_path = write_verified_manifest_alongside(&final_path, &manifest)?;
                let rel = VerifiedLocalRelease {
                    manifest: manifest.clone(),
                    package_path: final_path.clone(),
                    manifest_path,
                    imported_at_ms: now_unix_ms(),
                };
                {
                    let mut mgr = match self.state.update_manager.lock() {
                        Ok(g) => g,
                        Err(p) => p.into_inner(),
                    };
                    mgr.ready_to_install = Some(rel.clone());
                    mgr.shared_release = Some(rel);
                    mgr.download_phase = UpdateDownloadPhase::ReadyToInstall;
                    mgr.last_error = None;
                }
                set_update_seeder_capability(&self.state, true);
                self.state.emit(CoreEvent::UpdateReadyToInstall {
                    manifest,
                    package_path: final_path,
                });
                return Ok("already_ready".to_string());
            } else {
                let _ = std::fs::remove_file(&final_path);
            }
        }

        // Choose the best currently reachable seeder (preferring Direct routes over Relayed).
        let net = self.state.net()?;
        let routes = net.routes();
        let mut best_seeder: Option<(u8, DeviceId)> = None;
        for did in &seeders {
            if let Some(route) = routes.iter().find(|r| r.device_id == *did) {
                let rank = match route.route {
                    Route::Direct(_) => 0u8,
                    Route::Relayed { .. } => 1u8,
                };
                if best_seeder.is_none_or(|(best_rank, _)| rank < best_rank) {
                    best_seeder = Some((rank, *did));
                }
            }
        }
        let Some((_, seeder_did)) = best_seeder else {
            return Err(CoreError::InvalidArgument(
                "提供更新包的局域网设备当前不在线，请稍后重试".to_string(),
            ));
        };

        let transfer_id = format!("upd-{}", ulid::Ulid::new());
        {
            let mut mgr = match self.state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.active_download = Some(ActiveUpdateDownload {
                manifest: manifest.clone(),
                seeder_device_id: seeder_did,
                transfer_id: transfer_id.clone(),
                final_path,
                bitmap_path,
                downloaded_bytes: 0,
                total_bytes: manifest.file_size,
                resumed_bytes: 0,
            });
            mgr.download_phase = UpdateDownloadPhase::Downloading;
            mgr.last_error = None;
        }
        self.state.emit(CoreEvent::UpdateStatusChanged);

        let req = UpdatePackageRequest {
            version: manifest.version.clone(),
            blake3_hash: manifest.blake3_hash,
            transfer_id: transfer_id.clone(),
        };
        if let Err(err) = net
            .send_control_frame_to_peer_if_capable(
                seeder_did,
                CAP_SIGNED_UPDATE,
                ControlFrame::UpdatePackageRequest(req),
                false,
            )
            .await
        {
            let reason = format!("连接更新来源设备失败：{err}");
            {
                let mut mgr = match self.state.update_manager.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                mgr.active_download = None;
                mgr.download_phase = UpdateDownloadPhase::Failed;
                mgr.last_error = Some(reason.clone());
            }
            self.state.emit(CoreEvent::UpdateDownloadFailed {
                version: manifest.version,
                reason: reason.clone(),
            });
            return Err(CoreError::InvalidArgument(reason));
        }

        Ok(transfer_id)
    }

    /// Cancels tracking of an in-flight update download (retaining any `.part` chunks for resume).
    pub fn cancel_update_download(&self) {
        {
            let mut mgr = match self.state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.active_download = None;
            if mgr.ready_to_install.is_none() {
                mgr.download_phase = UpdateDownloadPhase::Idle;
            }
        }
        self.state.emit(CoreEvent::UpdateStatusChanged);
    }

    /// Re-verifies the downloaded ready-to-install package (Ed25519 signature + full-file BLAKE3)
    /// immediately prior to shutting down `lm-core` and launching the installer.
    pub async fn verify_ready_update_package(
        &self,
    ) -> Result<(ReleaseManifest, PathBuf), CoreError> {
        let (manifest, package_path, trusted_pks) = {
            let mgr = match self.state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let Some(ready) = mgr.ready_to_install.clone() else {
                return Err(CoreError::InvalidArgument(
                    "尚未准备好已校验的安装包".to_string(),
                ));
            };
            (
                ready.manifest,
                ready.package_path,
                mgr.trusted_publisher_pks.clone(),
            )
        };

        let m_check = manifest.clone();
        let p_check = package_path.clone();
        tokio::task::spawn_blocking(move || {
            verify_release_package_file(&m_check, &p_check, &trusted_pks)
        })
        .await
        .map_err(|e| CoreError::TaskJoin(e.to_string()))??;

        Ok((manifest, package_path))
    }

    // -----------------------------------------------------------------------
    // 14. V1.1-B LAN Read-Only Shared Cabinet (`临时共享柜`)
    // -----------------------------------------------------------------------

    /// Lists all configured local Shared Cabinets with their live status and cached file counts.
    pub fn list_local_share_cabinets(&self) -> Vec<LocalShareCabinetSnapshot> {
        let mgr = match self.state.share_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        mgr.local_cabinets
            .iter()
            .map(LocalShareCabinetRuntime::to_snapshot)
            .collect()
    }

    /// Creates a new local read-only Shared Cabinet or updates an existing one, persists to
    /// `limes.toml`, refreshes file counts, updates `CAP_SHARE_ACTIVE`, and notifies online peers.
    pub async fn upsert_local_share_cabinet(
        &self,
        input: UpsertShareCabinetInput,
    ) -> Result<LocalShareCabinetSnapshot, CoreError> {
        let (final_name, display_root) = validate_cabinet_input(&input)?;
        let now_ms = now_unix_ms();

        let mut allowed_user_ids = Vec::new();
        for uid in &input.allowed_user_ids {
            let trimmed = uid.trim().to_ascii_lowercase();
            if !trimmed.is_empty() && !allowed_user_ids.contains(&trimmed) {
                allowed_user_ids.push(trimmed);
            }
        }
        let mut allowed_group_ids = Vec::new();
        for gid in &input.allowed_group_ids {
            let trimmed = gid.trim().to_string();
            if !trimmed.is_empty() && !allowed_group_ids.contains(&trimmed) {
                allowed_group_ids.push(trimmed);
            }
        }

        let new_passcode_hash_opt = match &input.passcode {
            PasscodeUpdate::Keep => None,
            PasscodeUpdate::Clear => Some(None),
            PasscodeUpdate::Set(raw) => {
                if raw.trim().is_empty() {
                    Some(None)
                } else {
                    Some(Some(hash_share_passcode(raw)?))
                }
            }
        };

        let scan_root = display_root.clone();
        let (file_count, total_bytes, root_available) =
            tokio::task::spawn_blocking(move || scan_cabinet_stats_sync(&scan_root))
                .await
                .map_err(|e| CoreError::TaskJoin(e.to_string()))?;

        let (snapshot, persisted_list, has_active) = {
            let mut mgr = match self.state.share_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };

            let snap = if let Some(target_id) = input.share_id.as_deref().filter(|s| !s.is_empty())
            {
                let Some(existing) = mgr.find_local_mut(target_id) else {
                    return Err(CoreError::InvalidArgument("未找到指定的共享柜".to_string()));
                };
                existing.config.name = final_name;
                existing.config.root_path = display_root;
                existing.config.enabled = input.enabled;
                existing.config.visibility = input.visibility;
                existing.config.allowed_user_ids = allowed_user_ids;
                existing.config.allowed_group_ids = allowed_group_ids;
                if let Some(updated_hash) = new_passcode_hash_opt {
                    existing.config.passcode_hash = updated_hash;
                }
                existing.config.updated_at_ms = now_ms;
                existing.file_count = file_count;
                existing.total_bytes = total_bytes;
                existing.root_available = root_available;
                existing.to_snapshot()
            } else {
                if mgr.local_cabinets.len() >= MAX_SHARE_CABINETS_PER_NODE {
                    return Err(CoreError::InvalidArgument(format!(
                        "最多可同时配置 {MAX_SHARE_CABINETS_PER_NODE} 个共享柜"
                    )));
                }
                let share_id = ulid::Ulid::new().to_string();
                let passcode_hash = new_passcode_hash_opt.flatten();
                let cfg = ShareCabinetConfig {
                    share_id,
                    name: final_name,
                    root_path: display_root,
                    enabled: input.enabled,
                    visibility: input.visibility,
                    allowed_user_ids,
                    allowed_group_ids,
                    passcode_hash,
                    created_at_ms: now_ms,
                    updated_at_ms: now_ms,
                };
                let rt = LocalShareCabinetRuntime {
                    config: cfg,
                    file_count,
                    total_bytes,
                    root_available,
                };
                let snap = rt.to_snapshot();
                mgr.local_cabinets.push(rt);
                snap
            };

            (snap, mgr.persisted_configs(), mgr.has_any_active_cabinet())
        };

        persist_share_cabinets_to_config(&self.state, persisted_list)?;
        set_share_active_capability(&self.state, has_active);
        self.state.emit(CoreEvent::ShareCabinetsChanged);

        let st_bg = Arc::clone(&self.state);
        tokio::spawn(async move {
            broadcast_share_meta_to_online_peers(&st_bg).await;
        });

        Ok(snapshot)
    }

    /// Toggles a local Shared Cabinet between active (`enabled = true`) and paused (`enabled = false`).
    pub async fn set_local_share_cabinet_enabled(
        &self,
        share_id: &str,
        enabled: bool,
    ) -> Result<LocalShareCabinetSnapshot, CoreError> {
        let now_ms = now_unix_ms();
        let (snapshot, persisted_list, has_active) = {
            let mut mgr = match self.state.share_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let Some(existing) = mgr.find_local_mut(share_id) else {
                return Err(CoreError::InvalidArgument("未找到指定的共享柜".to_string()));
            };
            existing.config.enabled = enabled;
            existing.config.updated_at_ms = now_ms;
            existing.root_available = existing.config.root_path.is_dir();
            let snap = existing.to_snapshot();
            (snap, mgr.persisted_configs(), mgr.has_any_active_cabinet())
        };

        persist_share_cabinets_to_config(&self.state, persisted_list)?;
        set_share_active_capability(&self.state, has_active);
        self.state.emit(CoreEvent::ShareCabinetsChanged);

        let st_bg = Arc::clone(&self.state);
        tokio::spawn(async move {
            broadcast_share_meta_to_online_peers(&st_bg).await;
        });

        Ok(snapshot)
    }

    /// Permanently removes a local Shared Cabinet configuration (never touches files on disk).
    pub async fn remove_local_share_cabinet(&self, share_id: &str) -> Result<bool, CoreError> {
        let (removed, persisted_list, has_active) = {
            let mut mgr = match self.state.share_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let before = mgr.local_cabinets.len();
            mgr.local_cabinets.retain(|c| c.config.share_id != share_id);
            let removed = mgr.local_cabinets.len() != before;
            (
                removed,
                mgr.persisted_configs(),
                mgr.has_any_active_cabinet(),
            )
        };

        if removed {
            persist_share_cabinets_to_config(&self.state, persisted_list)?;
            set_share_active_capability(&self.state, has_active);
            self.state.emit(CoreEvent::ShareCabinetsChanged);

            let st_bg = Arc::clone(&self.state);
            tokio::spawn(async move {
                broadcast_share_meta_to_online_peers(&st_bg).await;
            });
        }

        Ok(removed)
    }

    /// Re-scans file count and total size for a local Shared Cabinet off the async runtime.
    pub async fn refresh_local_share_cabinet_stats(
        &self,
        share_id: &str,
    ) -> Result<LocalShareCabinetSnapshot, CoreError> {
        let root_path = {
            let mgr = match self.state.share_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.find_local(share_id)
                .map(|c| c.config.root_path.clone())
                .ok_or_else(|| CoreError::InvalidArgument("未找到指定的共享柜".to_string()))?
        };

        let (file_count, total_bytes, root_available) =
            tokio::task::spawn_blocking(move || scan_cabinet_stats_sync(&root_path))
                .await
                .map_err(|e| CoreError::TaskJoin(e.to_string()))?;

        let (snap, has_active) = {
            let mut mgr = match self.state.share_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let Some(existing) = mgr.find_local_mut(share_id) else {
                return Err(CoreError::InvalidArgument("未找到指定的共享柜".to_string()));
            };
            existing.file_count = file_count;
            existing.total_bytes = total_bytes;
            existing.root_available = root_available;
            (existing.to_snapshot(), mgr.has_any_active_cabinet())
        };

        set_share_active_capability(&self.state, has_active);
        self.state.emit(CoreEvent::ShareCabinetsChanged);
        Ok(snap)
    }

    /// Returns cached remote Shared Cabinets across currently online colleagues (Direct & Relayed).
    pub fn list_remote_share_cabinets(&self) -> Vec<RemoteShareCabinetInfo> {
        let Ok(net) = self.state.net() else {
            return Vec::new();
        };
        let local_did = self.device_id();
        let routes_by_did: HashMap<DeviceId, PeerRoute> = net
            .routes()
            .into_iter()
            .filter(|r| {
                r.device_id != local_did
                    && !self.state.is_user_blocked(&r.user_id)
                    && !self.state.is_device_revoked(&r.device_id)
            })
            .map(|r| (r.device_id, r))
            .collect();

        let mgr = match self.state.share_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };

        let mut out = Vec::new();
        for (did, summaries) in &mgr.remote_cabinets {
            let Some(route) = routes_by_did.get(did) else {
                continue;
            };
            for summary in summaries {
                out.push(RemoteShareCabinetInfo {
                    peer_user_id: route.user_id,
                    peer_device_id: route.device_id,
                    peer_display_name: route.display_name.clone(),
                    peer_device_name: route.device_name.clone(),
                    route: route.route.clone(),
                    summary: summary.clone(),
                });
            }
        }

        out.sort_by(|a, b| {
            a.peer_display_name
                .to_lowercase()
                .cmp(&b.peer_display_name.to_lowercase())
                .then_with(|| {
                    a.summary
                        .name
                        .to_lowercase()
                        .cmp(&b.summary.name.to_lowercase())
                })
        });
        out
    }

    /// Actively queries all currently online capable LAN peers (both direct and bridged/relayed)
    /// for their visible Shared Cabinets and returns the refreshed list.
    pub async fn discover_remote_share_cabinets(
        &self,
    ) -> Result<Vec<RemoteShareCabinetInfo>, CoreError> {
        let net = self.state.net()?;
        let local_did = self.device_id();
        let mut target_dids = Vec::new();
        let mut online_set = HashSet::new();

        for route in net.routes() {
            if route.device_id == local_did
                || self.state.is_user_blocked(&route.user_id)
                || self.state.is_device_revoked(&route.device_id)
            {
                continue;
            }
            online_set.insert(route.device_id);
            target_dids.push(route.device_id);
        }

        // Prune any stale offline devices from cache first.
        {
            let mut mgr = match self.state.share_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.remote_cabinets
                .retain(|did, _| online_set.contains(did));
        }

        let mut handles = Vec::with_capacity(target_dids.len());
        for did in target_dids {
            let st = Arc::clone(&self.state);
            handles.push(tokio::spawn(async move {
                let _ =
                    tokio::time::timeout(Duration::from_secs(4), query_peer_share_meta(&st, did))
                        .await;
            }));
        }
        for handle in handles {
            let _ = handle.await;
        }

        Ok(self.list_remote_share_cabinets())
    }

    /// Lists files and subdirectories inside a remote peer's Shared Cabinet (read-only).
    pub async fn browse_remote_share_dir(
        &self,
        peer_device_id: DeviceId,
        share_id: String,
        rel_path: String,
        passcode: Option<String>,
    ) -> Result<ShareListResponse, CoreError> {
        let req = ShareListRequest {
            share_id,
            rel_path,
            passcode,
        };
        req.validate()?;
        let net = self.state.net()?;
        let reply = net
            .send_control_frame_to_peer_if_capable(
                peer_device_id,
                CAP_SHARE_CABINET,
                ControlFrame::ShareListRequest(req),
                true,
            )
            .await?;

        match reply {
            Some(ControlFrame::ShareListResponse(resp)) => {
                resp.validate()?;
                Ok(resp)
            }
            None => Err(CoreError::InvalidArgument(
                "对方当前版本暂不支持文件共享柜".to_string(),
            )),
            other => Err(CoreError::UnexpectedReply {
                expected: "ShareListResponse",
                actual: format!("{other:?}"),
            }),
        }
    }

    /// Searches files and folders by filename keyword inside a remote peer's Shared Cabinet.
    pub async fn search_remote_share_files(
        &self,
        peer_device_id: DeviceId,
        share_id: String,
        query: String,
        base_rel_path: String,
        passcode: Option<String>,
        limit: u32,
    ) -> Result<ShareSearchResponse, CoreError> {
        let req = ShareSearchRequest {
            share_id,
            query,
            base_rel_path,
            passcode,
            limit: limit.clamp(1, 200),
        };
        req.validate()?;
        let net = self.state.net()?;
        let reply = net
            .send_control_frame_to_peer_if_capable(
                peer_device_id,
                CAP_SHARE_CABINET,
                ControlFrame::ShareSearchRequest(req),
                true,
            )
            .await?;

        match reply {
            Some(ControlFrame::ShareSearchResponse(resp)) => {
                resp.validate()?;
                Ok(resp)
            }
            None => Err(CoreError::InvalidArgument(
                "对方当前版本暂不支持文件共享柜".to_string(),
            )),
            other => Err(CoreError::UnexpectedReply {
                expected: "ShareSearchResponse",
                actual: format!("{other:?}"),
            }),
        }
    }

    /// Initiates a high-speed read-only file pull from a remote colleague's Shared Cabinet over
    /// QUIC Stream `0x02` (reusing chunked `.part` resume, 512 MiB disk guard, BLAKE3 integrity
    /// verification, dual-NIC Stream `0x03` E2EE relay, and Transfer Center tracking).
    pub async fn pull_remote_share_file(
        &self,
        peer_device_id: DeviceId,
        share_id: String,
        rel_path: String,
        passcode: Option<String>,
    ) -> Result<SharePullStartResult, CoreError> {
        let (_, canonical_rel) = sanitize_share_rel_path(&rel_path, false)
            .map_err(|code| CoreError::InvalidArgument(humanize_share_error(code)))?;

        let transfer_id = ulid::Ulid::new().to_string();
        let msg_id = format!("__limes_share__:{transfer_id}");
        let file_name_hint = canonical_rel
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("shared_file")
            .to_string();

        let now_ms = now_unix_ms() as i64;
        let peer_did_hex = id_to_hex(&peer_device_id);
        let peer_uid_hex = self
            .state
            .user_for_device(&peer_device_id)
            .map(|u| id_to_hex(&u))
            .unwrap_or_else(|| peer_did_hex.clone());

        // Ensure hidden FK anchor conversation & placeholder message exist so `file_transfers`
        // tracks progress/resume in Transfer Center without polluting chat lists or requiring v3.
        ensure_share_cabinet_hidden_conv(&self.state, now_ms).await?;
        self.state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: msg_id.clone(),
                    conv_id: SHARE_CABINET_CONV_ID.to_string(),
                    sender_uid: peer_uid_hex,
                    sender_did: peer_did_hex.clone(),
                    msg_type: MessageType::File,
                    content: file_name_hint.clone(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: now_ms,
                    sort_ts: now_ms,
                    extra_json: None,
                },
                Some(String::new()),
            )
            .await?;

        self.state
            .storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: transfer_id.clone(),
                msg_id: msg_id.clone(),
                direction: TransferDirection::Recv,
                peer_did: peer_did_hex.clone(),
                file_name: file_name_hint.clone(),
                rel_path: canonical_rel.clone(),
                total_size: 0,
                chunk_size: DEFAULT_CHUNK_SIZE,
                blake3_hash: None,
                local_path: String::new(),
                chunk_bitmap: Vec::new(),
                transferred: 0,
                state: TransferState::Queued,
                updated_at: now_ms,
                has_remote_copy: false,
            })
            .await?;

        // Authorize the forthcoming Stream 0x02 FileOffer BEFORE sending SharePullRequest.
        {
            let mut mgr = match self.state.share_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.register_requested_download(
                transfer_id.clone(),
                peer_device_id,
                share_id.clone(),
                canonical_rel.clone(),
            );
        }

        let req = SharePullRequest {
            share_id,
            rel_path: canonical_rel,
            transfer_id: transfer_id.clone(),
            passcode,
        };
        let net = self.state.net()?;
        let reply_res = net
            .send_control_frame_to_peer_if_capable(
                peer_device_id,
                CAP_SHARE_CABINET,
                ControlFrame::SharePullRequest(req),
                true,
            )
            .await;

        let resp = match reply_res {
            Ok(Some(ControlFrame::SharePullResponse(resp))) => resp,
            Ok(None) => {
                cleanup_failed_share_pull_placeholder(&self.state, &transfer_id, &msg_id).await;
                return Err(CoreError::InvalidArgument(
                    "对方当前版本暂不支持文件共享柜".to_string(),
                ));
            }
            Ok(other) => {
                cleanup_failed_share_pull_placeholder(&self.state, &transfer_id, &msg_id).await;
                return Err(CoreError::UnexpectedReply {
                    expected: "SharePullResponse",
                    actual: format!("{other:?}"),
                });
            }
            Err(err) => {
                cleanup_failed_share_pull_placeholder(&self.state, &transfer_id, &msg_id).await;
                return Err(CoreError::Net(err));
            }
        };

        if let Err(err) = resp.validate() {
            cleanup_failed_share_pull_placeholder(&self.state, &transfer_id, &msg_id).await;
            return Err(CoreError::Proto(err));
        }

        if !resp.accepted {
            cleanup_failed_share_pull_placeholder(&self.state, &transfer_id, &msg_id).await;
            let msg = resp
                .error
                .map(humanize_share_error)
                .unwrap_or_else(|| "对方拒绝了文件下载请求".to_string());
            return Err(CoreError::InvalidArgument(msg));
        }

        // Update queued placeholder with authoritative filename/size ONLY if Stream 0x02 hasn't
        // already transitioned it to Transferring/Done.
        if let Ok(Some(mut existing)) = self
            .state
            .storage
            .get_file_transfer(transfer_id.clone())
            .await
            && existing.state == TransferState::Queued
        {
            existing.file_name = resp.file_name.clone();
            existing.total_size = resp.file_size;
            existing.updated_at = now_unix_ms() as i64;
            let _ = self.state.storage.upsert_file_transfer(existing).await;
        }

        Ok(SharePullStartResult {
            transfer_id,
            file_name: resp.file_name,
            file_size: resp.file_size,
        })
    }

    /// Initiates batch read-only file pulls from a remote colleague's Shared Cabinet.
    pub async fn pull_remote_share_files_batch(
        &self,
        peer_device_id: DeviceId,
        share_id: String,
        rel_paths: Vec<String>,
        passcode: Option<String>,
    ) -> Result<Vec<ShareBatchPullItemResult>, CoreError> {
        let mut seen = HashSet::new();
        let mut deduped = Vec::new();
        for p in rel_paths {
            let trimmed = p.trim().to_string();
            if !trimmed.is_empty() && seen.insert(trimmed.clone()) {
                deduped.push(trimmed);
            }
            if deduped.len() >= 100 {
                break;
            }
        }
        if deduped.is_empty() {
            return Err(CoreError::InvalidArgument("请至少选择一个文件".to_string()));
        }

        let mut results = Vec::with_capacity(deduped.len());
        for rel_path in deduped {
            match self
                .pull_remote_share_file(
                    peer_device_id,
                    share_id.clone(),
                    rel_path.clone(),
                    passcode.clone(),
                )
                .await
            {
                Ok(started) => results.push(ShareBatchPullItemResult {
                    rel_path,
                    transfer_id: Some(started.transfer_id),
                    file_name: Some(started.file_name),
                    file_size: started.file_size,
                    error: None,
                }),
                Err(err) => results.push(ShareBatchPullItemResult {
                    rel_path,
                    transfer_id: None,
                    file_name: None,
                    file_size: 0,
                    error: Some(err.to_string()),
                }),
            }
        }
        Ok(results)
    }
}

pub(super) fn set_update_seeder_capability(state: &Arc<SharedCoreState>, seeding: bool) {
    if let Ok(net) = state.net() {
        net.update_local_profile(|p| {
            if seeding {
                p.capability_flags |= CAP_UPDATE_SEEDER;
            } else {
                p.capability_flags &= !CAP_UPDATE_SEEDER;
            }
        });
        net.update_discovery_profile(|p| {
            if seeding {
                p.capability_flags |= CAP_UPDATE_SEEDER;
            } else {
                p.capability_flags &= !CAP_UPDATE_SEEDER;
            }
        });
    }
}

pub(super) fn set_share_active_capability(state: &Arc<SharedCoreState>, active: bool) {
    if let Ok(net) = state.net() {
        net.update_local_profile(|p| {
            if active {
                p.capability_flags |= CAP_SHARE_ACTIVE;
            } else {
                p.capability_flags &= !CAP_SHARE_ACTIVE;
            }
        });
        net.update_discovery_profile(|p| {
            if active {
                p.capability_flags |= CAP_SHARE_ACTIVE;
            } else {
                p.capability_flags &= !CAP_SHARE_ACTIVE;
            }
        });
    }
}

pub(super) fn persist_share_cabinets_to_config(
    state: &Arc<SharedCoreState>,
    cabinets: Vec<ShareCabinetConfig>,
) -> Result<(), CoreError> {
    let mut cfg = state.storage.load_config()?;
    cfg.share.cabinets = cabinets;
    state.storage.save_config(&cfg)?;
    Ok(())
}

pub(super) async fn refresh_all_local_share_stats(state: &Arc<SharedCoreState>) {
    let items: Vec<(String, PathBuf)> = {
        let mgr = match state.share_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        mgr.local_cabinets
            .iter()
            .map(|c| (c.config.share_id.clone(), c.config.root_path.clone()))
            .collect()
    };

    let mut changed = false;
    for (share_id, path) in items {
        let Ok((file_count, total_bytes, root_available)) =
            tokio::task::spawn_blocking(move || scan_cabinet_stats_sync(&path)).await
        else {
            continue;
        };
        let mut mgr = match state.share_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Some(rt) = mgr.find_local_mut(&share_id)
            && (rt.file_count != file_count
                || rt.total_bytes != total_bytes
                || rt.root_available != root_available)
        {
            rt.file_count = file_count;
            rt.total_bytes = total_bytes;
            rt.root_available = root_available;
            changed = true;
        }
    }

    if changed {
        let has_active = state
            .share_manager
            .lock()
            .map(|m| m.has_any_active_cabinet())
            .unwrap_or(false);
        set_share_active_capability(state, has_active);
        state.emit(CoreEvent::ShareCabinetsChanged);
    }
}

pub(super) async fn broadcast_share_meta_to_online_peers(state: &Arc<SharedCoreState>) {
    let Ok(net) = state.net() else {
        return;
    };
    let local_did = state.local_device_id();
    let local_snapshot = {
        let mgr = match state.share_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        mgr.local_cabinets.clone()
    };

    for route in net.routes() {
        if route.device_id == local_did
            || state.is_user_blocked(&route.user_id)
            || state.is_device_revoked(&route.device_id)
        {
            continue;
        }
        let mut visible = Vec::new();
        for rt in &local_snapshot {
            if !rt.config.enabled || !rt.root_available || !rt.config.root_path.is_dir() {
                continue;
            }
            if is_peer_allowed_for_cabinet(state, route.user_id, &rt.config).await {
                visible.push(rt.to_summary());
            }
        }
        let _ = net
            .send_control_frame_to_peer_if_capable(
                route.device_id,
                CAP_SHARE_CABINET,
                ControlFrame::ShareMetaResponse(ShareMetaResponse { cabinets: visible }),
                false,
            )
            .await;
    }
}

pub(super) async fn query_peer_share_meta(
    state: &Arc<SharedCoreState>,
    peer_device_id: DeviceId,
) -> Result<(), CoreError> {
    let net = state.net()?;
    let reply = net
        .send_control_frame_to_peer_if_capable(
            peer_device_id,
            CAP_SHARE_CABINET,
            ControlFrame::ShareMetaRequest(ShareMetaRequest { share_id: None }),
            true,
        )
        .await?;

    if let Some(ControlFrame::ShareMetaResponse(resp)) = reply
        && resp.validate().is_ok()
    {
        let changed = {
            let mut mgr = match state.share_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.update_remote_cabinets(peer_device_id, resp.cabinets)
        };
        if changed {
            state.emit(CoreEvent::RemoteShareCabinetsUpdated);
        }
    }
    Ok(())
}

pub(super) async fn ensure_share_cabinet_hidden_conv(
    state: &Arc<SharedCoreState>,
    now_ms: i64,
) -> Result<(), CoreError> {
    if state
        .storage
        .get_conversation(SHARE_CABINET_CONV_ID.to_string())
        .await?
        .is_none()
    {
        state
            .storage
            .upsert_conversation(ConversationRecord {
                conv_id: SHARE_CABINET_CONV_ID.to_string(),
                conv_type: ConversationType::SelfChat,
                title: "文件共享柜".to_string(),
                is_pinned: false,
                is_muted: true,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: now_ms,
                is_hidden: false,
            })
            .await?;
    }
    Ok(())
}

pub(super) async fn cleanup_failed_share_pull_placeholder(
    state: &Arc<SharedCoreState>,
    transfer_id: &str,
    msg_id: &str,
) {
    if let Ok(mut mgr) = state.share_manager.lock() {
        mgr.remove_requested_download(transfer_id);
    }
    let _ = state
        .storage
        .update_transfer_state(
            transfer_id.to_string(),
            TransferState::Failed,
            None,
            now_unix_ms() as i64,
        )
        .await;
    let _ = state
        .storage
        .delete_ended_file_transfer(transfer_id.to_string())
        .await;
    let _ = state.storage.delete_message(msg_id.to_string()).await;
}

pub(super) async fn broadcast_update_announce(
    state: &Arc<SharedCoreState>,
    manifest: ReleaseManifest,
) {
    let Ok(net) = state.net() else {
        return;
    };
    let local_did = state.local_device_id();
    let frame = ControlFrame::UpdateAnnounce(UpdateAnnounce {
        manifest: Some(manifest),
    });
    for route in net.routes() {
        if route.device_id == local_did
            || state.is_user_blocked(&route.user_id)
            || state.is_device_revoked(&route.device_id)
        {
            continue;
        }
        let _ = net
            .send_control_frame_to_peer_if_capable(
                route.device_id,
                CAP_SIGNED_UPDATE,
                frame.clone(),
                false,
            )
            .await;
    }
}

pub(super) async fn query_peer_for_update(
    state: &Arc<SharedCoreState>,
    peer_device_id: DeviceId,
) -> Result<(), CoreError> {
    let (target_platform, current_version) = {
        let mgr = match state.update_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        (mgr.target_platform.clone(), mgr.current_version.clone())
    };
    let net = state.net()?;
    let reply = net
        .send_control_frame_to_peer_if_capable(
            peer_device_id,
            CAP_SIGNED_UPDATE,
            ControlFrame::UpdateQuery(UpdateQuery {
                target_platform,
                current_version,
            }),
            true,
        )
        .await?;
    if let Some(ControlFrame::UpdateAnnounce(UpdateAnnounce {
        manifest: Some(manifest),
    })) = reply
    {
        let res = {
            let mut mgr = match state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.record_discovered_manifest(manifest, peer_device_id)
        };
        if let Ok(Some((verified_manifest, seeder_count))) = res {
            state.emit(CoreEvent::UpdateAvailable {
                manifest: verified_manifest,
                seeder_count,
            });
        }
    }
    Ok(())
}

pub(super) async fn finalize_downloaded_update(
    state: Arc<SharedCoreState>,
    dl: ActiveUpdateDownload,
    final_path: PathBuf,
) {
    let trusted_pks = {
        let mgr = match state.update_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        mgr.trusted_publisher_pks.clone()
    };

    let m_check = dl.manifest.clone();
    let p_check = final_path.clone();
    let verify_res = tokio::task::spawn_blocking(move || {
        verify_release_package_file(&m_check, &p_check, &trusted_pks)
    })
    .await;

    match verify_res {
        Ok(Ok(())) => {
            let manifest_path = match write_verified_manifest_alongside(&final_path, &dl.manifest) {
                Ok(p) => p,
                Err(err) => {
                    let reason = format!("保存更新清单失败：{err}");
                    {
                        let mut mgr = match state.update_manager.lock() {
                            Ok(g) => g,
                            Err(p) => p.into_inner(),
                        };
                        mgr.download_phase = UpdateDownloadPhase::Failed;
                        mgr.last_error = Some(reason.clone());
                    }
                    state.emit(CoreEvent::UpdateDownloadFailed {
                        version: dl.manifest.version,
                        reason,
                    });
                    return;
                }
            };

            let verified = VerifiedLocalRelease {
                manifest: dl.manifest.clone(),
                package_path: final_path.clone(),
                manifest_path,
                imported_at_ms: now_unix_ms(),
            };
            {
                let mut mgr = match state.update_manager.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                mgr.ready_to_install = Some(verified.clone());
                // Also become a verified seeder on the LAN once downloaded & doubly verified!
                let replace_shared = match &mgr.shared_release {
                    None => true,
                    Some(prev) => lm_proto::compare_versions(
                        &verified.manifest.version,
                        &prev.manifest.version,
                    )
                    .map(|ord| ord != std::cmp::Ordering::Less)
                    .unwrap_or(true),
                };
                if replace_shared {
                    mgr.shared_release = Some(verified);
                }
                mgr.download_phase = UpdateDownloadPhase::ReadyToInstall;
                mgr.last_error = None;
            }
            set_update_seeder_capability(&state, true);
            broadcast_update_announce(&state, dl.manifest.clone()).await;
            state.emit(CoreEvent::UpdateReadyToInstall {
                manifest: dl.manifest,
                package_path: final_path,
            });
        }
        Ok(Err(err)) => {
            let _ = std::fs::remove_file(&final_path);
            let reason = format!("安装包未通过安全校验，已自动拦截并清理：{err}");
            {
                let mut mgr = match state.update_manager.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                mgr.download_phase = UpdateDownloadPhase::Failed;
                mgr.last_error = Some(reason.clone());
            }
            state.emit(CoreEvent::UpdateDownloadFailed {
                version: dl.manifest.version,
                reason,
            });
        }
        Err(err) => {
            let reason = format!("安装包校验任务异常：{err}");
            {
                let mut mgr = match state.update_manager.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                mgr.download_phase = UpdateDownloadPhase::Failed;
                mgr.last_error = Some(reason.clone());
            }
            state.emit(CoreEvent::UpdateDownloadFailed {
                version: dl.manifest.version,
                reason,
            });
        }
    }
}
