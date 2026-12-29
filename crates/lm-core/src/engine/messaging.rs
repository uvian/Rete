use super::*;

impl LimesCore {
    /// Saves a note/message in the `'self'` conversation ("文件传输助手") and pushes it to all
    /// currently online own devices.
    pub async fn send_self_note(
        &self,
        text: String,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        let now_ms = now_unix_ms();
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let conv_id = self.state.ensure_self_conversation(now_ms as i64).await?;
        let sort_ts = self.state.next_sort_ts(&conv_id, now_ms as i64).await;
        let msg_id = ulid::Ulid::new().to_string();

        let rec = MessageRecord {
            msg_id: msg_id.clone(),
            conv_id: conv_id.clone(),
            sender_uid: id_to_hex(&local_uid),
            sender_did: id_to_hex(&local_did),
            msg_type: MessageType::Text,
            content: text.clone(),
            reply_to_id: reply_to_id.clone(),
            status: MessageStatus::Sent,
            created_at: now_ms as i64,
            sort_ts,
            extra_json: None,
        };
        self.state.storage.insert_message(rec, None).await?;

        let wire = ChatMessage {
            msg_id: msg_id.clone(),
            conv_id: conv_id.clone(),
            group_id: None,
            sender_uid: local_uid,
            sender_did: local_did,
            msg_type: MessageKind::Text,
            content: text,
            reply_to_id,
            mentions: Vec::new(),
            mention_all: false,
            is_auto_reply: false,
            created_at_ms: now_ms,
        };

        let mut delivered = 0usize;
        if let Ok(net) = self.state.net() {
            for own_did in self.state.own_other_online_devices() {
                if net.send_chat_to_peer(own_did, wire.clone()).await.is_ok() {
                    delivered += 1;
                }
            }
        }
        if delivered > 0 {
            let _ = self
                .state
                .storage
                .update_message_status(msg_id.clone(), MessageStatus::Delivered)
                .await;
        }

        Ok(SendMessageReport {
            msg_id,
            conv_id,
            delivered_devices: delivered,
            queued_offline: false,
            offline_notice: None,
        })
    }

    /// Pushes a Stream `0x04` `ClipboardSync` frame ONLY to verified online devices of our own account.
    pub async fn sync_clipboard(&self, payload: ClipboardPayload) -> Result<usize, CoreError> {
        let net = self.state.net()?;
        let frame = EphemeralFrame::ClipboardSync(ClipboardSync {
            sender_uid: self.user_id(),
            sender_did: self.device_id(),
            payload,
            sent_at_ms: now_unix_ms(),
        });
        let mut sent = 0usize;
        for own_did in self.state.own_other_online_devices() {
            if net
                .send_ephemeral_to_peer(own_did, frame.clone(), false)
                .await
                .is_ok()
            {
                sent += 1;
            }
        }
        Ok(sent)
    }

