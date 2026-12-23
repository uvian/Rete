use super::*;

impl LimesCore {
    // -----------------------------------------------------------------------
    // 4. Decentralized Group Chat, Offline Catch-Up & Pinned Announcements
    // -----------------------------------------------------------------------

    /// Creates a new decentralized group (`group_id = ULID`), signs `GroupMetaSync` with `user_sk`,
    /// persists metadata & members, and broadcasts `GroupMetaSync` to online members.
    pub async fn create_group(
        &self,
        name: String,
        mut member_user_ids: Vec<UserId>,
    ) -> Result<GroupRecord, CoreError> {
        if name.trim().is_empty() {
            return Err(CoreError::InvalidArgument(
                "group name must not be empty".into(),
            ));
        }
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

        let mut meta = GroupMetaSync {
            group_id: group_id.clone(),
            group_name: name.clone(),
            owner_uid,
            member_version: 1,
            members: dedup.clone(),
            announcement: String::new(),
            announcement_at_ms: 0,
            updated_at_ms: now_ms,
            owner_signature: [0u8; 64],
        };
        {
            let id = self
                .state
                .identity
                .read()
                .map_err(|_| CoreError::ShuttingDown)?;
            id.user_keypair()?.sign_group_meta(&mut meta)?;
        }

        self.state
            .storage
            .upsert_conversation(ConversationRecord {
                conv_id: conv_id.clone(),
                conv_type: ConversationType::Group,
                title: name,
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

        if let Ok(mut cache) = self.state.group_meta_cache.write() {
            cache.insert(group_id.clone(), meta.clone());
        }

        self.state.emit(CoreEvent::GroupUpdated {
            group: group_rec.clone(),
            members: dedup.clone(),
        });

        broadcast_group_meta(&self.state, &meta, &dedup).await;
        Ok(group_rec)
    }

    /// Updates group membership (owner-only), increments `member_version`, re-signs `GroupMetaSync`,
    /// and broadcasts the new snapshot to members.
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
        let group_name = conv.map(|c| c.title).unwrap_or_else(|| {
            let short_gid: String = group_id.chars().take(8).collect();
            format!("Group {short_gid}")
        });
        let now_ms = now_unix_ms();
        let next_ver = (existing.member_version + 1).max(1) as u64;

        let mut meta = GroupMetaSync {
            group_id: group_id.clone(),
            group_name,
            owner_uid: local_uid,
            member_version: next_ver,
            members: dedup.clone(),
            announcement: existing.announcement.clone(),
            announcement_at_ms: existing.announcement_at.max(0) as u64,
            updated_at_ms: now_ms,
            owner_signature: [0u8; 64],
        };
        {
            let id = self
                .state
                .identity
                .read()
                .map_err(|_| CoreError::ShuttingDown)?;
            id.user_keypair()?.sign_group_meta(&mut meta)?;
        }

        let owner_hex = id_to_hex(&local_uid);
        let updated_group = GroupRecord {
            group_id: group_id.clone(),
            conv_id: existing.conv_id,
            owner_uid: owner_hex.clone(),
            member_version: next_ver as i64,
            announcement: existing.announcement,
            announcement_at: existing.announcement_at,
            updated_at: now_ms as i64,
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
        if let Ok(mut cache) = self.state.group_meta_cache.write() {
            cache.insert(group_id, meta.clone());
        }
        self.state.emit(CoreEvent::GroupUpdated {
            group: updated_group.clone(),
            members: dedup.clone(),
        });

        broadcast_group_meta(&self.state, &meta, &dedup).await;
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

        self.state
            .storage
            .update_group_announcement(
                group_id.clone(),
                announcement.clone(),
                now_ms as i64,
                now_ms as i64,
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

        // Update cached signed GroupMetaSync if we are the group owner so offline rejoining
        // members receive the latest pinned announcement automatically.
        if group.owner_uid == id_to_hex(&local_uid)
            && let Ok(mut cache) = self.state.group_meta_cache.write()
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

pub(super) async fn broadcast_group_meta(
    state: &Arc<SharedCoreState>,
    meta: &GroupMetaSync,
    members: &[UserId],
) {
    let Ok(net) = state.net() else {
        return;
    };
    let local_uid = state.local_user_id();
    for &uid in members {
        if uid == local_uid || state.is_user_blocked(&uid) {
            continue;
        }
        for did in state.online_devices_for_user(&uid) {
            let _ = net
                .send_control_frame_to_peer(did, ControlFrame::GroupMetaSync(meta.clone()), false)
                .await;
        }
    }
    for own_did in state.own_other_online_devices() {
        let _ = net
            .send_control_frame_to_peer(own_did, ControlFrame::GroupMetaSync(meta.clone()), false)
            .await;
    }
}
