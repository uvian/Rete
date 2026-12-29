use super::*;

fn sign_v2_with_local_device(
    state: &Arc<SharedCoreState>,
    meta: &mut GroupMetaSyncV2,
) -> Result<(), CoreError> {
    let dev_kp = {
        let id = state.identity.read().map_err(|_| CoreError::ShuttingDown)?;
        id.device_keypair()
    };
    dev_kp.sign_group_meta_v2(meta)?;
    Ok(())
}

fn try_sign_legacy_v1(
    state: &Arc<SharedCoreState>,
    meta_v2: &GroupMetaSyncV2,
) -> Option<GroupMetaSync> {
    let id = state.identity.read().ok()?;
    let ukp = id.user_keypair().ok()?;
    let mut legacy = GroupMetaSync {
        group_id: meta_v2.group_id.clone(),
        group_name: meta_v2.group_name.clone(),
        owner_uid: meta_v2.owner_uid,
        member_version: meta_v2.member_version,
        members: meta_v2.members.clone(),
        announcement: meta_v2.announcement.clone(),
        announcement_at_ms: meta_v2.announcement_at_ms,
        updated_at_ms: meta_v2.updated_at_ms,
        owner_signature: [0u8; 64],
    };
    ukp.sign_group_meta(&mut legacy).ok()?;
    Some(legacy)
}

fn validate_group_name(raw: &str) -> Result<String, CoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidArgument("群名称不能为空".into()));
    }
    if trimmed.len() > MAX_GROUP_NAME_BYTES {
        return Err(CoreError::InvalidArgument(format!(
            "群名称不能超过 {MAX_GROUP_NAME_BYTES} 字节"
        )));
    }
    Ok(trimmed.to_string())
}

fn validate_group_description(raw: &str) -> Result<String, CoreError> {
    let trimmed = raw.trim();
    if trimmed.len() > MAX_GROUP_DESCRIPTION_BYTES {
        return Err(CoreError::InvalidArgument(format!(
            "群描述不能超过 {MAX_GROUP_DESCRIPTION_BYTES} 字节"
        )));
    }
    Ok(trimmed.to_string())
}