    /// Sends a non-persisted Stream `0x04` typing indicator to `target_user_id`'s online devices.
    pub async fn send_typing(
        &self,
        conv_id: String,
        target_user_id: UserId,
        is_typing: bool,
    ) -> Result<(), CoreError> {
        if self.state.is_user_blocked(&target_user_id) {
            return Ok(());
        }
        let net = self.state.net()?;
        let frame = EphemeralFrame::Typing(TypingIndicator {
            conv_id,
            sender_uid: self.user_id(),
            is_typing,
        });
        for did in self.state.online_devices_for_user(&target_user_id) {
            let _ = net.send_ephemeral_to_peer(did, frame.clone(), false).await;
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // 3. Direct Messaging, Offline Outbox Auto-Retry, Recall & Broadcast
    // -----------------------------------------------------------------------

    /// Sends a DM to `target_user_id`, persisting locally, delivering to all online devices,
    /// mirroring to own online devices, and queueing into `delivery_outbox` + surfacing any
    /// pre-synced `offline_notice` when the colleague is completely offline.
    pub async fn send_direct_message(
        &self,
        target_user_id: UserId,
        text: String,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        if self.state.is_user_blocked(&target_user_id) {
            return Err(CoreError::PeerBlocked);
        }

        let now_ms = now_unix_ms();
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let conv_id = if target_user_id == local_uid {
            self.state.ensure_self_conversation(now_ms as i64).await?
        } else {
            self.state
                .ensure_dm_conversation(&target_user_id, None, now_ms as i64)
                .await?
        };

        let sort_ts = self.state.next_sort_ts(&conv_id, now_ms as i64).await;
        let msg_id = ulid::Ulid::new().to_string();
        let rec = MessageRecord {
            msg_id: msg_id.clone(),
            conv_id: conv_id.clone(),
            sender_uid: id_to_hex(&local_uid),
            sender_did: id_to_hex(&local_did),
            msg_type: MessageType::Text,
            content: text.clone(),
            reply_to_id: reply_to_id.clone(),
            status: MessageStatus::Sending,
            created_at: now_ms as i64,
            sort_ts,
            extra_json: None,
        };
        self.state.storage.insert_message(rec, None).await?;

        let wire = ChatMessage {
            msg_id: msg_id.clone(),
            conv_id: conv_id.clone(),
            group_id: None,
            sender_uid: local_uid,
            sender_did: local_did,
            msg_type: MessageKind::Text,
            content: text,
            reply_to_id,
            mentions: Vec::new(),
            mention_all: false,
            is_auto_reply: false,
            created_at_ms: now_ms,
        };

        let net = self.state.net()?;
        let target_devices = self.state.online_devices_for_user(&target_user_id);
        let mut delivered_devices = 0usize;

        for did in &target_devices {
            match net.send_chat_to_peer(*did, wire.clone()).await {
                Ok(_) => {
                    delivered_devices += 1;
                }
                Err(err) => {
                    debug!(%err, "DM send to online device failed");
                }
            }
        }

        // Mirror to our own other online devices so multi-device history stays real-time.
        if target_user_id != local_uid {
            for own_did in self.state.own_other_online_devices() {
                let _ = net.send_chat_to_peer(own_did, wire.clone()).await;
            }
        }

        let mut queued_offline = false;
        let mut offline_notice = None;

        if delivered_devices > 0 {
            let _ = self
                .state
                .storage
                .update_message_status(msg_id.clone(), MessageStatus::Delivered)
                .await;
            self.state.emit(CoreEvent::MessageStatusUpdated {
                msg_id: msg_id.clone(),
                conv_id: conv_id.clone(),
                status: MessageStatus::Delivered,
            });
        } else if target_user_id != local_uid {
            queued_offline = true;
            let _ = self
                .state
                .storage
                .update_message_status(msg_id.clone(), MessageStatus::Sent)
                .await;
            self.state
                .storage
                .enqueue_outbox(DeliveryOutboxRecord {
                    msg_id: msg_id.clone(),
                    target_user_id: id_to_hex(&target_user_id),
                    attempts: 0,
                    next_retry_at: now_ms as i64,
                    created_at: now_ms as i64,
                })
                .await?;

            // Surface pre-synced `offline_notice` banner immediately when peer is offline.
            if let Ok(Some(peer_rec)) = self
                .state
                .storage
                .get_peer(id_to_hex(&target_user_id))
                .await
                && !peer_rec.offline_notice.trim().is_empty()
            {
                let notice = peer_rec.offline_notice;
                self.state.emit(CoreEvent::OfflineNoticeShown {
                    user_id: target_user_id,
                    notice: notice.clone(),
                });
                offline_notice = Some(notice);
            }
        }

        Ok(SendMessageReport {
            msg_id,
            conv_id,
            delivered_devices,
            queued_offline,
            offline_notice,
        })
    }

    /// Manual-IP direct chat fallback (for L3 VLANs without broadcast or `cli-node --msg`).
    pub async fn send_direct_message_to_addr(
        &self,
        addr: SocketAddr,
        text: String,
    ) -> Result<DeliveryAck, CoreError> {
        let net = self.state.net()?;
        let now_ms = now_unix_ms();
        let msg = ChatMessage {
            msg_id: ulid::Ulid::new().to_string(),
            conv_id: format!("dm:{addr}"),
            group_id: None,
            sender_uid: self.user_id(),
            sender_did: self.device_id(),
            msg_type: MessageKind::Text,
            content: text,
            reply_to_id: None,
            mentions: Vec::new(),
            mention_all: false,
            is_auto_reply: false,
            created_at_ms: now_ms,
        };
        Ok(net.send_chat_message(addr, None, msg).await?)
    }

    /// Immediately flushes due `delivery_outbox` entries (optionally filtered to `target_user_id`).
    pub async fn flush_outbox_for_user(
        &self,
        target_user_id: Option<UserId>,
    ) -> Result<usize, CoreError> {
        drain_outbox_once(&self.state, target_user_id).await
    }

    /// Recalls a message previously sent by our account and notifies relevant online peers.
    pub async fn recall_message(&self, msg_id: String) -> Result<bool, CoreError> {
        let Some(msg) = self.state.storage.get_message(msg_id.clone()).await? else {
            return Ok(false);
        };
        let local_uid = self.user_id();
        if msg.sender_uid != id_to_hex(&local_uid) {
            return Err(CoreError::InvalidArgument(
                "cannot recall a message sent by another user".into(),
            ));
        }
        // Clean up `burn_media/` and deadline BEFORE `recall_message`, because SQLite
        // `recall_message` clears `extra_json = NULL`.
        cleanup_burn_media_for_message(&self.state, &msg_id).await;
        let changed = self.state.storage.recall_message(msg_id.clone()).await?;
        if !changed {
            return Ok(false);
        }

        let recall = MessageRecall {
            msg_id: msg_id.clone(),
            conv_id: msg.conv_id.clone(),
            sender_uid: local_uid,
            recalled_at_ms: now_unix_ms(),
        };
        self.state.emit(CoreEvent::MessageRecalled {
            msg_id,
            conv_id: msg.conv_id.clone(),
            sender_uid: local_uid,
        });

        let mut target_users = Vec::new();
        if let Some(uid_hex) = msg.conv_id.strip_prefix("dm:") {
            if let Ok(uid) = hex_to_id(uid_hex) {
                target_users.push(uid);
            }
        } else if let Some(gid) = msg.conv_id.strip_prefix("grp:") {
            for m in self
                .state
                .storage
                .list_group_members(gid.to_string())
                .await?
            {
                if let Ok(uid) = hex_to_id(&m.user_id)
                    && uid != local_uid
                {
                    target_users.push(uid);
                }
            }
        }

        if let Ok(net) = self.state.net() {
            for uid in target_users {
                for did in self.state.online_devices_for_user(&uid) {
                    let _ = net
                        .send_control_frame_to_peer(
                            did,
                            ControlFrame::MessageRecall(recall.clone()),
                            false,
                        )
                        .await;
                }
            }
            for own_did in self.state.own_other_online_devices() {
                let _ = net
                    .send_control_frame_to_peer(
                        own_did,
                        ControlFrame::MessageRecall(recall.clone()),
                        false,
                    )
                    .await;
            }
        }

        Ok(true)
    }

    /// Group-less batch broadcast of a text message: sends an independent DM to each recipient
    /// WITHOUT creating any group conversation (preserving offline Outbox & notice semantics).
    pub async fn broadcast_text_message(
        &self,
        target_user_ids: Vec<UserId>,
        text: String,
    ) -> Result<BroadcastReport, CoreError> {
        let mut seen = HashSet::new();
        let mut outcomes = Vec::new();

        for uid in target_user_ids {
            if !seen.insert(uid) {
                continue;
            }
            match self.send_direct_message(uid, text.clone(), None).await {
                Ok(rep) => {
                    let status = if rep.queued_offline {
                        BroadcastStatus::QueuedOffline {
                            offline_notice: rep.offline_notice,
                        }
                    } else {
                        BroadcastStatus::Delivered {
                            delivered_devices: rep.delivered_devices,
                        }
                    };
                    outcomes.push(BroadcastRecipientOutcome {
                        user_id: uid,
                        msg_id: Some(rep.msg_id),
                        status,
                    });
                }
                Err(err) => {
                    outcomes.push(BroadcastRecipientOutcome {
                        user_id: uid,
                        msg_id: None,
                        status: BroadcastStatus::Failed(err.to_string()),
                    });
                }
            }
        }

        Ok(BroadcastReport { outcomes })
    }

    /// Group-less batch broadcast of a file: enqueues an independent DM file transfer to each
    /// recipient WITHOUT creating any group conversation.
    pub async fn broadcast_file(
        &self,
        target_user_ids: Vec<UserId>,
        file_path: PathBuf,
    ) -> Result<BroadcastReport, CoreError> {
        let mut seen = HashSet::new();
        let mut outcomes = Vec::new();

        for uid in target_user_ids {
            if !seen.insert(uid) {
                continue;
            }
            match self.enqueue_file_send(uid, file_path.clone()).await {
                Ok(info) => {
                    outcomes.push(BroadcastRecipientOutcome {
                        user_id: uid,
                        msg_id: Some(info.msg_id),
                        status: BroadcastStatus::QueuedTransfer {
                            transfer_id: info.transfer_id,
                        },
                    });
                }
                Err(err) => {
                    outcomes.push(BroadcastRecipientOutcome {
                        user_id: uid,
                        msg_id: None,
                        status: BroadcastStatus::Failed(err.to_string()),
                    });
                }
            }
        }

        Ok(BroadcastReport { outcomes })
    }

    // -----------------------------------------------------------------------
    // 6. Single-Chat & Group-Chat Read Receipts
    // -----------------------------------------------------------------------

    /// Marks `msg_ids` in `conv_id` as read locally, clears conversation unread count, and pushes
    /// `ControlFrame::ReadReceipt` to the sender(s) / group members and own devices.
    pub async fn mark_messages_read(
        &self,
        conv_id: String,
        msg_ids: Vec<String>,
    ) -> Result<usize, CoreError> {
        let _ = self.state.storage.clear_unread(conv_id.clone()).await?;
        if msg_ids.is_empty() {
            return Ok(0);
        }

        let now_ms = now_unix_ms();
        let local_uid = self.user_id();
        let recorded = self
            .state
            .storage
            .record_read_receipts(msg_ids.clone(), id_to_hex(&local_uid), now_ms as i64)
            .await?;

        let receipt = ReadReceipt {
            conv_id: conv_id.clone(),
            msg_ids,
            reader_uid: local_uid,
            read_at_ms: now_ms,
        };

        let mut target_users = Vec::new();
        if let Some(uid_hex) = conv_id.strip_prefix("dm:") {
            if let Ok(uid) = hex_to_id(uid_hex)
                && uid != local_uid
            {
                target_users.push(uid);
            }
        } else if let Some(gid) = conv_id.strip_prefix("grp:") {
            for m in self
                .state
                .storage
                .list_group_members(gid.to_string())
                .await?
            {
                if let Ok(uid) = hex_to_id(&m.user_id)
                    && uid != local_uid
                {
                    target_users.push(uid);
                }
            }
        }

        if let Ok(net) = self.state.net() {
            if self.state.send_read_receipts.load(Ordering::Acquire) {
                for uid in target_users {
                    if self.state.is_user_blocked(&uid) {
                        continue;
                    }
                    for did in self.state.online_devices_for_user(&uid) {
                        let _ = net
                            .send_control_frame_to_peer(
                                did,
                                ControlFrame::ReadReceipt(receipt.clone()),
                                false,
                            )
                            .await;
                    }
                }
            }
            for own_did in self.state.own_other_online_devices() {
                let _ = net
                    .send_control_frame_to_peer(
                        own_did,
                        ControlFrame::ReadReceipt(receipt.clone()),
                        false,
                    )
                    .await;
            }
        }

        Ok(recorded)
    }

    pub async fn get_message_read_receipts(
        &self,
        msg_id: String,
    ) -> Result<Vec<ReadReceiptRecord>, CoreError> {
        Ok(self.state.storage.list_read_receipts(msg_id).await?)
    }

    pub async fn get_group_message_read_status(
        &self,
        group_id: String,
        msg_id: String,
    ) -> Result<GroupReadStatus, CoreError> {
        Ok(self
            .state
            .storage
            .get_group_message_read_status(group_id, msg_id, None)
            .await?)
    }

    // -----------------------------------------------------------------------
    // 6B. Telegram-Style Message Reactions & Custom CAS Stickers (Fix-4)
    // -----------------------------------------------------------------------

    /// Toggles an emoji reaction by the local user on `msg_id`, persisting the state (with
    /// tombstone on cancel), emitting `CoreEvent::MessageReactionUpdated`, and broadcasting
    /// `ControlFrame::MessageReaction` ONLY to peers advertising `CAP_REACTIONS`.
    pub async fn toggle_message_reaction(
        &self,
        msg_id: String,
        emoji: String,
    ) -> Result<MessageReactionRecord, CoreError> {
        let trimmed = emoji.trim().to_string();
        if trimmed.is_empty() || trimmed.len() > MAX_REACTION_EMOJI_BYTES {
            return Err(CoreError::InvalidArgument(
                "reaction emoji must be 1..=32 UTF-8 bytes".to_string(),
            ));
        }

        let Some(msg) = self.state.storage.get_message(msg_id.clone()).await? else {
            return Err(CoreError::InvalidArgument(format!(
                "message not found: {msg_id}"
            )));
        };
        if msg
            .extra_json
            .as_deref()
            .and_then(BurnExtra::parse)
            .is_some()
        {
            return Err(CoreError::InvalidArgument(
                "阅后即焚消息不支持表情回应".to_string(),
            ));
        }

        let local_uid = self.user_id();
        let local_uid_hex = id_to_hex(&local_uid);
        let currently_active = self
            .state
            .storage
            .has_active_reaction(msg_id.clone(), local_uid_hex.clone(), trimmed.clone())
            .await?;
        let removed = currently_active;
        let now_ms = now_unix_ms();

        let rec = MessageReactionRecord {
            msg_id: msg_id.clone(),
            user_id: local_uid_hex,
            emoji: trimmed.clone(),
            removed,
            updated_at: now_ms as i64,
        };
        self.state
            .storage
            .upsert_message_reaction(rec.clone())
            .await?;

        self.state.emit(CoreEvent::MessageReactionUpdated {
            msg_id: msg_id.clone(),
            conv_id: msg.conv_id.clone(),
            user_id: local_uid,
            emoji: trimmed.clone(),
            removed,
            updated_at_ms: now_ms as i64,
        });

        let wire = MessageReaction {
            msg_id,
            conv_id: msg.conv_id.clone(),
            user_id: local_uid,
            emoji: trimmed,
            removed,
            updated_at_ms: now_ms,
        };

        let mut target_users = Vec::new();
        if let Some(uid_hex) = msg.conv_id.strip_prefix("dm:") {
            if let Ok(uid) = hex_to_id(uid_hex)
                && uid != local_uid
            {
                target_users.push(uid);
            }
        } else if let Some(gid) = msg.conv_id.strip_prefix("grp:") {
            for m in self
                .state
                .storage
                .list_group_members(gid.to_string())
                .await?
            {
                if let Ok(uid) = hex_to_id(&m.user_id)
                    && uid != local_uid
                {
                    target_users.push(uid);
                }
            }
        }

        if let Ok(net) = self.state.net() {
            for uid in target_users {
                if self.state.is_user_blocked(&uid) {
                    continue;
                }
                for did in self.state.online_devices_for_user(&uid) {
                    let _ = net
                        .send_control_frame_to_peer_if_capable(
                            did,
                            CAP_REACTIONS,
                            ControlFrame::MessageReaction(wire.clone()),
                            false,
                        )
                        .await;
                }
            }
            for own_did in self.state.own_other_online_devices() {
                let _ = net
                    .send_control_frame_to_peer_if_capable(
                        own_did,
                        CAP_REACTIONS,
                        ControlFrame::MessageReaction(wire.clone()),
                        false,
                    )
                    .await;
            }
        }

        Ok(rec)
    }

    /// Sends a custom sticker (backed by pinned CAS `cas_hash`) into `conv_id` (`self`, `dm:*`,
    /// or `grp:*`), persisting compact `extra_json` locally and delivering an E2EE wire envelope
    /// over Stream `0x01` (with offline outbox support for DMs).
    #[allow(clippy::too_many_arguments)]
    pub async fn send_sticker_message(
        &self,
        conv_id: String,
        cas_hash: String,
        name: String,
        mime_type: String,
        width: u32,
        height: u32,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        let now_ms = now_unix_ms();
        let Some((_, bytes)) = self
            .state
            .storage
            .get_cas_object(cas_hash.clone(), now_ms as i64)
            .await?
        else {
            return Err(CoreError::InvalidArgument(format!(
                "sticker CAS object not found: {cas_hash}"
            )));
        };
        if bytes.is_empty() || bytes.len() > MAX_STICKER_BYTES {
            return Err(CoreError::InvalidArgument(
                "sticker payload exceeds 2 MiB limit".to_string(),
            ));
        }

        let local_uid = self.user_id();
        let local_did = self.device_id();
        let clean_name = name.trim().to_string();
        let display_content = if clean_name.is_empty() {
            "自定义表情".to_string()
        } else {
            clean_name.clone()
        };
        let extra = StickerExtra {
            kind: "sticker".to_string(),
            cas_hash: cas_hash.clone(),
            mime_type: mime_type.clone(),
            width,
            height,
            name: clean_name.clone(),
        };
        let extra_json =
            serde_json::to_string(&extra).map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        let wire_content = serde_json::to_string(&StickerWireEnvelope {
            limes_kind: "sticker".to_string(),
            cas_hash,
            mime_type,
            width,
            height,
            name: clean_name,
            data_b64: encode_base64(&bytes),
        })
        .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        let msg_id = ulid::Ulid::new().to_string();

        if conv_id == SELF_CONV_ID {
            let cid = self.state.ensure_self_conversation(now_ms as i64).await?;
            let sort_ts = self.state.next_sort_ts(&cid, now_ms as i64).await;
            let rec = MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: cid.clone(),
                sender_uid: id_to_hex(&local_uid),
                sender_did: id_to_hex(&local_did),
                msg_type: MessageType::Image,
                content: display_content,
                reply_to_id: reply_to_id.clone(),
                status: MessageStatus::Delivered,
                created_at: now_ms as i64,
                sort_ts,
                extra_json: Some(extra_json),
            };
            self.state.storage.insert_message(rec, None).await?;

            let wire = ChatMessage {
                msg_id: msg_id.clone(),
                conv_id: cid.clone(),
                group_id: None,
                sender_uid: local_uid,
                sender_did: local_did,
                msg_type: MessageKind::Image,
                content: wire_content,
                reply_to_id,
                mentions: Vec::new(),
                mention_all: false,
                is_auto_reply: false,
                created_at_ms: now_ms,
            };
            let mut delivered = 0usize;
            if let Ok(net) = self.state.net() {
                for own_did in self.state.own_other_online_devices() {
                    if net.send_chat_to_peer(own_did, wire.clone()).await.is_ok() {
                        delivered += 1;
                    }
                }
            }
            return Ok(SendMessageReport {
                msg_id,
                conv_id: cid,
                delivered_devices: delivered,
                queued_offline: false,
                offline_notice: None,
            });
        }

        if let Some(uid_hex) = conv_id.strip_prefix("dm:") {
            let target_uid = hex_to_id(uid_hex)?;
            if self.state.is_user_blocked(&target_uid) {
                return Err(CoreError::PeerBlocked);
            }
            let cid = self
                .state
                .ensure_dm_conversation(&target_uid, None, now_ms as i64)
                .await?;
            let sort_ts = self.state.next_sort_ts(&cid, now_ms as i64).await;
            let rec = MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: cid.clone(),
                sender_uid: id_to_hex(&local_uid),
                sender_did: id_to_hex(&local_did),
                msg_type: MessageType::Image,
                content: display_content,
                reply_to_id: reply_to_id.clone(),
                status: MessageStatus::Sending,
                created_at: now_ms as i64,
                sort_ts,
                extra_json: Some(extra_json),
            };
            self.state.storage.insert_message(rec, None).await?;

            let wire = ChatMessage {
                msg_id: msg_id.clone(),
                conv_id: cid.clone(),
                group_id: None,
                sender_uid: local_uid,
                sender_did: local_did,
                msg_type: MessageKind::Image,
                content: wire_content,
                reply_to_id,
                mentions: Vec::new(),
                mention_all: false,
                is_auto_reply: false,
                created_at_ms: now_ms,
            };

            let net = self.state.net()?;
            let target_devices = self.state.online_devices_for_user(&target_uid);
            let mut delivered_devices = 0usize;
            for did in &target_devices {
                if net.send_chat_to_peer(*did, wire.clone()).await.is_ok() {
                    delivered_devices += 1;
                }
            }
            for own_did in self.state.own_other_online_devices() {
                let _ = net.send_chat_to_peer(own_did, wire.clone()).await;
            }

            let mut queued_offline = false;
            let mut offline_notice = None;
            if delivered_devices > 0 {
                let _ = self
                    .state
                    .storage
                    .update_message_status(msg_id.clone(), MessageStatus::Delivered)
                    .await;
                self.state.emit(CoreEvent::MessageStatusUpdated {
                    msg_id: msg_id.clone(),
                    conv_id: cid.clone(),
                    status: MessageStatus::Delivered,
                });
            } else {
                queued_offline = true;
                let _ = self
                    .state
                    .storage
                    .update_message_status(msg_id.clone(), MessageStatus::Sent)
                    .await;
                self.state
                    .storage
                    .enqueue_outbox(DeliveryOutboxRecord {
                        msg_id: msg_id.clone(),
                        target_user_id: id_to_hex(&target_uid),
                        attempts: 0,
                        next_retry_at: now_ms as i64,
                        created_at: now_ms as i64,
                    })
                    .await?;
                if let Ok(Some(peer_rec)) =
                    self.state.storage.get_peer(id_to_hex(&target_uid)).await
                    && !peer_rec.offline_notice.trim().is_empty()
                {
                    let notice = peer_rec.offline_notice;
                    self.state.emit(CoreEvent::OfflineNoticeShown {
                        user_id: target_uid,
                        notice: notice.clone(),
                    });
                    offline_notice = Some(notice);
                }
            }

            return Ok(SendMessageReport {
                msg_id,
                conv_id: cid,
                delivered_devices,
                queued_offline,
                offline_notice,
            });
        }

        if let Some(gid) = conv_id.strip_prefix("grp:") {
            let group_id = gid.to_string();
            let Some(group) = self.state.storage.get_group(group_id.clone()).await? else {
                return Err(CoreError::GroupNotFound(group_id));
            };
            let members = self
                .state
                .storage
                .list_group_members(group_id.clone())
                .await?;
            let sort_ts = self.state.next_sort_ts(&group.conv_id, now_ms as i64).await;
            let rec = MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: group.conv_id.clone(),
                sender_uid: id_to_hex(&local_uid),
                sender_did: id_to_hex(&local_did),
                msg_type: MessageType::Image,
                content: display_content,
                reply_to_id: reply_to_id.clone(),
                status: MessageStatus::Sent,
                created_at: now_ms as i64,
                sort_ts,
                extra_json: Some(extra_json),
            };
            self.state.storage.insert_message(rec, None).await?;

            let wire = ChatMessage {
                msg_id: msg_id.clone(),
                conv_id: group.conv_id.clone(),
                group_id: Some(group_id),
                sender_uid: local_uid,
                sender_did: local_did,
                msg_type: MessageKind::Image,
                content: wire_content,
                reply_to_id,
                mentions: Vec::new(),
                mention_all: false,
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
            return Ok(SendMessageReport {
                msg_id,
                conv_id: group.conv_id,
                delivered_devices,
                queued_offline: false,
                offline_notice: None,
            });
        }

        Err(CoreError::InvalidArgument(format!(
            "unknown conversation id: {conv_id}"
        )))
    }

    // -----------------------------------------------------------------------
    // 6C. Collaborative Office Micro-App Cards (Fix-5: Strong-Ack & Poll/Jielong)
    // -----------------------------------------------------------------------

    /// Shared helper delivering a structured collaborative card (`MessageType::Text` + `extra_json`
    /// + wire JSON envelope) to `self`, `dm:*`, or `grp:*` with full outbox & multi-device mirror.
    async fn send_collab_card_inner(
        &self,
        conv_id: String,
        display_content: String,
        extra_json: String,
        wire_content: String,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        let now_ms = now_unix_ms();
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let msg_id = ulid::Ulid::new().to_string();

        if conv_id == SELF_CONV_ID {
            let cid = self.state.ensure_self_conversation(now_ms as i64).await?;
            let sort_ts = self.state.next_sort_ts(&cid, now_ms as i64).await;
            let rec = MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: cid.clone(),
                sender_uid: id_to_hex(&local_uid),
                sender_did: id_to_hex(&local_did),
                msg_type: MessageType::Text,
                content: display_content,
                reply_to_id: reply_to_id.clone(),
                status: MessageStatus::Delivered,
                created_at: now_ms as i64,
                sort_ts,
                extra_json: Some(extra_json),
            };
            self.state.storage.insert_message(rec, None).await?;

            let wire = ChatMessage {
                msg_id: msg_id.clone(),
                conv_id: cid.clone(),
                group_id: None,
                sender_uid: local_uid,
                sender_did: local_did,
                msg_type: MessageKind::Text,
                content: wire_content,
                reply_to_id,
                mentions: Vec::new(),
                mention_all: false,
                is_auto_reply: false,
                created_at_ms: now_ms,
            };
            let mut delivered = 0usize;
            if let Ok(net) = self.state.net() {
                for own_did in self.state.own_other_online_devices() {
                    if net.send_chat_to_peer(own_did, wire.clone()).await.is_ok() {
                        delivered += 1;
                    }
                }
            }
            return Ok(SendMessageReport {
                msg_id,
                conv_id: cid,
                delivered_devices: delivered,
                queued_offline: false,
                offline_notice: None,
            });
        }

        if let Some(uid_hex) = conv_id.strip_prefix("dm:") {
            let target_uid = hex_to_id(uid_hex)?;
            if self.state.is_user_blocked(&target_uid) {
                return Err(CoreError::PeerBlocked);
            }
            let cid = self
                .state
                .ensure_dm_conversation(&target_uid, None, now_ms as i64)
                .await?;
            let sort_ts = self.state.next_sort_ts(&cid, now_ms as i64).await;
            let rec = MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: cid.clone(),
                sender_uid: id_to_hex(&local_uid),
                sender_did: id_to_hex(&local_did),
                msg_type: MessageType::Text,
                content: display_content,
                reply_to_id: reply_to_id.clone(),
                status: MessageStatus::Sending,
                created_at: now_ms as i64,
                sort_ts,
                extra_json: Some(extra_json),
            };
            self.state.storage.insert_message(rec, None).await?;

            let wire = ChatMessage {
                msg_id: msg_id.clone(),
                conv_id: cid.clone(),
                group_id: None,
                sender_uid: local_uid,
                sender_did: local_did,
                msg_type: MessageKind::Text,
                content: wire_content,
                reply_to_id,
                mentions: Vec::new(),
                mention_all: false,
                is_auto_reply: false,
                created_at_ms: now_ms,
            };

            let net = self.state.net()?;
            let target_devices = self.state.online_devices_for_user(&target_uid);
            let mut delivered_devices = 0usize;
            for did in &target_devices {
                if net.send_chat_to_peer(*did, wire.clone()).await.is_ok() {
                    delivered_devices += 1;
                }
            }
            for own_did in self.state.own_other_online_devices() {
                let _ = net.send_chat_to_peer(own_did, wire.clone()).await;
            }