/// Rebuilds and signs a `GroupMetaSyncV2` snapshot from SQLite when the local node is the group
/// owner (ensuring peers still receive up-to-date metadata and avatars after an app restart).
pub(crate) async fn build_signed_group_meta_v2_from_storage(
    state: &Arc<SharedCoreState>,
    group_id: &str,
    include_avatar_bytes: bool,
) -> Option<GroupMetaSyncV2> {
    let group = state
        .storage
        .get_group(group_id.to_string())
        .await
        .ok()
        .flatten()?;
    let local_uid = state.local_user_id();
    if group.owner_uid != id_to_hex(&local_uid) {
        return None;
    }
    let conv_title = state
        .storage
        .get_conversation(group.conv_id.clone())
        .await
        .ok()
        .flatten()
        .map(|c| c.title)
        .unwrap_or_else(|| {
            let short_gid: String = group_id.chars().take(8).collect();
            format!("Group {short_gid}")
        });
    let safe_title = truncate_utf8_bytes(&conv_title, MAX_GROUP_NAME_BYTES);
    let members: Vec<UserId> = state
        .storage
        .list_group_members(group_id.to_string())
        .await
        .ok()?
        .into_iter()
        .filter_map(|m| hex_to_id(&m.user_id).ok())
        .collect();
    let avatar_hash = group.avatar_hash.as_deref().and_then(|h| hex_to_id(h).ok());
    let avatar_bytes = if include_avatar_bytes && let Some(ref hash_hex) = group.avatar_hash {
        state
            .storage
            .get_cas_object(hash_hex.clone(), now_unix_ms() as i64)
            .await
            .ok()
            .flatten()
            .map(|(_, bytes)| bytes)
            .filter(|b| !b.is_empty() && b.len() <= MAX_GROUP_AVATAR_BYTES)
    } else {
        None
    };

    let signer_cert = state.local_device_cert();
    let mut meta = GroupMetaSyncV2 {
        group_id: group.group_id,
        group_name: safe_title,
        description: truncate_utf8_bytes(&group.description, MAX_GROUP_DESCRIPTION_BYTES),
        avatar_hash,
        avatar_bytes,
        owner_uid: local_uid,
        member_version: group.member_version.max(1) as u64,
        members,
        announcement: group.announcement,
        announcement_at_ms: group.announcement_at.max(0) as u64,
        updated_at_ms: group.updated_at.max(0) as u64,
        signer_cert,
        signer_signature: [0u8; 64],
    };
    sign_v2_with_local_device(state, &mut meta).ok()?;
    if let Ok(mut cache) = state.group_meta_v2_cache.write() {
        cache.insert(group_id.to_string(), meta.without_avatar_bytes());
    }
    Some(meta)
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

impl LimesCore {
    // -----------------------------------------------------------------------
    // 4. Decentralized Group Chat, Offline Catch-Up & Pinned Announcements
    // -----------------------------------------------------------------------

    /// Creates a new decentralized group (`group_id = ULID`), signs `GroupMetaSyncV2` with the
    /// local authorized `device_cert` + `dev_sk` (works on ANY paired device of the account, no
    /// `user_sk` required), persists metadata & members, and concurrently broadcasts to members.
    /// When `user_sk` is locally present, also signs legacy `GroupMetaSync` for older peers.
    pub async fn create_group(
        &self,
        name: String,
        mut member_user_ids: Vec<UserId>,
    ) -> Result<GroupRecord, CoreError> {
        let clean_name = validate_group_name(&name)?;
        let owner_uid = self.user_id();
        if !member_user_ids.contains(&owner_uid) {
            member_user_ids.push(owner_uid);
        }
        let mut dedup = Vec::new();
        let mut seen = HashSet::new();
        for uid in member_user_ids {
            if seen.insert(uid) {
                dedup.push(uid);
            }
        }

        let group_id = ulid::Ulid::new().to_string();
        let conv_id = group_conv_id(&group_id);
        let now_ms = now_unix_ms();

        let mut meta_v2 = GroupMetaSyncV2 {
            group_id: group_id.clone(),
            group_name: clean_name.clone(),
            description: String::new(),
            avatar_hash: None,
            avatar_bytes: None,
            owner_uid,
            member_version: 1,
            members: dedup.clone(),
            announcement: String::new(),
            announcement_at_ms: 0,
            updated_at_ms: now_ms,
            signer_cert: self.device_cert(),
            signer_signature: [0u8; 64],
        };
        sign_v2_with_local_device(&self.state, &mut meta_v2)?;
        let legacy_v1 = try_sign_legacy_v1(&self.state, &meta_v2);

        self.state
            .storage
            .upsert_conversation(ConversationRecord {
                conv_id: conv_id.clone(),
                conv_type: ConversationType::Group,
                title: clean_name,
                is_pinned: false,
                is_muted: false,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: now_ms as i64,
                is_hidden: false,
            })
            .await?;

        let owner_hex = id_to_hex(&owner_uid);
        let group_rec = GroupRecord {
            group_id: group_id.clone(),
            conv_id,
            owner_uid: owner_hex.clone(),
            member_version: 1,
            announcement: String::new(),
            announcement_at: 0,
            updated_at: now_ms as i64,
            avatar_hash: None,
            description: String::new(),
        };
        let member_records: Vec<GroupMemberRecord> = dedup
            .iter()
            .map(|uid| {
                let uid_hex = id_to_hex(uid);
                GroupMemberRecord {
                    group_id: group_id.clone(),
                    role: if uid_hex == owner_hex {
                        GroupRole::Owner
                    } else {
                        GroupRole::Member
                    },
                    user_id: uid_hex,
                    joined_at: now_ms as i64,
                }
            })
            .collect();

        self.state
            .storage
            .upsert_group_with_members(group_rec.clone(), member_records)
            .await?;

        if let Ok(mut cache) = self.state.group_meta_v2_cache.write() {
            cache.insert(group_id.clone(), meta_v2.without_avatar_bytes());
        }
        if let Some(ref v1) = legacy_v1
            && let Ok(mut cache) = self.state.group_meta_cache.write()
        {
            cache.insert(group_id.clone(), v1.clone());
        }

        self.state.emit(CoreEvent::GroupUpdated {
            group: group_rec.clone(),
            members: dedup.clone(),
        });

        broadcast_group_meta_v2(&self.state, &meta_v2, legacy_v1.as_ref(), &dedup).await;
        Ok(group_rec)
    }

    /// Updates group membership (owner-only), works on any authorized device belonging to
    /// `owner_uid` without requiring `user_sk`, increments `member_version`, re-signs
    /// `GroupMetaSyncV2` (plus legacy `GroupMetaSync` if `user_sk` is present), and broadcasts.
    pub async fn update_group_members(
        &self,
        group_id: String,
        mut new_member_uids: Vec<UserId>,
    ) -> Result<GroupRecord, CoreError> {
        let Some(existing) = self.state.storage.get_group(group_id.clone()).await? else {
            return Err(CoreError::GroupNotFound(group_id));
        };
        let local_uid = self.user_id();
        if existing.owner_uid != id_to_hex(&local_uid) {
            return Err(CoreError::NotGroupOwner);
        }

        if !new_member_uids.contains(&local_uid) {
            new_member_uids.push(local_uid);
        }
        let mut dedup = Vec::new();
        let mut seen = HashSet::new();
        for uid in new_member_uids {
            if seen.insert(uid) {
                dedup.push(uid);
            }
        }

        let conv = self
            .state
            .storage
            .get_conversation(existing.conv_id.clone())
            .await?;
        let raw_group_name = conv.map(|c| c.title).unwrap_or_else(|| {
            let short_gid: String = group_id.chars().take(8).collect();
            format!("Group {short_gid}")
        });
        let group_name = truncate_utf8_bytes(&raw_group_name, MAX_GROUP_NAME_BYTES);
        let now_ms = now_unix_ms().max((existing.updated_at.max(0) as u64).saturating_add(1));
        let next_ver = (existing.member_version + 1).max(1) as u64;
        let avatar_hash_bytes = existing
            .avatar_hash
            .as_deref()
            .and_then(|h| hex_to_id(h).ok());

        let mut meta_v2 = GroupMetaSyncV2 {
            group_id: group_id.clone(),
            group_name,
            description: truncate_utf8_bytes(&existing.description, MAX_GROUP_DESCRIPTION_BYTES),
            avatar_hash: avatar_hash_bytes,
            avatar_bytes: None,
            owner_uid: local_uid,
            member_version: next_ver,
            members: dedup.clone(),
            announcement: existing.announcement.clone(),
            announcement_at_ms: existing.announcement_at.max(0) as u64,
            updated_at_ms: now_ms,
            signer_cert: self.device_cert(),
            signer_signature: [0u8; 64],
        };
        sign_v2_with_local_device(&self.state, &mut meta_v2)?;
        let legacy_v1 = try_sign_legacy_v1(&self.state, &meta_v2);

        let owner_hex = id_to_hex(&local_uid);
        let updated_group = GroupRecord {
            group_id: group_id.clone(),
            conv_id: existing.conv_id,
            owner_uid: owner_hex.clone(),
            member_version: next_ver as i64,
            announcement: existing.announcement,
            announcement_at: existing.announcement_at,
            updated_at: now_ms as i64,
            avatar_hash: existing.avatar_hash,
            description: existing.description,
        };
        let member_records: Vec<GroupMemberRecord> = dedup
            .iter()
            .map(|uid| {
                let uid_hex = id_to_hex(uid);
                GroupMemberRecord {
                    group_id: group_id.clone(),
                    role: if uid_hex == owner_hex {
                        GroupRole::Owner
                    } else {
                        GroupRole::Member
                    },
                    user_id: uid_hex,
                    joined_at: now_ms as i64,
                }
            })
            .collect();

        self.state
            .storage
            .upsert_group_with_members(updated_group.clone(), member_records)
            .await?;
        if let Ok(mut cache) = self.state.group_meta_v2_cache.write() {
            cache.insert(group_id.clone(), meta_v2.without_avatar_bytes());
        }
        if let Some(ref v1) = legacy_v1
            && let Ok(mut cache) = self.state.group_meta_cache.write()
        {
            cache.insert(group_id, v1.clone());
        }
        self.state.emit(CoreEvent::GroupUpdated {
            group: updated_group.clone(),
            members: dedup.clone(),
        });

        broadcast_group_meta_v2(&self.state, &meta_v2, legacy_v1.as_ref(), &dedup).await;
        Ok(updated_group)
    }

    /// Updates a group's name, description, and/or avatar (strictly owner-only).
    ///
    /// - `avatar_bytes`: `None` keeps existing avatar, `Some(vec![])` clears avatar,
    ///   `Some(bytes)` validates size (`<= 512 KiB`) and image magic (PNG/JPEG/WebP/GIF)
    ///   and stores into pinned CAS.
    pub async fn update_group_profile(
        &self,
        group_id: String,
        name: Option<String>,
        description: Option<String>,
        avatar_bytes: Option<Vec<u8>>,
    ) -> Result<GroupRecord, CoreError> {
        let Some(existing) = self.state.storage.get_group(group_id.clone()).await? else {
            return Err(CoreError::GroupNotFound(group_id));
        };
        let local_uid = self.user_id();
        if existing.owner_uid != id_to_hex(&local_uid) {
            return Err(CoreError::NotGroupOwner);
        }

        let current_conv = self
            .state
            .storage
            .get_conversation(existing.conv_id.clone())
            .await?;
        let current_name = current_conv.map(|c| c.title).unwrap_or_else(|| {
            let short_gid: String = group_id.chars().take(8).collect();
            format!("Group {short_gid}")
        });
        let next_name = match name {
            Some(n) => validate_group_name(&n)?,
            None => truncate_utf8_bytes(&current_name, MAX_GROUP_NAME_BYTES),
        };
        let name_changed = next_name != current_name;

        let next_description = match description {
            Some(d) => validate_group_description(&d)?,
            None => truncate_utf8_bytes(&existing.description, MAX_GROUP_DESCRIPTION_BYTES),
        };

        let now_ms = now_unix_ms().max((existing.updated_at.max(0) as u64).saturating_add(1));
        let (next_avatar_hex, push_avatar_bytes) = match avatar_bytes {
            None => (existing.avatar_hash.clone(), None),
            Some(bytes) if bytes.is_empty() => (None, None),
            Some(bytes) => {
                if bytes.len() > MAX_GROUP_AVATAR_BYTES {
                    return Err(CoreError::InvalidArgument(
                        "群头像图片超过 512 KB 限制，请重新裁剪".into(),
                    ));
                }
                let Some(mime) = detect_strict_image_mime(&bytes) else {
                    return Err(CoreError::InvalidArgument(
                        "不支持的群头像图片格式，仅支持 PNG、JPEG、WebP 或 GIF".into(),
                    ));
                };
                let (cas_rec, _) = self
                    .state
                    .storage
                    .put_cas_object(bytes.clone(), mime.to_string(), true, now_ms as i64)
                    .await?;
                (Some(cas_rec.hash), Some(bytes))
            }
        };

        let members: Vec<UserId> = self
            .state
            .storage
            .list_group_members(group_id.clone())
            .await?
            .into_iter()
            .filter_map(|m| hex_to_id(&m.user_id).ok())
            .collect();
        let next_ver = (existing.member_version + 1).max(1) as u64;
        let next_avatar_hash_bytes = next_avatar_hex.as_deref().and_then(|h| hex_to_id(h).ok());

        let mut meta_v2 = GroupMetaSyncV2 {
            group_id: group_id.clone(),
            group_name: next_name.clone(),
            description: next_description.clone(),
            avatar_hash: next_avatar_hash_bytes,
            avatar_bytes: push_avatar_bytes,
            owner_uid: local_uid,
            member_version: next_ver,
            members: members.clone(),
            announcement: existing.announcement.clone(),
            announcement_at_ms: existing.announcement_at.max(0) as u64,
            updated_at_ms: now_ms,
            signer_cert: self.device_cert(),
            signer_signature: [0u8; 64],
        };
        sign_v2_with_local_device(&self.state, &mut meta_v2)?;
        let legacy_v1 = if name_changed {
            try_sign_legacy_v1(&self.state, &meta_v2)
        } else {
            None
        };

        let updated_group = self
            .state
            .storage
            .update_group_profile(
                group_id.clone(),
                existing.conv_id.clone(),
                next_name,
                next_description,
                next_avatar_hex,
                next_ver as i64,
                now_ms as i64,
            )
            .await?
            .ok_or_else(|| CoreError::GroupNotFound(group_id.clone()))?;

        if let Ok(mut cache) = self.state.group_meta_v2_cache.write() {
            cache.insert(group_id.clone(), meta_v2.without_avatar_bytes());
        }
        if let Some(ref v1) = legacy_v1
            && let Ok(mut cache) = self.state.group_meta_cache.write()
        {
            cache.insert(group_id, v1.clone());
        }

        self.state.emit(CoreEvent::GroupUpdated {
            group: updated_group.clone(),
            members: members.clone(),
        });

        broadcast_group_meta_v2(&self.state, &meta_v2, legacy_v1.as_ref(), &members).await;
        Ok(updated_group)
    }

    /// Sends a message to a decentralized group, persisting locally and fanning out to all
    /// currently online members' devices (offline members catch up via `SyncScope::Group`).
    pub async fn send_group_message(
        &self,
        group_id: String,
        text: String,
        reply_to_id: Option<String>,
        mentions: Vec<UserId>,
        mention_all: bool,
    ) -> Result<SendMessageReport, CoreError> {
        let Some(group) = self.state.storage.get_group(group_id.clone()).await? else {
            return Err(CoreError::GroupNotFound(group_id));
        };
        let members = self
            .state
            .storage
            .list_group_members(group_id.clone())
            .await?;

        let now_ms = now_unix_ms();
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let sanitized_mentions = MentionsExtra::sanitize_wire_uids(&mentions, &local_uid);
        let extra_json = MentionsExtra::merge_into_extra_json(
            None,
            &sanitized_mentions,
            mention_all,
            &local_uid,
        );
        let sort_ts = self.state.next_sort_ts(&group.conv_id, now_ms as i64).await;
        let msg_id = ulid::Ulid::new().to_string();

        let rec = MessageRecord {
            msg_id: msg_id.clone(),
            conv_id: group.conv_id.clone(),
            sender_uid: id_to_hex(&local_uid),
            sender_did: id_to_hex(&local_did),
            msg_type: MessageType::Text,
            content: text.clone(),
            reply_to_id: reply_to_id.clone(),
            status: MessageStatus::Sent,
            created_at: now_ms as i64,
            sort_ts,
            extra_json,
        };
        self.state.storage.insert_message(rec, None).await?;

        let wire = ChatMessage {
            msg_id: msg_id.clone(),
            conv_id: group.conv_id.clone(),
            group_id: Some(group_id),
            sender_uid: local_uid,
            sender_did: local_did,
            msg_type: MessageKind::Text,
            content: text,
            reply_to_id,
            mentions: sanitized_mentions,
            mention_all,
            is_auto_reply: false,
            created_at_ms: now_ms,
        };

        let net = self.state.net()?;
        let mut delivered_devices = 0usize;
        for m in members {
            let Ok(member_uid) = hex_to_id(&m.user_id) else {
                continue;
            };
            if member_uid == local_uid || self.state.is_user_blocked(&member_uid) {
                continue;
            }
            for did in self.state.online_devices_for_user(&member_uid) {
                if net.send_chat_to_peer(did, wire.clone()).await.is_ok() {
                    delivered_devices += 1;
                }
            }
        }
        // Mirror to own other devices.
        for own_did in self.state.own_other_online_devices() {
            let _ = net.send_chat_to_peer(own_did, wire.clone()).await;
        }

        if delivered_devices > 0 {
            let _ = self
                .state
                .storage
                .update_message_status(msg_id.clone(), MessageStatus::Delivered)
                .await;
        }

        Ok(SendMessageReport {
            msg_id,
            conv_id: group.conv_id,
            delivered_devices,
            queued_offline: false,
            offline_notice: None,
        })
    }

    /// Publishes a pinned group announcement linked with a new `msg_id` so member read receipts
    /// can track exactly who read the announcement.
    pub async fn publish_group_announcement(
        &self,
        group_id: String,
        announcement: String,
    ) -> Result<GroupAnnouncement, CoreError> {
        let Some(group) = self.state.storage.get_group(group_id.clone()).await? else {
            return Err(CoreError::GroupNotFound(group_id));
        };
        let now_ms = now_unix_ms();
        let msg_id = ulid::Ulid::new().to_string();
        let local_uid = self.user_id();
        let local_did = self.device_id();

        let ann = GroupAnnouncement {
            group_id: group_id.clone(),
            msg_id: msg_id.clone(),
            publisher_uid: local_uid,
            announcement: announcement.clone(),
            announcement_at_ms: now_ms,
        };
        ann.validate()?;

        let next_updated_ms = now_ms.max((group.updated_at.max(0) as u64).saturating_add(1));
        self.state
            .storage
            .update_group_announcement(
                group_id.clone(),
                announcement.clone(),
                now_ms as i64,
                next_updated_ms as i64,
            )
            .await?;

        // Insert linked announcement message locally so `get_group_message_read_status(group_id, msg_id)` works!
        let sort_ts = self.state.next_sort_ts(&group.conv_id, now_ms as i64).await;
        self.state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: msg_id.clone(),
                    conv_id: group.conv_id.clone(),
                    sender_uid: id_to_hex(&local_uid),
                    sender_did: id_to_hex(&local_did),
                    msg_type: MessageType::System,
                    content: format!("[群公告] {announcement}"),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: now_ms as i64,
                    sort_ts,
                    extra_json: None,
                },
                None,
            )
            .await?;

        // Refresh cached signed V2 (and V1 if holding `user_sk`) group meta so offline rejoining
        // members receive the latest pinned announcement automatically.
        if group.owner_uid == id_to_hex(&local_uid) {
            let _ = build_signed_group_meta_v2_from_storage(&self.state, &group_id, false).await;
            if let Ok(mut cache) = self.state.group_meta_cache.write()
                && let Some(meta) = cache.get_mut(&group_id)
            {
                let next_updated_ms = now_ms.max(meta.updated_at_ms.saturating_add(1));
                meta.announcement = announcement.clone();
                meta.announcement_at_ms = now_ms;
                meta.updated_at_ms = next_updated_ms;
                if let Ok(id) = self.state.identity.read()
                    && let Ok(ukp) = id.user_keypair()
                {
                    let _ = ukp.sign_group_meta(meta);
                }
            }
        }

        self.state.emit(CoreEvent::GroupAnnouncementUpdated {
            group_id: group_id.clone(),
            msg_id,
            publisher_uid: local_uid,
            announcement,
            announcement_at_ms: now_ms as i64,
        });

        let members = self.state.storage.list_group_members(group_id).await?;
        let net = self.state.net()?;
        for m in members {
            let Ok(uid) = hex_to_id(&m.user_id) else {
                continue;
            };
            if uid == local_uid || self.state.is_user_blocked(&uid) {
                continue;
            }
            for did in self.state.online_devices_for_user(&uid) {
                let _ = net
                    .send_control_frame_to_peer(
                        did,
                        ControlFrame::GroupAnnouncement(ann.clone()),
                        false,
                    )
                    .await;
            }
        }
        for own_did in self.state.own_other_online_devices() {
            let _ = net
                .send_control_frame_to_peer(
                    own_did,
                    ControlFrame::GroupAnnouncement(ann.clone()),
                    false,
                )
                .await;
        }

        Ok(ann)
    }

    /// Catches up missed messages, recalls, and read receipts for `group_id` from any online member
    /// using the clock-skew-tolerant 10-minute overlap window (`SYNC_OVERLAP_WINDOW_MS`).
    pub async fn sync_group(&self, group_id: String) -> Result<SyncReport, CoreError> {
        let members = self
            .state
            .storage
            .list_group_members(group_id.clone())
            .await?;
        let local_uid = self.user_id();
        for m in members {
            let Ok(uid) = hex_to_id(&m.user_id) else {
                continue;
            };
            if uid == local_uid || self.state.is_user_blocked(&uid) {
                continue;
            }
            for did in self.state.online_devices_for_user(&uid) {
                if let Ok(rep) = sync_group_from_device_inner(&self.state, &group_id, did).await {
                    return Ok(rep);
                }
            }
        }
        Ok(SyncReport {
            messages_inserted: 0,
            receipts_recorded: 0,
            recalls_applied: 0,
            batches: 0,
        })
    }

    /// Runs decentralized catch-up sync across all local groups.
    pub async fn sync_all_groups(&self) -> Result<SyncReport, CoreError> {
        let mut total = SyncReport {
            messages_inserted: 0,
            receipts_recorded: 0,
            recalls_applied: 0,
            batches: 0,
        };
        for group in self.state.storage.list_groups().await? {
            if let Ok(rep) = self.sync_group(group.group_id).await {
                total.messages_inserted += rep.messages_inserted;
                total.receipts_recorded += rep.receipts_recorded;
                total.recalls_applied += rep.recalls_applied;
                total.batches += rep.batches;
            }
        }
        Ok(total)
    }
}