            let mut queued_offline = false;
            let mut offline_notice = None;
            if delivered_devices > 0 {
                let _ = self
                    .state
                    .storage
                    .update_message_status(msg_id.clone(), MessageStatus::Delivered)
                    .await;
                self.state.emit(CoreEvent::MessageStatusUpdated {
                    msg_id: msg_id.clone(),
                    conv_id: cid.clone(),
                    status: MessageStatus::Delivered,
                });
            } else {
                queued_offline = true;
                let _ = self
                    .state
                    .storage
                    .update_message_status(msg_id.clone(), MessageStatus::Sent)
                    .await;
                self.state
                    .storage
                    .enqueue_outbox(DeliveryOutboxRecord {
                        msg_id: msg_id.clone(),
                        target_user_id: id_to_hex(&target_uid),
                        attempts: 0,
                        next_retry_at: now_ms as i64,
                        created_at: now_ms as i64,
                    })
                    .await?;
                if let Ok(Some(peer_rec)) =
                    self.state.storage.get_peer(id_to_hex(&target_uid)).await
                    && !peer_rec.offline_notice.trim().is_empty()
                {
                    let notice = peer_rec.offline_notice;
                    self.state.emit(CoreEvent::OfflineNoticeShown {
                        user_id: target_uid,
                        notice: notice.clone(),
                    });
                    offline_notice = Some(notice);
                }
            }