pub(super) async fn broadcast_group_meta_v2(
    state: &Arc<SharedCoreState>,
    meta_v2: &GroupMetaSyncV2,
    legacy_v1: Option<&GroupMetaSync>,
    members: &[UserId],
) {
    let Ok(net) = state.net() else {
        return;
    };
    let local_uid = state.local_user_id();
    let mut targets = Vec::new();
    let mut seen_dids = HashSet::new();
    for &uid in members {
        if uid == local_uid || state.is_user_blocked(&uid) {
            continue;
        }
        for did in state.online_devices_for_user(&uid) {
            if seen_dids.insert(did) {
                targets.push(did);
            }
        }
    }
    for own_did in state.own_other_online_devices() {
        if seen_dids.insert(own_did) {
            targets.push(own_did);
        }
    }
    if targets.is_empty() {
        return;
    }

    let mut join_set = tokio::task::JoinSet::new();
    for did in targets {
        let net_cloned = Arc::clone(&net);
        let peer_cap_v2 = net
            .get_peer(&did)
            .map(|p| has_capability(p.capability_flags, CAP_GROUP_PROFILE));
        let v2_cloned = (peer_cap_v2 != Some(false)).then(|| meta_v2.clone());
        let v1_cloned = (peer_cap_v2 != Some(true))
            .then(|| legacy_v1.cloned())
            .flatten();
        join_set.spawn(async move {
            let timeout = Duration::from_millis(2500);
            if let Some(v2) = v2_cloned {
                let _ = tokio::time::timeout(
                    timeout,
                    net_cloned.send_control_frame_to_peer_if_capable(
                        did,
                        CAP_GROUP_PROFILE,
                        ControlFrame::GroupMetaSyncV2(Box::new(v2)),
                        false,
                    ),
                )
                .await;
            }
            if let Some(v1) = v1_cloned {
                let _ = tokio::time::timeout(
                    timeout,
                    net_cloned.send_control_frame_to_peer(
                        did,
                        ControlFrame::GroupMetaSync(v1),
                        false,
                    ),
                )
                .await;
            }
        });
    }

    while join_set.join_next().await.is_some() {}
}