            return Ok(SendMessageReport {
                msg_id,
                conv_id: cid,
                delivered_devices,
                queued_offline,
                offline_notice,
            });
        }

        if let Some(gid) = conv_id.strip_prefix("grp:") {
            let group_id = gid.to_string();
            let Some(group) = self.state.storage.get_group(group_id.clone()).await? else {
                return Err(CoreError::GroupNotFound(group_id));
            };
            let members = self
                .state
                .storage
                .list_group_members(group_id.clone())
                .await?;
            let sort_ts = self.state.next_sort_ts(&group.conv_id, now_ms as i64).await;
            let rec = MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: group.conv_id.clone(),
                sender_uid: id_to_hex(&local_uid),
                sender_did: id_to_hex(&local_did),
                msg_type: MessageType::Text,
                content: display_content,
                reply_to_id: reply_to_id.clone(),
                status: MessageStatus::Sent,
                created_at: now_ms as i64,
                sort_ts,
                extra_json: Some(extra_json),
            };
            self.state.storage.insert_message(rec, None).await?;

            let wire = ChatMessage {
                msg_id: msg_id.clone(),
                conv_id: group.conv_id.clone(),
                group_id: Some(group_id),
                sender_uid: local_uid,
                sender_did: local_did,
                msg_type: MessageKind::Text,
                content: wire_content,
                reply_to_id,
                mentions: Vec::new(),
                mention_all: false,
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
            return Ok(SendMessageReport {
                msg_id,
                conv_id: group.conv_id,
                delivered_devices,
                queued_offline: false,
                offline_notice: None,
            });
        }

        Err(CoreError::InvalidArgument(format!(
            "unknown conversation id: {conv_id}"
        )))
    }

    /// Sends a strong-ack notification card ("需要确认") into `conv_id`. Recipients click "已收到"
    /// to send back an authenticated `CardActionKind::AckConfirm` frame.
    pub async fn send_ack_notice(
        &self,
        conv_id: String,
        title: String,
        body: String,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        let clean_body = body.trim().to_string();
        if clean_body.is_empty() {
            return Err(CoreError::InvalidArgument("通知正文不能为空".to_string()));
        }
        let clean_title: String = title.trim().chars().take(80).collect();
        let extra = AckNoticeExtra {
            kind: "ack_notice".to_string(),
            title: clean_title.clone(),
            require_ack: true,
            acks: BTreeMap::new(),
        };
        let extra_json =
            serde_json::to_string(&extra).map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
        let wire_content = serde_json::to_string(&CardWireEnvelope::AckNotice {
            title: clean_title,
            body: clean_body.clone(),
            acks: BTreeMap::new(),
        })
        .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        self.send_collab_card_inner(conv_id, clean_body, extra_json, wire_content, reply_to_id)
            .await
    }

    /// Sends a lightweight Poll (`Single` / `Multi`) or Jielong (`Jielong`) card into `conv_id`.
    #[allow(clippy::too_many_arguments)]
    pub async fn send_poll_card(
        &self,
        conv_id: String,
        mode: PollMode,
        title: String,
        description: String,
        options: Vec<String>,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        let clean_title: String = title.trim().chars().take(120).collect();
        if clean_title.is_empty() {
            return Err(CoreError::InvalidArgument("标题不能为空".to_string()));
        }
        let clean_desc: String = description.trim().chars().take(300).collect();
        let option_items: Vec<PollOptionItem> = if mode == PollMode::Jielong {
            Vec::new()
        } else {
            let cleaned: Vec<PollOptionItem> = options
                .into_iter()
                .map(|s| s.trim().chars().take(80).collect::<String>())
                .filter(|s| !s.is_empty())
                .take(MAX_POLL_OPTIONS)
                .enumerate()
                .map(|(idx, label)| PollOptionItem {
                    id: format!("opt_{}", idx + 1),
                    label,
                })
                .collect();
            if cleaned.len() < 2 {
                return Err(CoreError::InvalidArgument(
                    "投票至少需要 2 个有效选项".to_string(),
                ));
            }
            cleaned
        };

        let display_content = if clean_desc.is_empty() {
            clean_title.clone()
        } else {
            format!("{clean_title}\n{clean_desc}")
        };
        let extra = PollCardExtra {
            kind: "poll".to_string(),
            mode,
            title: clean_title.clone(),
            description: clean_desc.clone(),
            options: option_items.clone(),
            closed: false,
            closed_at: 0,
            votes: BTreeMap::new(),
            entries: BTreeMap::new(),
        };
        let extra_json =
            serde_json::to_string(&extra).map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
        let wire_content = serde_json::to_string(&CardWireEnvelope::Poll {
            mode,
            title: clean_title,
            description: clean_desc,
            options: option_items,
            closed: false,
            closed_at: 0,
            votes: BTreeMap::new(),
            entries: BTreeMap::new(),
        })
        .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        self.send_collab_card_inner(
            conv_id,
            display_content,
            extra_json,
            wire_content,
            reply_to_id,
        )
        .await
    }

    /// Applies an interactive card action (`AckConfirm`, `PollVote`, `JielongSubmit`, or
    /// `PollClose`) locally with LWW semantics, emits `CoreEvent::CardUpdated`, and broadcasts
    /// `ControlFrame::CardAction` to all capable (`CAP_COLLAB_CARDS`) peers in the conversation.
    pub async fn submit_card_action(
        &self,
        msg_id: String,
        action: CardActionKind,
    ) -> Result<String, CoreError> {
        let Some(msg) = self.state.storage.get_message(msg_id.clone()).await? else {
            return Err(CoreError::InvalidArgument(format!(
                "message not found: {msg_id}"
            )));
        };
        let Some(local_extra) = msg.extra_json.as_deref() else {
            return Err(CoreError::InvalidArgument(
                "target message is not an interactive card".to_string(),
            ));
        };

        let local_uid = self.user_id();
        let local_uid_hex = id_to_hex(&local_uid);
        let now_ms = now_unix_ms();

        let wire = CardAction {
            msg_id: msg_id.clone(),
            conv_id: msg.conv_id.clone(),
            user_id: local_uid,
            action: action.clone(),
            updated_at_ms: now_ms,
        };
        wire.validate()
            .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        let updated_json = match merge_card_action_into_extra(
            local_extra,
            &msg.sender_uid,
            &local_uid_hex,
            &action,
            now_ms as i64,
        )? {
            Some(merged) => {
                self.state
                    .storage
                    .update_message_extra_json(msg_id.clone(), Some(merged.clone()))
                    .await?;
                self.state.emit(CoreEvent::CardUpdated {
                    msg_id: msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    extra_json: merged.clone(),
                });
                merged
            }
            None => local_extra.to_string(),
        };

        let mut target_users = Vec::new();
        if let Some(uid_hex) = msg.conv_id.strip_prefix("dm:") {
            if let Ok(uid) = hex_to_id(uid_hex)
                && uid != local_uid
            {
                target_users.push(uid);
            }
        } else if let Some(gid) = msg.conv_id.strip_prefix("grp:") {
            for m in self
                .state
                .storage
                .list_group_members(gid.to_string())
                .await?
            {
                if let Ok(uid) = hex_to_id(&m.user_id)
                    && uid != local_uid
                {
                    target_users.push(uid);
                }
            }
        }

        if let Ok(net) = self.state.net() {
            for uid in target_users {
                if self.state.is_user_blocked(&uid) {
                    continue;
                }
                for did in self.state.online_devices_for_user(&uid) {
                    let _ = net
                        .send_control_frame_to_peer_if_capable(
                            did,
                            CAP_COLLAB_CARDS,
                            ControlFrame::CardAction(wire.clone()),
                            false,
                        )
                        .await;
                }
            }
            for own_did in self.state.own_other_online_devices() {
                let _ = net
                    .send_control_frame_to_peer_if_capable(
                        own_did,
                        CAP_COLLAB_CARDS,
                        ControlFrame::CardAction(wire.clone()),
                        false,
                    )
                    .await;
            }
        }

        Ok(updated_json)
    }

    // -----------------------------------------------------------------------
    // 6D. Live Interactive Group Raffle / Draw Cards (Fix-5B)
    // -----------------------------------------------------------------------

    async fn broadcast_raffle_action(
        &self,
        conv_id: &str,
        wire: RaffleAction,
    ) -> Result<(), CoreError> {
        let local_uid = self.user_id();
        let mut target_users = Vec::new();
        if let Some(uid_hex) = conv_id.strip_prefix("dm:") {
            if let Ok(uid) = hex_to_id(uid_hex)
                && uid != local_uid
            {
                target_users.push(uid);
            }
        } else if let Some(gid) = conv_id.strip_prefix("grp:") {
            for m in self
                .state
                .storage
                .list_group_members(gid.to_string())
                .await?
            {
                if let Ok(uid) = hex_to_id(&m.user_id)
                    && uid != local_uid
                {
                    target_users.push(uid);
                }
            }
        }

        if let Ok(net) = self.state.net() {
            for uid in target_users {
                if self.state.is_user_blocked(&uid) {
                    continue;
                }
                for did in self.state.online_devices_for_user(&uid) {
                    let _ = net
                        .send_control_frame_to_peer_if_capable(
                            did,
                            CAP_INTERACTIVE_RAFFLE,
                            ControlFrame::RaffleAction(wire.clone()),
                            false,
                        )
                        .await;
                }
            }
            for own_did in self.state.own_other_online_devices() {
                let _ = net
                    .send_control_frame_to_peer_if_capable(
                        own_did,
                        CAP_INTERACTIVE_RAFFLE,
                        ControlFrame::RaffleAction(wire.clone()),
                        false,
                    )
                    .await;
            }
        }
        Ok(())
    }

    /// Sends a Mode-1 Live Signup Joint Draw card into `conv_id`.
    /// Members click "参与抽签" to contribute 32B random nonces; when full or triggered by the host,
    /// every node deterministically shuffles via `BLAKE3(msg_id || sorted(user_id || nonce))`.
    #[allow(clippy::too_many_arguments)]
    pub async fn send_signup_raffle_card(
        &self,
        conv_id: String,
        title: String,
        description: String,
        sub_mode: RaffleSubMode,
        draw_count: u16,
        group_count: u16,
        max_participants: Option<u16>,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        let clean_title: String = title.trim().chars().take(120).collect();
        if clean_title.is_empty() {
            return Err(CoreError::InvalidArgument("抓阄主题不能为空".to_string()));
        }
        let clean_desc: String = description.trim().chars().take(300).collect();

        let safe_draw = draw_count.clamp(1, 64);
        let safe_group = group_count.clamp(2, 32);
        let safe_max = match max_participants {
            Some(m) => {
                if m < 2 || usize::from(m) > MAX_RAFFLE_PARTICIPANTS {
                    return Err(CoreError::InvalidArgument(format!(
                        "人数上限需在 2 到 {MAX_RAFFLE_PARTICIPANTS} 之间"
                    )));
                }
                if sub_mode == RaffleSubMode::Draw && safe_draw > m {
                    return Err(CoreError::InvalidArgument(
                        "抽取人数不能超过报名人数上限".to_string(),
                    ));
                }
                if sub_mode == RaffleSubMode::Group && safe_group > m {
                    return Err(CoreError::InvalidArgument(
                        "分组数量不能超过报名人数上限".to_string(),
                    ));
                }
                Some(m)
            }
            None => None,
        };

        let display_content = if clean_desc.is_empty() {
            clean_title.clone()
        } else {
            format!("{clean_title}\n{clean_desc}")
        };
        let extra = RaffleCardExtra {
            kind: "raffle".to_string(),
            mode: RaffleCardMode::Signup,
            title: clean_title,
            description: clean_desc,
            sub_mode: Some(sub_mode),
            draw_count: if sub_mode == RaffleSubMode::Draw {
                safe_draw
            } else {
                0
            },
            group_count: if sub_mode == RaffleSubMode::Group {
                safe_group
            } else {
                0
            },
            max_participants: safe_max,
            participants: BTreeMap::new(),
            finalized_participants: Vec::new(),
            reveal_mode: None,
            pool: Vec::new(),
            seed_commit: String::new(),
            host_seed_local: None,
            revealed_seed: None,
            draws: BTreeMap::new(),
            finalized: false,
            finalized_at: 0,
        };
        let extra_json =
            serde_json::to_string(&extra).map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
        let wire_content = serde_json::to_string(&CardWireEnvelope::Raffle(Box::new(
            extra.sanitized_for_wire(),
        )))
        .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        self.send_collab_card_inner(
            conv_id,
            display_content,
            extra_json,
            wire_content,
            reply_to_id,
        )
        .await
    }

    /// Sends a Mode-2 Blind Box Lot Cylinder card into `conv_id`.
    /// Publishes `seed_commit = BLAKE3(host_seed)` while keeping `host_seed` strictly local until reveal.
    #[allow(clippy::too_many_arguments)]
    pub async fn send_blind_box_raffle_card(
        &self,
        conv_id: String,
        title: String,
        description: String,
        pool: Vec<String>,
        reveal_mode: BlindBoxRevealMode,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        let clean_title: String = title.trim().chars().take(120).collect();
        if clean_title.is_empty() {
            return Err(CoreError::InvalidArgument("盲盒主题不能为空".to_string()));
        }
        let clean_desc: String = description.trim().chars().take(300).collect();
        let clean_pool = sanitize_blind_box_pool(pool)?;

        let host_seed = *generate_pairing_secret();
        let seed_commit = compute_blind_box_commit(&host_seed);
        let host_seed_hex = id_to_hex(&host_seed);

        let display_content = if clean_desc.is_empty() {
            clean_title.clone()
        } else {
            format!("{clean_title}\n{clean_desc}")
        };
        let extra = RaffleCardExtra {
            kind: "raffle".to_string(),
            mode: RaffleCardMode::BlindBox,
            title: clean_title,
            description: clean_desc,
            sub_mode: None,
            draw_count: 0,
            group_count: 0,
            max_participants: None,
            participants: BTreeMap::new(),
            finalized_participants: Vec::new(),
            reveal_mode: Some(reveal_mode),
            pool: clean_pool,
            seed_commit,
            host_seed_local: Some(host_seed_hex),
            revealed_seed: None,
            draws: BTreeMap::new(),
            finalized: false,
            finalized_at: 0,
        };
        let extra_json =
            serde_json::to_string(&extra).map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
        let wire_content = serde_json::to_string(&CardWireEnvelope::Raffle(Box::new(
            extra.sanitized_for_wire(),
        )))
        .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        self.send_collab_card_inner(
            conv_id,
            display_content,
            extra_json,
            wire_content,
            reply_to_id,
        )
        .await
    }

    /// Joins a Mode-1 Signup Joint Draw card, contributing a fresh 32-byte random nonce.
    pub async fn join_signup_raffle(&self, msg_id: String) -> Result<String, CoreError> {
        let _guard = self.state.raffle_lock.lock().await;
        let Some(msg) = self.state.storage.get_message(msg_id.clone()).await? else {
            return Err(CoreError::InvalidArgument(format!(
                "message not found: {msg_id}"
            )));
        };
        let Some(local_extra) = msg.extra_json.as_deref() else {
            return Err(CoreError::InvalidArgument(
                "目标消息不是互动抓阄卡片".to_string(),
            ));
        };
        let Some(before) = RaffleCardExtra::parse(local_extra) else {
            return Err(CoreError::InvalidArgument(
                "目标消息不是互动抓阄卡片".to_string(),
            ));
        };
        if before.mode != RaffleCardMode::Signup {
            return Err(CoreError::InvalidArgument(
                "当前卡片不是报名联合开奖模式".to_string(),
            ));
        }

        let local_uid = self.user_id();
        let local_uid_hex = id_to_hex(&local_uid);
        if before.participants.contains_key(&local_uid_hex) {
            return Ok(local_extra.to_string());
        }

        let nonce = *generate_pairing_secret();
        let now_ms = now_unix_ms();
        let join_action = RaffleActionKind::SignupJoin { nonce };
        let wire = RaffleAction {
            msg_id: msg_id.clone(),
            conv_id: msg.conv_id.clone(),
            user_id: local_uid,
            action: join_action.clone(),
            updated_at_ms: now_ms,
        };
        wire.validate()
            .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        let updated_json = match merge_raffle_action_into_extra(
            &msg_id,
            local_extra,
            &msg.sender_uid,
            &local_uid_hex,
            &join_action,
            now_ms as i64,
        )? {
            Some(merged) => {
                self.state
                    .storage
                    .update_message_extra_json(msg_id.clone(), Some(merged.clone()))
                    .await?;
                self.state.emit(CoreEvent::CardUpdated {
                    msg_id: msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    extra_json: merged.clone(),
                });
                merged
            }
            None => local_extra.to_string(),
        };

        let mut extra_finalize_wire: Option<RaffleAction> = None;
        if !before.finalized
            && msg.sender_uid == local_uid_hex
            && let Some(after) = RaffleCardExtra::parse(&updated_json)
            && after.finalized
        {
            let mut pairs = Vec::new();
            for uid_hex in &after.finalized_participants {
                if let Some(p) = after.participants.get(uid_hex)
                    && let (Ok(uid), Ok(n)) = (hex_to_id(uid_hex), hex_to_id(&p.nonce_hex))
                {
                    pairs.push((uid, n));
                }
            }
            if !pairs.is_empty() {
                extra_finalize_wire = Some(RaffleAction {
                    msg_id: msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    user_id: local_uid,
                    action: RaffleActionKind::SignupFinalize {
                        participants: pairs,
                    },
                    updated_at_ms: now_unix_ms(),
                });
            }
        }
        drop(_guard);

        self.broadcast_raffle_action(&msg.conv_id, wire).await?;
        if let Some(fin) = extra_finalize_wire {
            self.broadcast_raffle_action(&msg.conv_id, fin).await?;
        }
        Ok(updated_json)
    }

    /// Manually finalizes a Mode-1 Signup Joint Draw card (host only).
    pub async fn finalize_signup_raffle(&self, msg_id: String) -> Result<String, CoreError> {
        let _guard = self.state.raffle_lock.lock().await;
        let Some(msg) = self.state.storage.get_message(msg_id.clone()).await? else {
            return Err(CoreError::InvalidArgument(format!(
                "message not found: {msg_id}"
            )));
        };
        let Some(local_extra) = msg.extra_json.as_deref() else {
            return Err(CoreError::InvalidArgument(
                "目标消息不是互动抓阄卡片".to_string(),
            ));
        };
        let Some(raffle) = RaffleCardExtra::parse(local_extra) else {
            return Err(CoreError::InvalidArgument(
                "目标消息不是互动抓阄卡片".to_string(),
            ));
        };
        if raffle.mode != RaffleCardMode::Signup {
            return Err(CoreError::InvalidArgument(
                "当前卡片不是报名联合开奖模式".to_string(),
            ));
        }
        let local_uid = self.user_id();
        let local_uid_hex = id_to_hex(&local_uid);
        if msg.sender_uid != local_uid_hex {
            return Err(CoreError::InvalidArgument(
                "仅发起人可点击立即开奖".to_string(),
            ));
        }
        if raffle.participants.is_empty() {
            return Err(CoreError::InvalidArgument(
                "尚无成员参与抽签，无法开奖".to_string(),
            ));
        }
        if raffle.sub_mode == Some(RaffleSubMode::Group) && raffle.participants.len() < 2 {
            return Err(CoreError::InvalidArgument(
                "平均分组至少需要 2 人参与".to_string(),
            ));
        }

        let selected =
            select_canonical_signup_participants(&raffle, raffle.max_participants.map(usize::from));
        let mut pairs = Vec::with_capacity(selected.len());
        for (uid_hex, nonce_hex) in selected {
            let uid = hex_to_id(&uid_hex)?;
            let nonce = hex_to_id(&nonce_hex)?;
            pairs.push((uid, nonce));
        }

        let now_ms = now_unix_ms();
        let fin_kind = RaffleActionKind::SignupFinalize {
            participants: pairs,
        };
        let wire = RaffleAction {
            msg_id: msg_id.clone(),
            conv_id: msg.conv_id.clone(),
            user_id: local_uid,
            action: fin_kind.clone(),
            updated_at_ms: now_ms,
        };
        wire.validate()
            .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        let updated_json = match merge_raffle_action_into_extra(
            &msg_id,
            local_extra,
            &msg.sender_uid,
            &local_uid_hex,
            &fin_kind,
            now_ms as i64,
        )? {
            Some(merged) => {
                self.state
                    .storage
                    .update_message_extra_json(msg_id.clone(), Some(merged.clone()))
                    .await?;
                self.state.emit(CoreEvent::CardUpdated {
                    msg_id: msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    extra_json: merged.clone(),
                });
                merged
            }
            None => local_extra.to_string(),
        };
        drop(_guard);

        self.broadcast_raffle_action(&msg.conv_id, wire).await?;
        Ok(updated_json)
    }

    /// Draws one unique lot (without replacement) from a Mode-2 Blind Box card.
    /// When called on the host, assigns locally and broadcasts; when called on a member,
    /// requests assignment from the host over Stream `0x01` in 1 RTT.
    pub async fn draw_blind_box_lot(&self, msg_id: String) -> Result<String, CoreError> {
        let local_uid = self.user_id();
        let local_uid_hex = id_to_hex(&local_uid);

        // First inspect state under lock; if host, assign directly.
        let (conv_id, host_uid_hex, is_host) = {
            let _guard = self.state.raffle_lock.lock().await;
            let Some(msg) = self.state.storage.get_message(msg_id.clone()).await? else {
                return Err(CoreError::InvalidArgument(format!(
                    "message not found: {msg_id}"
                )));
            };
            let Some(local_extra) = msg.extra_json.as_deref() else {
                return Err(CoreError::InvalidArgument(
                    "目标消息不是互动抓阄卡片".to_string(),
                ));
            };
            let Some(raffle) = RaffleCardExtra::parse(local_extra) else {
                return Err(CoreError::InvalidArgument(
                    "目标消息不是互动抓阄卡片".to_string(),
                ));
            };
            if raffle.mode != RaffleCardMode::BlindBox {
                return Err(CoreError::InvalidArgument(
                    "当前卡片不是盲盒签筒模式".to_string(),
                ));
            }
            if raffle.draws.contains_key(&local_uid_hex) {
                return Ok(local_extra.to_string());
            }
            if raffle.finalized || next_unclaimed_blind_box_slot(&raffle).is_none() {
                return Err(CoreError::InvalidArgument("盲盒签位已全部抽完".to_string()));
            }

            if msg.sender_uid == local_uid_hex {
                let Some(seed_hex) = raffle.host_seed_local.as_deref() else {
                    return Err(CoreError::InvalidArgument(
                        "当前设备未持有发起人原始种子，无法在本地派签".to_string(),
                    ));
                };
                let host_seed = hex_to_id(seed_hex)?;
                let Some(slot_index) = next_unclaimed_blind_box_slot(&raffle) else {
                    return Err(CoreError::InvalidArgument("盲盒签位已全部抽完".to_string()));
                };
                let deck = compute_blind_box_deck(&msg_id, &host_seed, &raffle.pool);
                let lot_text = if raffle.reveal_mode == Some(BlindBoxRevealMode::Immediate) {
                    deck.get(slot_index as usize).cloned()
                } else {
                    None
                };
                let now_ms = now_unix_ms();
                let assign_kind = RaffleActionKind::BlindBoxDrawAssign {
                    drawer_uid: local_uid,
                    slot_index,
                    lot_text,
                    drawn_at_ms: now_ms,
                };
                let mut latest_json = merge_raffle_action_into_extra(
                    &msg_id,
                    local_extra,
                    &msg.sender_uid,
                    &local_uid_hex,
                    &assign_kind,
                    now_ms as i64,
                )?
                .unwrap_or_else(|| local_extra.to_string());

                let assign_wire = RaffleAction {
                    msg_id: msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    user_id: local_uid,
                    action: assign_kind,
                    updated_at_ms: now_ms,
                };
                let mut reveal_wire: Option<RaffleAction> = None;

                if let Some(after) = RaffleCardExtra::parse(&latest_json)
                    && after.draws.len() >= after.pool.len()
                    && after.revealed_seed.is_none()
                {
                    let reveal_ms = now_unix_ms().max(now_ms + 1);
                    let reveal_kind = RaffleActionKind::BlindBoxReveal { host_seed };
                    if let Some(rev_json) = merge_raffle_action_into_extra(
                        &msg_id,
                        &latest_json,
                        &msg.sender_uid,
                        &local_uid_hex,
                        &reveal_kind,
                        reveal_ms as i64,
                    )? {
                        latest_json = rev_json;
                        reveal_wire = Some(RaffleAction {
                            msg_id: msg_id.clone(),
                            conv_id: msg.conv_id.clone(),
                            user_id: local_uid,
                            action: reveal_kind,
                            updated_at_ms: reveal_ms,
                        });
                    }
                }

                self.state
                    .storage
                    .update_message_extra_json(msg_id.clone(), Some(latest_json.clone()))
                    .await?;
                self.state.emit(CoreEvent::CardUpdated {
                    msg_id: msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    extra_json: latest_json.clone(),
                });
                drop(_guard);

                self.broadcast_raffle_action(&msg.conv_id, assign_wire)
                    .await?;
                if let Some(rev) = reveal_wire {
                    self.broadcast_raffle_action(&msg.conv_id, rev).await?;
                }
                return Ok(latest_json);
            }

            (msg.conv_id, msg.sender_uid, false)
        };

        let _ = is_host;
        let host_uid = hex_to_id(&host_uid_hex)?;
        let host_devices = self.state.online_devices_for_user(&host_uid);
        if host_devices.is_empty() {
            return Err(CoreError::InvalidArgument(
                "发起人当前离线，待对方上线后再抽签".to_string(),
            ));
        }

        let draw_nonce = *generate_pairing_secret();
        let req_frame = RaffleAction {
            msg_id: msg_id.clone(),
            conv_id: conv_id.clone(),
            user_id: local_uid,
            action: RaffleActionKind::BlindBoxDrawRequest { draw_nonce },
            updated_at_ms: now_unix_ms(),
        };

        let net = self.state.net()?;
        let mut reply_action: Option<RaffleAction> = None;
        for did in host_devices {
            match net
                .send_control_frame_to_peer_if_capable(
                    did,
                    CAP_INTERACTIVE_RAFFLE,
                    ControlFrame::RaffleAction(req_frame.clone()),
                    true,
                )
                .await
            {
                Ok(Some(ControlFrame::RaffleAction(act))) => {
                    reply_action = Some(act);
                    break;
                }
                _ => continue,
            }
        }

        let Some(reply) = reply_action else {
            return Err(CoreError::InvalidArgument(
                "未收到发起人签位响应（可能签已抽完或发起人刚离线）".to_string(),
            ));
        };
        reply
            .validate()
            .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
        if id_to_hex(&reply.user_id) != host_uid_hex {
            return Err(CoreError::InvalidArgument(
                "签位响应来源校验失败".to_string(),
            ));
        }

        let _guard = self.state.raffle_lock.lock().await;
        let Some(msg) = self.state.storage.get_message(msg_id.clone()).await? else {
            return Err(CoreError::InvalidArgument(format!(
                "message not found: {msg_id}"
            )));
        };
        let Some(local_extra) = msg.extra_json.as_deref() else {
            return Err(CoreError::InvalidArgument(
                "目标消息不是互动抓阄卡片".to_string(),
            ));
        };
        let updated_json = match merge_raffle_action_into_extra(
            &msg_id,
            local_extra,
            &msg.sender_uid,
            &host_uid_hex,
            &reply.action,
            reply.updated_at_ms as i64,
        )? {
            Some(merged) => {
                self.state
                    .storage
                    .update_message_extra_json(msg_id.clone(), Some(merged.clone()))
                    .await?;
                self.state.emit(CoreEvent::CardUpdated {
                    msg_id: msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    extra_json: merged.clone(),
                });
                merged
            }
            None => local_extra.to_string(),
        };

        Ok(updated_json)
    }

    /// Publishes `host_seed` for a Mode-2 Blind Box card (host only), revealing all lots and enabling
    /// independent commitment verification across the group.
    pub async fn reveal_blind_box_raffle(&self, msg_id: String) -> Result<String, CoreError> {
        let _guard = self.state.raffle_lock.lock().await;
        let Some(msg) = self.state.storage.get_message(msg_id.clone()).await? else {
            return Err(CoreError::InvalidArgument(format!(
                "message not found: {msg_id}"
            )));
        };
        let Some(local_extra) = msg.extra_json.as_deref() else {
            return Err(CoreError::InvalidArgument(
                "目标消息不是互动抓阄卡片".to_string(),
            ));
        };
        let Some(raffle) = RaffleCardExtra::parse(local_extra) else {
            return Err(CoreError::InvalidArgument(
                "目标消息不是互动抓阄卡片".to_string(),
            ));
        };
        if raffle.mode != RaffleCardMode::BlindBox {
            return Err(CoreError::InvalidArgument(
                "当前卡片不是盲盒签筒模式".to_string(),
            ));
        }
        let local_uid = self.user_id();
        let local_uid_hex = id_to_hex(&local_uid);
        if msg.sender_uid != local_uid_hex {
            return Err(CoreError::InvalidArgument(
                "仅盲盒发起人可公布种子揭晓".to_string(),
            ));
        }
        let seed_hex = raffle
            .host_seed_local
            .as_deref()
            .or(raffle.revealed_seed.as_deref())
            .ok_or_else(|| {
                CoreError::InvalidArgument("当前设备未持有发起人原始种子".to_string())
            })?;
        let host_seed = hex_to_id(seed_hex)?;
        let now_ms = now_unix_ms();
        let reveal_kind = RaffleActionKind::BlindBoxReveal { host_seed };
        let wire = RaffleAction {
            msg_id: msg_id.clone(),
            conv_id: msg.conv_id.clone(),
            user_id: local_uid,
            action: reveal_kind.clone(),
            updated_at_ms: now_ms,
        };

        let updated_json = match merge_raffle_action_into_extra(
            &msg_id,
            local_extra,
            &msg.sender_uid,
            &local_uid_hex,
            &reveal_kind,
            now_ms as i64,
        )? {
            Some(merged) => {
                self.state
                    .storage
                    .update_message_extra_json(msg_id.clone(), Some(merged.clone()))
                    .await?;
                self.state.emit(CoreEvent::CardUpdated {
                    msg_id: msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    extra_json: merged.clone(),
                });
                merged
            }
            None => local_extra.to_string(),
        };
        drop(_guard);

        self.broadcast_raffle_action(&msg.conv_id, wire).await?;
        Ok(updated_json)
    }

    // -----------------------------------------------------------------------
    // 7. Office Nudge (15s Sender & Receiver Cooldown + Presence Downgrade)
    // -----------------------------------------------------------------------

    /// Sends a high-priority `NudgeFrame` (with optional custom message `<= 200` chars) to
    /// `target_user_id`, enforcing the 15-second sender cooldown and returning the peer's `NudgeAck`.
    pub async fn send_nudge(
        &self,
        target_user_id: UserId,
        conv_id: Option<String>,
        message: String,
    ) -> Result<NudgeAck, CoreError> {
        if self.state.is_user_blocked(&target_user_id) {
            return Err(CoreError::PeerBlocked);
        }
        if message.chars().count() > MAX_NUDGE_MESSAGE_CHARS {
            return Err(CoreError::InvalidArgument(format!(
                "nudge message exceeds {MAX_NUDGE_MESSAGE_CHARS} characters"
            )));
        }
        if let Err(retry_after_secs) = self.state.nudge_check_send_cooldown(&target_user_id) {
            return Err(CoreError::NudgeRateLimited { retry_after_secs });
        }

        let devices = self.state.online_devices_for_user(&target_user_id);
        let target_did = devices.first().copied().ok_or(CoreError::PeerOffline)?;

        let nudge_id = ulid::Ulid::new().to_string();
        let frame = NudgeFrame {
            nudge_id: nudge_id.clone(),
            conv_id: conv_id.unwrap_or_else(|| dm_conv_id(&target_user_id)),
            sender_uid: self.user_id(),
            sender_did: self.device_id(),
            message,
            sent_at_ms: now_unix_ms(),
        };
        frame.validate()?;

        let net = self.state.net()?;
        let reply = net
            .send_control_frame_to_peer(target_did, ControlFrame::Nudge(frame), true)
            .await?;

        match reply {
            Some(ControlFrame::NudgeAck(ack)) => {
                if matches!(
                    ack.status,
                    lm_proto::NudgeAckStatus::Delivered
                        | lm_proto::NudgeAckStatus::SilencedByPresence
                ) {
                    self.state.nudge_record_sent(target_user_id);
                }
                self.state.emit(CoreEvent::NudgeAcked {
                    nudge_id,
                    target_uid: target_user_id,
                    status: ack.status,
                    retry_after_secs: ack.retry_after_secs,
                });
                Ok(ack)
            }
            other => Err(CoreError::UnexpectedReply {
                expected: "NudgeAck",
                actual: format!("{other:?}"),
            }),
        }
    }

    // -----------------------------------------------------------------------
    // 7B. Single-Chat Burn-After-Reading (Text + Image)
    // -----------------------------------------------------------------------

    /// Sends a burn-after-reading text message strictly to a non-self DM peer (`dm:<uid>`).
    /// Plaintext is excluded from `messages_fts` and masked in previews/notifications.
    pub async fn send_burn_text_to_user(
        &self,
        target_user_id: UserId,
        text: String,
        ttl_secs: u32,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        let local_uid = self.user_id();
        if target_user_id == local_uid {
            return Err(CoreError::InvalidArgument(
                "文件传输助手不支持阅后即焚，请在同事单聊中使用".to_string(),
            ));
        }
        if self.state.is_user_blocked(&target_user_id) {
            return Err(CoreError::PeerBlocked);
        }
        let ttl_secs = validate_burn_ttl(ttl_secs)?;
        let clean_text = text.trim().to_string();
        if clean_text.is_empty() {
            return Err(CoreError::InvalidArgument("消息内容不能为空".to_string()));
        }
        check_burn_target_capability(&self.state, &target_user_id, ttl_secs)?;

        let now_ms = now_unix_ms();
        let local_did = self.device_id();
        let conv_id = self
            .state
            .ensure_dm_conversation(&target_user_id, None, now_ms as i64)
            .await?;
        let sort_ts = self.state.next_sort_ts(&conv_id, now_ms as i64).await;
        let msg_id = ulid::Ulid::new().to_string();
        let extra_json = BurnExtra::new_unrevealed(ttl_secs).to_extra_json()?;

        let rec = MessageRecord {
            msg_id: msg_id.clone(),
            conv_id: conv_id.clone(),
            sender_uid: id_to_hex(&local_uid),
            sender_did: id_to_hex(&local_did),
            msg_type: MessageType::Text,
            content: clean_text.clone(),
            reply_to_id: reply_to_id.clone(),
            status: MessageStatus::Sending,
            created_at: now_ms as i64,
            sort_ts,
            extra_json: Some(extra_json),
        };
        self.state.storage.insert_message(rec, None).await?;

        let wire_content = serde_json::to_string(&BurnTextWireEnvelope {
            limes_kind: "burn_text".to_string(),
            ttl_secs,
            text: clean_text,
            revealed_at_ms: None,
            expires_at_ms: None,
            burned: false,
        })
        .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        let wire = ChatMessage {
            msg_id: msg_id.clone(),
            conv_id: conv_id.clone(),
            group_id: None,
            sender_uid: local_uid,
            sender_did: local_did,
            msg_type: MessageKind::Text,
            content: wire_content,
            reply_to_id,
            mentions: Vec::new(),
            mention_all: false,
            is_auto_reply: false,
            created_at_ms: now_ms,
        };

        self.deliver_dm_wire_with_outbox(target_user_id, conv_id, msg_id, wire, now_ms)
            .await
    }

    /// Sends a burn-after-reading image strictly to a non-self DM peer (`dm:<uid>`).
    /// Stores the image solely in `<DataDir>/burn_media/` (never CAS, never modifying the source file)
    /// and physically deletes it on expiration.
    pub async fn send_burn_image_to_user(
        &self,
        target_user_id: UserId,
        file_path: PathBuf,
        ttl_secs: u32,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        let local_uid = self.user_id();
        if target_user_id == local_uid {
            return Err(CoreError::InvalidArgument(
                "文件传输助手不支持阅后即焚，请在同事单聊中使用".to_string(),
            ));
        }
        if self.state.is_user_blocked(&target_user_id) {
            return Err(CoreError::PeerBlocked);
        }
        let ttl_secs = validate_burn_ttl(ttl_secs)?;

        let meta = tokio::fs::metadata(&file_path)
            .await
            .map_err(|_| CoreError::InvalidArgument("未找到指定的图片文件".to_string()))?;
        if !meta.is_file() {
            return Err(CoreError::InvalidArgument(
                "阅后即焚仅支持发送单张图片文件".to_string(),
            ));
        }
        if meta.len() == 0 {
            return Err(CoreError::InvalidArgument("图片文件内容为空".to_string()));
        }
        if meta.len() as usize > MAX_BURN_IMAGE_INPUT_BYTES {
            return Err(CoreError::InvalidArgument(
                "阅后即焚图片不能超过 8 MB".to_string(),
            ));
        }
        let bytes = tokio::fs::read(&file_path).await?;
        let Some((mime, ext)) = detect_burn_image_mime(&bytes) else {
            return Err(CoreError::InvalidArgument(
                "仅支持发送 PNG、JPG、WebP、GIF 或 BMP 格式图片".to_string(),
            ));
        };
        if bytes.len() > MAX_BURN_IMAGE_WIRE_BYTES {
            return Err(CoreError::InvalidArgument(
                "阅后即焚图片压缩后仍超过传输上限（2.5 MB），请选择更小的图片".to_string(),
            ));
        }
        check_burn_target_capability(&self.state, &target_user_id, ttl_secs)?;

        let now_ms = now_unix_ms();
        let local_did = self.device_id();
        let conv_id = self
            .state
            .ensure_dm_conversation(&target_user_id, None, now_ms as i64)
            .await?;
        let sort_ts = self.state.next_sort_ts(&conv_id, now_ms as i64).await;
        let msg_id = ulid::Ulid::new().to_string();

        let media_file = write_burn_media_atomic(
            &self.state.storage.layout().burn_media_dir(),
            &msg_id,
            ext,
            &bytes,
        )?;
        let extra_json = BurnExtra::new_unrevealed_image(
            ttl_secs,
            media_file.clone(),
            mime.to_string(),
            bytes.len() as u64,
        )
        .to_extra_json()?;

        let rec = MessageRecord {
            msg_id: msg_id.clone(),
            conv_id: conv_id.clone(),
            sender_uid: id_to_hex(&local_uid),
            sender_did: id_to_hex(&local_did),
            msg_type: MessageType::Image,
            content: BURN_IMAGE_PLACEHOLDER.to_string(),
            reply_to_id: reply_to_id.clone(),
            status: MessageStatus::Sending,
            created_at: now_ms as i64,
            sort_ts,
            extra_json: Some(extra_json),
        };
        if let Err(err) = self.state.storage.insert_message(rec, None).await {
            remove_burn_media_if_safe(&self.state.storage.layout().burn_media_dir(), &media_file);
            return Err(err.into());
        }

        let wire_content = serde_json::to_string(&BurnImageWireEnvelope {
            limes_kind: "burn_image".to_string(),
            ttl_secs,
            mime_type: mime.to_string(),
            size_bytes: bytes.len() as u64,
            data_b64: encode_base64(&bytes),
            revealed_at_ms: None,
            expires_at_ms: None,
            burned: false,
        })
        .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        let wire = ChatMessage {
            msg_id: msg_id.clone(),
            conv_id: conv_id.clone(),
            group_id: None,
            sender_uid: local_uid,
            sender_did: local_did,
            msg_type: MessageKind::Image,
            content: wire_content,
            reply_to_id,
            mentions: Vec::new(),
            mention_all: false,
            is_auto_reply: false,
            created_at_ms: now_ms,
        };

        self.deliver_dm_wire_with_outbox(target_user_id, conv_id, msg_id, wire, now_ms)
            .await
    }

    async fn deliver_dm_wire_with_outbox(
        &self,
        target_user_id: UserId,
        conv_id: String,
        msg_id: String,
        wire: ChatMessage,
        now_ms: u64,
    ) -> Result<SendMessageReport, CoreError> {
        let net = self.state.net()?;
        let target_devices = self.state.online_devices_for_user(&target_user_id);
        let mut delivered_devices = 0usize;
        let mut skipped_incapable = 0usize;
        for did in &target_devices {
            match net
                .send_control_frame_to_peer_if_capable(
                    *did,
                    CAP_BURN_MESSAGE,
                    ControlFrame::ChatMessage(wire.clone()),
                    true,
                )
                .await
            {
                Ok(Some(ControlFrame::DeliveryAck(_))) => {
                    delivered_devices += 1;
                }
                Ok(None) => {
                    skipped_incapable += 1;
                }
                Ok(Some(_)) | Err(_) => {}
            }
        }
        // If peer had online devices and every single one lacked CAP_BURN_MESSAGE on handshake
        // (e.g. manual/relayed peer not yet cached in discovery.peers()), abort cleanly without
        // leaving persisted message, burn_media file, or outbox entry behind.
        if delivered_devices == 0
            && !target_devices.is_empty()
            && skipped_incapable == target_devices.len()
        {
            cleanup_burn_media_for_message(&self.state, &msg_id).await;
            let _ = self.state.storage.delete_message(msg_id).await;
            return Err(CoreError::InvalidArgument(
                BURN_PEER_UNSUPPORTED_ERR.to_string(),
            ));
        }
        for own_did in self.state.own_other_online_devices() {
            let _ = net
                .send_control_frame_to_peer_if_capable(
                    own_did,
                    CAP_BURN_MESSAGE,
                    ControlFrame::ChatMessage(wire.clone()),
                    true,
                )
                .await;
        }

        let mut queued_offline = false;
        let mut offline_notice = None;
        if delivered_devices > 0 {
            let _ = self
                .state
                .storage
                .update_message_status(msg_id.clone(), MessageStatus::Delivered)
                .await;
            self.state.emit(CoreEvent::MessageStatusUpdated {
                msg_id: msg_id.clone(),
                conv_id: conv_id.clone(),
                status: MessageStatus::Delivered,
            });
        } else {
            queued_offline = true;
            let _ = self
                .state
                .storage
                .update_message_status(msg_id.clone(), MessageStatus::Sent)
                .await;
            self.state
                .storage
                .enqueue_outbox(DeliveryOutboxRecord {
                    msg_id: msg_id.clone(),
                    target_user_id: id_to_hex(&target_user_id),
                    attempts: 0,
                    next_retry_at: now_ms as i64,
                    created_at: now_ms as i64,
                })
                .await?;
            if let Ok(Some(peer_rec)) = self
                .state
                .storage
                .get_peer(id_to_hex(&target_user_id))
                .await
                && !peer_rec.offline_notice.trim().is_empty()
            {
                let notice = peer_rec.offline_notice;
                self.state.emit(CoreEvent::OfflineNoticeShown {
                    user_id: target_user_id,
                    notice: notice.clone(),
                });
                offline_notice = Some(notice);
            }
        }

        Ok(SendMessageReport {
            msg_id,
            conv_id,
            delivered_devices,
            queued_offline,
            offline_notice,
        })
    }

    /// Unlocks a received burn-after-reading DM message, starts the synchronized countdown on
    /// both sender and receiver (plus all own online devices), and schedules permanent destruction.
    pub async fn reveal_burn_message(&self, msg_id: String) -> Result<String, CoreError> {
        let Some(msg) = self.state.storage.get_message(msg_id.clone()).await? else {
            return Err(CoreError::InvalidArgument(
                "未找到该阅后即焚消息".to_string(),
            ));
        };
        if !is_burn_eligible_conv_id(&msg.conv_id) {
            return Err(CoreError::InvalidArgument(
                "仅单聊消息支持阅后即焚".to_string(),
            ));
        }
        let Some(raw_extra) = msg.extra_json.as_deref() else {
            return Err(CoreError::InvalidArgument(
                "目标消息不是阅后即焚消息".to_string(),
            ));
        };
        let Some(mut burn) = BurnExtra::parse(raw_extra) else {
            return Err(CoreError::InvalidArgument(
                "目标消息不是阅后即焚消息".to_string(),
            ));
        };
        if burn.burned {
            return Ok(raw_extra.to_string());
        }

        let local_uid = self.user_id();
        let local_uid_hex = id_to_hex(&local_uid);
        if msg.sender_uid.eq_ignore_ascii_case(&local_uid_hex) {
            return Err(CoreError::InvalidArgument(
                "需由接收方点击查看后开始销毁倒计时".to_string(),
            ));
        }

        let now_ms = now_unix_ms() as i64;
        let (revealed_at_ms, expires_at_ms, updated_json, newly_revealed) =
            match (burn.revealed_at_ms, burn.expires_at_ms) {
                (Some(rev), Some(exp)) => (rev, exp, raw_extra.to_string(), false),
                _ => {
                    let rev = now_ms;
                    let exp = now_ms.saturating_add(i64::from(burn.ttl_secs).saturating_mul(1000));
                    burn.revealed_at_ms = Some(rev);
                    burn.expires_at_ms = Some(exp);
                    let json = burn.to_extra_json()?;
                    (rev, exp, json, true)
                }
            };

        if now_ms >= expires_at_ms {
            let burned_json = burn_message_now(&self.state, &msg.msg_id)
                .await?
                .unwrap_or(updated_json);
            if let Err(err) = self
                .mark_messages_read(msg.conv_id.clone(), vec![msg.msg_id.clone()])
                .await
            {
                warn!(%err, msg_id = %msg.msg_id, "failed marking expired burn message as read");
            }
            let sync = BurnRevealSync {
                msg_id: msg.msg_id,
                conv_id: msg.conv_id,
                reader_uid: local_uid,
                revealed_at_ms,
                expires_at_ms,
            };
            broadcast_burn_reveal_sync(&self.state, sync).await;
            return Ok(burned_json);
        }

        if newly_revealed {
            self.state
                .storage
                .update_message_extra_json(msg.msg_id.clone(), Some(updated_json.clone()))
                .await?;
            schedule_burn_deadline(&self.state, msg.msg_id.clone(), expires_at_ms);
            self.state.emit(CoreEvent::BurnStateUpdated {
                conv_id: msg.conv_id.clone(),
                msg_id: msg.msg_id.clone(),
                extra_json: updated_json.clone(),
            });
        }

        let should_mark_read = newly_revealed
            || self
                .state
                .storage
                .get_conversation(msg.conv_id.clone())
                .await
                .ok()
                .flatten()
                .is_some_and(|c| c.unread_count > 0);
        if should_mark_read
            && let Err(err) = self
                .mark_messages_read(msg.conv_id.clone(), vec![msg.msg_id.clone()])
                .await
        {
            warn!(%err, msg_id = %msg.msg_id, "failed marking revealed burn message as read");
        }

        let sync = BurnRevealSync {
            msg_id: msg.msg_id,
            conv_id: msg.conv_id,
            reader_uid: local_uid,
            revealed_at_ms,
            expires_at_ms,
        };
        broadcast_burn_reveal_sync(&self.state, sync).await;
        Ok(updated_json)
    }

    /// Immediately destroys a burn-after-reading message (used by expiry guards / tests).
    pub async fn burn_message_now(&self, msg_id: String) -> Result<bool, CoreError> {
        Ok(burn_message_now(&self.state, &msg_id).await?.is_some())
    }

    /// Re-scans SQLite pending burn messages, destroys expired entries, schedules active
    /// countdowns, and sweeps temp/orphan regular files from `<DataDir>/burn_media/`.
    pub async fn rescan_pending_burns(&self) {
        scan_and_schedule_pending_burns(&self.state).await;
    }

    /// Deletes a single message after canceling active transfers (cleaning `.part`) and erasing
    /// any associated `burn_media/` file and deadline.
    pub async fn delete_message(&self, msg_id: String) -> Result<bool, CoreError> {
        cancel_and_cleanup_transfers_for_message(&self.state, &msg_id).await;
        cleanup_burn_media_for_message(&self.state, &msg_id).await;
        Ok(self.state.storage.delete_message(msg_id).await?)
    }

    /// Clears all messages in a conversation after canceling active transfers (cleaning `.part`)
    /// and erasing any `burn_media/` files and deadlines.
    pub async fn clear_conversation_messages(&self, conv_id: String) -> Result<usize, CoreError> {
        cancel_and_cleanup_transfers_for_conv(&self.state, &conv_id).await;
        cleanup_burn_media_for_conv(&self.state, &conv_id).await;
        Ok(self
            .state
            .storage
            .clear_conversation_messages(conv_id)
            .await?)
    }

    /// Deletes a conversation after canceling active transfers (cleaning `.part`) and erasing any
    /// `burn_media/` files and deadlines.
    pub async fn delete_conversation(&self, conv_id: String) -> Result<bool, CoreError> {
        if conv_id == SELF_CONV_ID {
            return Err(CoreError::InvalidArgument(
                "文件传输助手会话不可删除".to_string(),
            ));
        }
        cancel_and_cleanup_transfers_for_conv(&self.state, &conv_id).await;
        cleanup_burn_media_for_conv(&self.state, &conv_id).await;
        Ok(self.state.storage.delete_conversation(conv_id).await?)
    }

    // -----------------------------------------------------------------------
    // 8. Team Isolation (`network_id`) & Local Blocklist (`is_blocked`)
    // -----------------------------------------------------------------------
}

fn check_burn_target_capability(
    state: &SharedCoreState,
    target_user_id: &UserId,
    ttl_secs: u32,
) -> Result<(), CoreError> {
    let target_devices = state.online_devices_for_user(target_user_id);
    if target_devices.is_empty() {
        return Ok(());
    }
    let net = state.net()?;
    let peers_by_did: HashMap<DeviceId, (u32, String)> = net
        .peers()
        .into_iter()
        .map(|p| (p.device_id, (p.capability_flags, p.app_version)))
        .collect();
    let has_capable_or_unknown = target_devices.iter().any(|did| {
        peers_by_did
            .get(did)
            .is_none_or(|(caps, _)| has_capability(*caps, CAP_BURN_MESSAGE))
    });
    if !has_capable_or_unknown {
        return Err(CoreError::InvalidArgument(
            BURN_PEER_UNSUPPORTED_ERR.to_string(),
        ));
    }
    if ttl_secs < 5
        && let Ok(min_sub5_ver) = lm_proto::parse_semver("0.1.11")
    {
        let has_legacy_burn_device = target_devices.iter().any(|did| {
            let Some((caps, app_version)) = peers_by_did.get(did) else {
                return false;
            };
            has_capability(*caps, CAP_BURN_MESSAGE)
                && lm_proto::parse_semver(app_version).is_ok_and(|ver| ver < min_sub5_ver)
        });
        if has_legacy_burn_device {
            return Err(CoreError::InvalidArgument(
                "对方客户端版本较旧，暂仅支持 5 秒及以上阅后即焚，请调整时长或提醒对方升级"
                    .to_string(),
            ));
        }
    }
    Ok(())
}
