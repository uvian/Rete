use super::*;

impl LimesCore {
    // -----------------------------------------------------------------------
    // 5. File & Folder Streaming Send Queue + Threshold Manual Confirmation
    // -----------------------------------------------------------------------

    /// Enqueues a single file transfer to `target_user_id`'s highest-priority reachable device,
    /// applying same-account multi-device routing policy when `target_user_id == self.user_id()`
    /// and the account has `>= 3` non-revoked devices.
    pub async fn enqueue_file_send(
        &self,
        target_user_id: UserId,
        file_path: PathBuf,
    ) -> Result<QueuedTransferInfo, CoreError> {
        if self.state.is_user_blocked(&target_user_id) {
            return Err(CoreError::PeerBlocked);
        }
        let local_uid = self.user_id();
        if target_user_id == local_uid {
            let local_did = self.device_id();
            let device_count = self.state.own_non_revoked_device_count().await;
            if device_count >= 3 {
                let policy = self.state.get_multi_device_file_policy();
                match policy.mode {
                    MultiDeviceFileMode::PrimaryDevice => {
                        let effective_primary = self.state.refresh_primary_device_flag().await;
                        let online_own = self.state.own_other_online_devices();
                        if let Some(primary_did) = effective_primary
                            && primary_did != local_did
                            && online_own.contains(&primary_did)
                            && is_device_auto_receive_enabled(&policy, &primary_did, true)
                        {
                            return self
                                .enqueue_file_send_to_device_inner(
                                    primary_did,
                                    file_path,
                                    Some(SELF_CONV_ID.to_string()),
                                    true,
                                )
                                .await;
                        }
                        return self.enqueue_local_only_self_file(file_path).await;
                    }
                    MultiDeviceFileMode::AskAll => {
                        return self.enqueue_local_only_self_file(file_path).await;
                    }
                }
            }
            let devices = self.state.online_devices_for_user(&target_user_id);
            let target_did = devices.first().copied().ok_or(CoreError::PeerOffline)?;
            return self
                .enqueue_file_send_to_device_inner(
                    target_did,
                    file_path,
                    Some(SELF_CONV_ID.to_string()),
                    true,
                )
                .await;
        }
        let devices = self.state.online_devices_for_user(&target_user_id);
        let target_did = devices.first().copied().ok_or(CoreError::PeerOffline)?;
        self.enqueue_file_send_to_device_inner(
            target_did,
            file_path,
            Some(dm_conv_id(&target_user_id)),
            true,
        )
        .await
    }

    /// Records a single file in `SELF_CONV_ID` locally, computes its BLAKE3 hash asynchronously,
    /// finalizes it as `Send/Done`, and pushes `FileTransferMetaSync` to online own devices.
    pub async fn enqueue_local_only_self_file(
        &self,
        file_path: PathBuf,
    ) -> Result<QueuedTransferInfo, CoreError> {
        let meta = tokio::fs::metadata(&file_path).await?;
        if !meta.is_file() {
            return Err(CoreError::InvalidArgument(format!(
                "path is not a regular file: {}",
                file_path.display()
            )));
        }
        let file_name = file_path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| CoreError::InvalidArgument("invalid UTF-8 file name".into()))?
            .to_string();

        let now_ms = now_unix_ms() as i64;
        let conv_id = SELF_CONV_ID.to_string();
        self.state
            .ensure_conversation_for_id(&conv_id, now_ms)
            .await?;

        let msg_id = ulid::Ulid::new().to_string();
        let transfer_id = ulid::Ulid::new().to_string();
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let local_did_hex = id_to_hex(&local_did);
        let chunk_size = self.state.config.file_policy.chunk_size;
        let clamped_chunk_size = chunk_size.clamp(1, lm_proto::MAX_CHUNK_SIZE);
        let total_size = meta.len();

        let sort_ts = self.state.next_sort_ts(&conv_id, now_ms).await;
        self.state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: msg_id.clone(),
                    conv_id: conv_id.clone(),
                    sender_uid: id_to_hex(&local_uid),
                    sender_did: local_did_hex.clone(),
                    msg_type: MessageType::File,
                    content: file_name.clone(),
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: now_ms,
                    sort_ts,
                    extra_json: None,
                },
                Some(file_name.clone()),
            )
            .await?;

        let ft_record = FileTransferRecord {
            transfer_id: transfer_id.clone(),
            msg_id: msg_id.clone(),
            direction: TransferDirection::Send,
            peer_did: local_did_hex,
            file_name: file_name.clone(),
            rel_path: String::new(),
            total_size,
            chunk_size,
            blake3_hash: None,
            local_path: file_path.to_string_lossy().into_owned(),
            chunk_bitmap: Vec::new(),
            transferred: total_size,
            state: TransferState::Queued,
            updated_at: now_ms,
            has_remote_copy: false,
        };
        self.state
            .storage
            .upsert_file_transfer(ft_record.clone())
            .await?;

        let st_bg = Arc::clone(&self.state);
        let bg_path = file_path.clone();
        let bg_tid = transfer_id.clone();
        let bg_msg_id = msg_id.clone();
        let bg_conv_id = conv_id;
        let bg_file_name = file_name.clone();
        tokio::spawn(async move {
            let hash_res =
                tokio::task::spawn_blocking(move || hash_file_blake3_sync(&bg_path)).await;
            let (hashed_size, blake3_bytes) = match hash_res {
                Ok(Ok(pair)) => pair,
                Ok(Err(err)) => {
                    warn!(%err, transfer_id = %bg_tid, "failed hashing local self-transfer file");
                    let is_canceled_mem = st_bg
                        .canceled_transfers
                        .lock()
                        .map(|mut set| set.remove(&bg_tid))
                        .unwrap_or(false);
                    let current_state = st_bg
                        .storage
                        .get_file_transfer(bg_tid.clone())
                        .await
                        .ok()
                        .flatten()
                        .map(|r| r.state);
                    if !is_canceled_mem && current_state != Some(TransferState::Canceled) {
                        let _ = st_bg
                            .storage
                            .update_transfer_state(
                                bg_tid,
                                TransferState::Failed,
                                None,
                                now_unix_ms() as i64,
                            )
                            .await;
                    }
                    return;
                }
                Err(err) => {
                    warn!(%err, transfer_id = %bg_tid, "hash task join error for local self-transfer");
                    return;
                }
            };
            let Some(updated) = finalize_local_only_self_transfer(
                &st_bg,
                ft_record,
                hashed_size,
                blake3_bytes,
                now_unix_ms() as i64,
            )
            .await
            else {
                return;
            };
            let _ = updated;
            st_bg.emit(CoreEvent::FileTransferCompleted {
                transfer_id: bg_tid.clone(),
                conv_id: Some(bg_conv_id.clone()),
                msg_id: Some(bg_msg_id.clone()),
                direction: TransferDirection::Send,
                file_name: bg_file_name.clone(),
                rel_path: String::new(),
                total_size: hashed_size,
                local_path: file_path,
                instant_matched: false,
            });
            let item = FileTransferMetaItem {
                transfer_id: bg_tid,
                msg_id: bg_msg_id,
                conv_id: bg_conv_id,
                sender_uid: local_uid,
                sender_did: local_did,
                origin_peer_did: local_did,
                file_name: bg_file_name,
                rel_path: String::new(),
                total_size: hashed_size,
                chunk_size: clamped_chunk_size,
                blake3_hash: Some(blake3_bytes),
                created_at_ms: now_ms.max(0) as u64,
            };
            if item.validate().is_ok() {
                push_file_transfer_meta_to_own_devices(st_bg, vec![item]).await;
            }
        });

        Ok(QueuedTransferInfo {
            transfer_id,
            msg_id,
            file_name,
            rel_path: String::new(),
            total_size,
        })
    }

    /// Enqueues a single file transfer to a specific `target_device_id` on the streaming send queue.
    pub async fn enqueue_file_send_to_device(
        &self,
        target_device_id: DeviceId,
        file_path: PathBuf,
        conv_id: Option<String>,
    ) -> Result<QueuedTransferInfo, CoreError> {
        self.enqueue_file_send_to_device_inner(target_device_id, file_path, conv_id, false)
            .await
    }

    async fn enqueue_file_send_to_device_inner(
        &self,
        target_device_id: DeviceId,
        file_path: PathBuf,
        conv_id: Option<String>,
        exclude_target_from_meta: bool,
    ) -> Result<QueuedTransferInfo, CoreError> {
        let meta = tokio::fs::metadata(&file_path).await?;
        if !meta.is_file() {
            return Err(CoreError::InvalidArgument(format!(
                "path is not a regular file: {}",
                file_path.display()
            )));
        }
        let file_name = file_path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| CoreError::InvalidArgument("invalid UTF-8 file name".into()))?
            .to_string();

        let now_ms = now_unix_ms() as i64;
        let conv_id = conv_id.unwrap_or_else(|| {
            self.state
                .user_for_device(&target_device_id)
                .map(|u| dm_conv_id(&u))
                .unwrap_or_else(|| format!("dm:{}", id_to_hex(&target_device_id)))
        });
        self.state
            .ensure_conversation_for_id(&conv_id, now_ms)
            .await?;

        let msg_id = ulid::Ulid::new().to_string();
        let transfer_id = ulid::Ulid::new().to_string();
        let local_uid = self.user_id();
        let local_did = self.device_id();

        let sort_ts = self.state.next_sort_ts(&conv_id, now_ms).await;
        let chunk_size = self.state.config.file_policy.chunk_size;
        self.state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: msg_id.clone(),
                    conv_id: conv_id.clone(),
                    sender_uid: id_to_hex(&local_uid),
                    sender_did: id_to_hex(&local_did),
                    msg_type: MessageType::File,
                    content: file_name.clone(),
                    reply_to_id: None,
                    status: MessageStatus::Sending,
                    created_at: now_ms,
                    sort_ts,
                    extra_json: None,
                },
                Some(file_name.clone()),
            )
            .await?;

        self.state
            .storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: transfer_id.clone(),
                msg_id: msg_id.clone(),
                direction: TransferDirection::Send,
                peer_did: id_to_hex(&target_device_id),
                file_name: file_name.clone(),
                rel_path: String::new(),
                total_size: meta.len(),
                chunk_size,
                blake3_hash: None,
                local_path: file_path.to_string_lossy().into_owned(),
                chunk_bitmap: Vec::new(),
                transferred: 0,
                state: TransferState::Queued,
                updated_at: now_ms,
                has_remote_copy: false,
            })
            .await?;

        let job = QueuedSendJob {
            transfer_id: transfer_id.clone(),
            msg_id: msg_id.clone(),
            target_device_id,
            source_path: file_path,
            file_name: file_name.clone(),
            rel_path: String::new(),
            total_size: meta.len(),
            chunk_size,
            mime_type: "application/octet-stream".to_string(),
            is_cas_media: false,
        };
        self.state
            .send_queue_tx
            .send(job)
            .await
            .map_err(|_| CoreError::ShuttingDown)?;

        if !is_system_transfer_msg_id(&msg_id) {
            let item = FileTransferMetaItem {
                transfer_id: transfer_id.clone(),
                msg_id: msg_id.clone(),
                conv_id,
                sender_uid: local_uid,
                sender_did: local_did,
                origin_peer_did: local_did,
                file_name: file_name.clone(),
                rel_path: String::new(),
                total_size: meta.len(),
                chunk_size: chunk_size.clamp(1, lm_proto::MAX_CHUNK_SIZE),
                blake3_hash: None,
                created_at_ms: now_ms.max(0) as u64,
            };
            if item.validate().is_ok() {
                let st_meta = Arc::clone(&self.state);
                let exclude = exclude_target_from_meta.then_some(target_device_id);
                tokio::spawn(async move {
                    push_file_transfer_meta_to_own_devices_except(st_meta, vec![item], exclude)
                        .await;
                });
            }
        }

        Ok(QueuedTransferInfo {
            transfer_id,
            msg_id,
            file_name,
            rel_path: String::new(),
            total_size: meta.len(),
        })
    }

    /// Recursively walks `folder_path` off the async executor and enqueues every regular file with
    /// its preserved relative path (`<FolderName>/sub/file`) onto the streaming send queue under
    /// one shared `folder` message `msg_id`.
    pub async fn enqueue_folder_send(
        &self,
        target_user_id: UserId,
        folder_path: PathBuf,
    ) -> Result<FolderSendReport, CoreError> {
        if self.state.is_user_blocked(&target_user_id) {
            return Err(CoreError::PeerBlocked);
        }
        let local_uid = self.user_id();
        if target_user_id == local_uid {
            let local_did = self.device_id();
            let device_count = self.state.own_non_revoked_device_count().await;
            if device_count >= 3 {
                let policy = self.state.get_multi_device_file_policy();
                match policy.mode {
                    MultiDeviceFileMode::PrimaryDevice => {
                        let effective_primary = self.state.refresh_primary_device_flag().await;
                        let online_own = self.state.own_other_online_devices();
                        if let Some(primary_did) = effective_primary
                            && primary_did != local_did
                            && online_own.contains(&primary_did)
                            && is_device_auto_receive_enabled(&policy, &primary_did, true)
                        {
                            return self
                                .enqueue_folder_send_to_device_inner(
                                    primary_did,
                                    folder_path,
                                    Some(SELF_CONV_ID.to_string()),
                                    true,
                                )
                                .await;
                        }
                        return self.enqueue_local_only_self_folder(folder_path).await;
                    }
                    MultiDeviceFileMode::AskAll => {
                        return self.enqueue_local_only_self_folder(folder_path).await;
                    }
                }
            }
            let devices = self.state.online_devices_for_user(&target_user_id);
            let target_did = devices.first().copied().ok_or(CoreError::PeerOffline)?;
            return self
                .enqueue_folder_send_to_device_inner(
                    target_did,
                    folder_path,
                    Some(SELF_CONV_ID.to_string()),
                    true,
                )
                .await;
        }
        let devices = self.state.online_devices_for_user(&target_user_id);
        let target_did = devices.first().copied().ok_or(CoreError::PeerOffline)?;
        self.enqueue_folder_send_to_device_inner(
            target_did,
            folder_path,
            Some(dm_conv_id(&target_user_id)),
            true,
        )
        .await
    }

    async fn enqueue_local_only_self_folder(
        &self,
        folder_path: PathBuf,
    ) -> Result<FolderSendReport, CoreError> {
        let folder_path_bg = folder_path.clone();
        let (folder_name, entries) =
            tokio::task::spawn_blocking(move || collect_folder_entries(&folder_path_bg))
                .await
                .map_err(|e| CoreError::TaskJoin(e.to_string()))??;
        if entries.is_empty() {
            return Err(CoreError::InvalidArgument(format!(
                "folder contains no regular files: {}",
                folder_path.display()
            )));
        }

        let now_ms = now_unix_ms() as i64;
        let conv_id = SELF_CONV_ID.to_string();
        self.state
            .ensure_conversation_for_id(&conv_id, now_ms)
            .await?;

        let msg_id = ulid::Ulid::new().to_string();
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let local_did_hex = id_to_hex(&local_did);
        let total_bytes: u64 = entries.iter().map(|e| e.size).sum();

        let summary_json = serde_json::json!({
            "folder_name": folder_name,
            "total_files": entries.len(),
            "total_bytes": total_bytes,
        })
        .to_string();

        let sort_ts = self.state.next_sort_ts(&conv_id, now_ms).await;
        self.state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: msg_id.clone(),
                    conv_id: conv_id.clone(),
                    sender_uid: id_to_hex(&local_uid),
                    sender_did: local_did_hex.clone(),
                    msg_type: MessageType::Folder,
                    content: summary_json,
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: now_ms,
                    sort_ts,
                    extra_json: None,
                },
                Some(folder_name.clone()),
            )
            .await?;

        let chunk_size = self.state.config.file_policy.chunk_size;
        let clamped_chunk_size = chunk_size.clamp(1, lm_proto::MAX_CHUNK_SIZE);
        let mut transfers = Vec::with_capacity(entries.len());
        let mut work_items = Vec::with_capacity(entries.len());

        for entry in entries {
            let transfer_id = ulid::Ulid::new().to_string();
            let ft_record = FileTransferRecord {
                transfer_id: transfer_id.clone(),
                msg_id: msg_id.clone(),
                direction: TransferDirection::Send,
                peer_did: local_did_hex.clone(),
                file_name: entry.file_name.clone(),
                rel_path: entry.rel_path.clone(),
                total_size: entry.size,
                chunk_size,
                blake3_hash: None,
                local_path: entry.abs_path.to_string_lossy().into_owned(),
                chunk_bitmap: Vec::new(),
                transferred: entry.size,
                state: TransferState::Queued,
                updated_at: now_ms,
                has_remote_copy: false,
            };
            self.state
                .storage
                .upsert_file_transfer(ft_record.clone())
                .await?;
            transfers.push(QueuedTransferInfo {
                transfer_id: transfer_id.clone(),
                msg_id: msg_id.clone(),
                file_name: entry.file_name.clone(),
                rel_path: entry.rel_path.clone(),
                total_size: entry.size,
            });
            work_items.push((ft_record, entry));
        }

        let st_bg = Arc::clone(&self.state);
        let bg_msg_id = msg_id.clone();
        let bg_conv_id = conv_id.clone();
        tokio::spawn(async move {
            let mut meta_items = Vec::with_capacity(work_items.len());
            for (ft_record, entry) in work_items {
                let path_for_hash = entry.abs_path.clone();
                let hash_res =
                    tokio::task::spawn_blocking(move || hash_file_blake3_sync(&path_for_hash))
                        .await;
                let (hashed_size, blake3_bytes) = match hash_res {
                    Ok(Ok(pair)) => pair,
                    Ok(Err(err)) => {
                        warn!(%err, transfer_id = %ft_record.transfer_id, "failed hashing local folder entry");
                        let is_canceled_mem = st_bg
                            .canceled_transfers
                            .lock()
                            .map(|mut set| set.remove(&ft_record.transfer_id))
                            .unwrap_or(false);
                        let current_state = st_bg
                            .storage
                            .get_file_transfer(ft_record.transfer_id.clone())
                            .await
                            .ok()
                            .flatten()
                            .map(|r| r.state);
                        if !is_canceled_mem && current_state != Some(TransferState::Canceled) {
                            let _ = st_bg
                                .storage
                                .update_transfer_state(
                                    ft_record.transfer_id,
                                    TransferState::Failed,
                                    None,
                                    now_unix_ms() as i64,
                                )
                                .await;
                        }
                        continue;
                    }
                    Err(err) => {
                        warn!(%err, transfer_id = %ft_record.transfer_id, "hash task join error for folder entry");
                        continue;
                    }
                };
                let Some(updated) = finalize_local_only_self_transfer(
                    &st_bg,
                    ft_record,
                    hashed_size,
                    blake3_bytes,
                    now_unix_ms() as i64,
                )
                .await
                else {
                    continue;
                };
                st_bg.emit(CoreEvent::FileTransferCompleted {
                    transfer_id: updated.transfer_id.clone(),
                    conv_id: Some(bg_conv_id.clone()),
                    msg_id: Some(bg_msg_id.clone()),
                    direction: TransferDirection::Send,
                    file_name: entry.file_name.clone(),
                    rel_path: entry.rel_path.clone(),
                    total_size: hashed_size,
                    local_path: entry.abs_path,
                    instant_matched: false,
                });
                let item = FileTransferMetaItem {
                    transfer_id: updated.transfer_id,
                    msg_id: bg_msg_id.clone(),
                    conv_id: bg_conv_id.clone(),
                    sender_uid: local_uid,
                    sender_did: local_did,
                    origin_peer_did: local_did,
                    file_name: entry.file_name,
                    rel_path: entry.rel_path,
                    total_size: hashed_size,
                    chunk_size: clamped_chunk_size,
                    blake3_hash: Some(blake3_bytes),
                    created_at_ms: now_ms.max(0) as u64,
                };
                if item.validate().is_ok() {
                    meta_items.push(item);
                }
            }
            if !meta_items.is_empty() {
                push_file_transfer_meta_to_own_devices(st_bg, meta_items).await;
            }
        });

        Ok(FolderSendReport {
            msg_id,
            conv_id,
            folder_name,
            total_files: transfers.len(),
            total_bytes,
            transfers,
        })
    }

    /// Enqueues a recursive folder streaming send targeting a specific `target_device_id`.
    pub async fn enqueue_folder_send_to_device(
        &self,
        target_device_id: DeviceId,
        folder_path: PathBuf,
        conv_id: Option<String>,
    ) -> Result<FolderSendReport, CoreError> {
        self.enqueue_folder_send_to_device_inner(target_device_id, folder_path, conv_id, false)
            .await
    }

    async fn enqueue_folder_send_to_device_inner(
        &self,
        target_device_id: DeviceId,
        folder_path: PathBuf,
        conv_id: Option<String>,
        exclude_target_from_meta: bool,
    ) -> Result<FolderSendReport, CoreError> {
        let folder_path_bg = folder_path.clone();
        let (folder_name, entries) =
            tokio::task::spawn_blocking(move || collect_folder_entries(&folder_path_bg))
                .await
                .map_err(|e| CoreError::TaskJoin(e.to_string()))??;

        if entries.is_empty() {
            return Err(CoreError::InvalidArgument(format!(
                "folder contains no regular files: {}",
                folder_path.display()
            )));
        }

        let now_ms = now_unix_ms() as i64;
        let conv_id = conv_id.unwrap_or_else(|| {
            self.state
                .user_for_device(&target_device_id)
                .map(|u| dm_conv_id(&u))
                .unwrap_or_else(|| format!("dm:{}", id_to_hex(&target_device_id)))
        });
        self.state
            .ensure_conversation_for_id(&conv_id, now_ms)
            .await?;

        let msg_id = ulid::Ulid::new().to_string();
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let total_bytes: u64 = entries.iter().map(|e| e.size).sum();

        let summary_json = serde_json::json!({
            "folder_name": folder_name,
            "total_files": entries.len(),
            "total_bytes": total_bytes,
        })
        .to_string();

        let sort_ts = self.state.next_sort_ts(&conv_id, now_ms).await;
        self.state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: msg_id.clone(),
                    conv_id: conv_id.clone(),
                    sender_uid: id_to_hex(&local_uid),
                    sender_did: id_to_hex(&local_did),
                    msg_type: MessageType::Folder,
                    content: summary_json,
                    reply_to_id: None,
                    status: MessageStatus::Sending,
                    created_at: now_ms,
                    sort_ts,
                    extra_json: None,
                },
                Some(folder_name.clone()),
            )
            .await?;

        let mut transfers = Vec::with_capacity(entries.len());
        let mut meta_items = Vec::with_capacity(entries.len());
        let peer_did_hex = id_to_hex(&target_device_id);
        let chunk_size = self.state.config.file_policy.chunk_size;
        let clamped_chunk_size = chunk_size.clamp(1, lm_proto::MAX_CHUNK_SIZE);

        for entry in entries {
            let transfer_id = ulid::Ulid::new().to_string();
            self.state
                .storage
                .upsert_file_transfer(FileTransferRecord {
                    transfer_id: transfer_id.clone(),
                    msg_id: msg_id.clone(),
                    direction: TransferDirection::Send,
                    peer_did: peer_did_hex.clone(),
                    file_name: entry.file_name.clone(),
                    rel_path: entry.rel_path.clone(),
                    total_size: entry.size,
                    chunk_size,
                    blake3_hash: None,
                    local_path: entry.abs_path.to_string_lossy().into_owned(),
                    chunk_bitmap: Vec::new(),
                    transferred: 0,
                    state: TransferState::Queued,
                    updated_at: now_ms,
                    has_remote_copy: false,
                })
                .await?;

            self.state
                .send_queue_tx
                .send(QueuedSendJob {
                    transfer_id: transfer_id.clone(),
                    msg_id: msg_id.clone(),
                    target_device_id,
                    source_path: entry.abs_path,
                    file_name: entry.file_name.clone(),
                    rel_path: entry.rel_path.clone(),
                    total_size: entry.size,
                    chunk_size,
                    mime_type: "application/octet-stream".to_string(),
                    is_cas_media: false,
                })
                .await
                .map_err(|_| CoreError::ShuttingDown)?;

            if !is_system_transfer_msg_id(&msg_id) {
                let item = FileTransferMetaItem {
                    transfer_id: transfer_id.clone(),
                    msg_id: msg_id.clone(),
                    conv_id: conv_id.clone(),
                    sender_uid: local_uid,
                    sender_did: local_did,
                    origin_peer_did: local_did,
                    file_name: entry.file_name.clone(),
                    rel_path: entry.rel_path.clone(),
                    total_size: entry.size,
                    chunk_size: clamped_chunk_size,
                    blake3_hash: None,
                    created_at_ms: now_ms.max(0) as u64,
                };
                if item.validate().is_ok() {
                    meta_items.push(item);
                }
            }

            transfers.push(QueuedTransferInfo {
                transfer_id,
                msg_id: msg_id.clone(),
                file_name: entry.file_name,
                rel_path: entry.rel_path,
                total_size: entry.size,
            });
        }

        if !meta_items.is_empty() {
            let st_meta = Arc::clone(&self.state);
            let exclude = exclude_target_from_meta.then_some(target_device_id);
            tokio::spawn(async move {
                push_file_transfer_meta_to_own_devices_except(st_meta, meta_items, exclude).await;
            });
        }

        Ok(FolderSendReport {
            msg_id,
            conv_id,
            folder_name,
            total_files: transfers.len(),
            total_bytes,
            transfers,
        })
    }

    /// Sends a single file or image to a group chat as **one** canonical `grp:<group_id>` message
    /// (`MessageType::Image` for image extensions, else `MessageType::File`) plus **one**
    /// canonical `Send` `FileTransferRecord`, then fans out read-only Stream `0x02` streams to each
    /// online group member's best device (bounded concurrency) sharing the same `msg_id` and
    /// `transfer_id`.
    ///
    /// When no other group members are currently online, the local group message and `Send/Done`
    /// record are still persisted so offline members can sync the card via `SyncScope::Group` and
    /// pull the file on demand when they reconnect.
    pub async fn enqueue_group_file_send(
        &self,
        group_id: String,
        file_path: PathBuf,
    ) -> Result<QueuedTransferInfo, CoreError> {
        let Some(group) = self.state.storage.get_group(group_id.clone()).await? else {
            return Err(CoreError::GroupNotFound(group_id));
        };
        let members = self
            .state
            .storage
            .list_group_members(group_id.clone())
            .await?;

        let meta = tokio::fs::metadata(&file_path).await?;
        if !meta.is_file() {
            return Err(CoreError::InvalidArgument(format!(
                "path is not a regular file: {}",
                file_path.display()
            )));
        }
        let file_name = file_path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| CoreError::InvalidArgument("invalid UTF-8 file name".into()))?
            .to_string();

        let path_for_hash = file_path.clone();
        let (total_size, blake3_bytes) =
            tokio::task::spawn_blocking(move || hash_file_blake3_sync(&path_for_hash))
                .await
                .map_err(|e| CoreError::TaskJoin(e.to_string()))??;

        let now_ms = now_unix_ms() as i64;
        let conv_id = group.conv_id;
        self.state
            .ensure_conversation_for_id(&conv_id, now_ms)
            .await?;

        let local_uid = self.user_id();
        let local_did = self.device_id();
        let local_did_hex = id_to_hex(&local_did);
        let msg_id = ulid::Ulid::new().to_string();
        let transfer_id = ulid::Ulid::new().to_string();
        let chunk_size = self
            .state
            .config
            .file_policy
            .chunk_size
            .clamp(1, lm_proto::MAX_CHUNK_SIZE);
        let blake3_hex = id_to_hex(&blake3_bytes);
        let msg_type = if is_image_file_name(&file_name) {
            MessageType::Image
        } else {
            MessageType::File
        };

        let (chat_targets, fanout_targets) = collect_group_online_targets(&self.state, &members);
        let has_fanout = !fanout_targets.is_empty();

        let group_file_extra = GroupFileExtra {
            transfer_id: transfer_id.clone(),
            file_name: file_name.clone(),
            rel_path: String::new(),
            total_size,
            chunk_size,
            blake3_hash: Some(blake3_hex.clone()),
            entries: Vec::new(),
        };
        let extra_json = GroupFileExtra::merge_into_extra_json(None, &group_file_extra);

        let sort_ts = self.state.next_sort_ts(&conv_id, now_ms).await;
        let msg_rec = MessageRecord {
            msg_id: msg_id.clone(),
            conv_id: conv_id.clone(),
            sender_uid: id_to_hex(&local_uid),
            sender_did: local_did_hex.clone(),
            msg_type,
            content: file_name.clone(),
            reply_to_id: None,
            status: if has_fanout {
                MessageStatus::Sending
            } else {
                MessageStatus::Sent
            },
            created_at: now_ms,
            sort_ts,
            extra_json,
        };
        self.state
            .storage
            .insert_message(msg_rec.clone(), Some(file_name.clone()))
            .await?;

        let ft_record = FileTransferRecord {
            transfer_id: transfer_id.clone(),
            msg_id: msg_id.clone(),
            direction: TransferDirection::Send,
            peer_did: local_did_hex,
            file_name: file_name.clone(),
            rel_path: String::new(),
            total_size,
            chunk_size,
            blake3_hash: Some(blake3_hex),
            local_path: file_path.to_string_lossy().into_owned(),
            chunk_bitmap: Vec::new(),
            transferred: if has_fanout { 0 } else { total_size },
            state: if has_fanout {
                TransferState::Queued
            } else {
                TransferState::Done
            },
            updated_at: now_ms,
            has_remote_copy: false,
        };
        self.state.storage.upsert_file_transfer(ft_record).await?;

        let any_chat_delivered =
            push_group_file_chat_message(&self.state, &msg_rec, &chat_targets).await;

        let fanout_item = GroupFanoutItem {
            transfer_id: transfer_id.clone(),
            source_path: file_path,
            file_name: file_name.clone(),
            rel_path: String::new(),
            total_size,
            chunk_size,
            blake3_bytes,
            created_at_ms: now_ms.max(0) as u64,
        };

        if !has_fanout {
            finalize_empty_group_fanout(&self.state, &conv_id, &msg_id, vec![fanout_item]).await;
        } else {
            spawn_group_fanout_task(
                Arc::clone(&self.state),
                conv_id,
                msg_id.clone(),
                any_chat_delivered,
                fanout_targets,
                vec![fanout_item],
            );
        }

        Ok(QueuedTransferInfo {
            transfer_id,
            msg_id,
            file_name,
            rel_path: String::new(),
            total_size,
        })
    }

    /// Recursively sends a folder to a group chat as **one** canonical `grp:<group_id>` `Folder`
    /// message with one `transfer_id` per sub-file (all sharing the same `msg_id`), then fans out
    /// read-only Stream `0x02` streams to each online group member's best device.
    pub async fn enqueue_group_folder_send(
        &self,
        group_id: String,
        folder_path: PathBuf,
    ) -> Result<FolderSendReport, CoreError> {
        let Some(group) = self.state.storage.get_group(group_id.clone()).await? else {
            return Err(CoreError::GroupNotFound(group_id));
        };
        let members = self
            .state
            .storage
            .list_group_members(group_id.clone())
            .await?;

        let folder_path_bg = folder_path.clone();
        let (folder_name, hashed_entries) =
            tokio::task::spawn_blocking(move || -> Result<_, CoreError> {
                let (root_name, entries) = collect_folder_entries(&folder_path_bg)?;
                let mut hashed = Vec::with_capacity(entries.len());
                for entry in entries {
                    let (hashed_size, blake3_bytes) = hash_file_blake3_sync(&entry.abs_path)?;
                    hashed.push((entry, hashed_size, blake3_bytes));
                }
                Ok((root_name, hashed))
            })
            .await
            .map_err(|e| CoreError::TaskJoin(e.to_string()))??;

        if hashed_entries.is_empty() {
            return Err(CoreError::InvalidArgument(format!(
                "folder contains no regular files: {}",
                folder_path.display()
            )));
        }

        let now_ms = now_unix_ms() as i64;
        let conv_id = group.conv_id;
        self.state
            .ensure_conversation_for_id(&conv_id, now_ms)
            .await?;

        let local_uid = self.user_id();
        let local_did = self.device_id();
        let local_did_hex = id_to_hex(&local_did);
        let msg_id = ulid::Ulid::new().to_string();
        let chunk_size = self
            .state
            .config
            .file_policy
            .chunk_size
            .clamp(1, lm_proto::MAX_CHUNK_SIZE);
        let total_bytes: u64 = hashed_entries.iter().map(|(_, sz, _)| *sz).sum();

        let (chat_targets, fanout_targets) = collect_group_online_targets(&self.state, &members);
        let has_fanout = !fanout_targets.is_empty();

        let mut transfers = Vec::with_capacity(hashed_entries.len());
        let mut fanout_items = Vec::with_capacity(hashed_entries.len());
        let mut meta_entries = Vec::with_capacity(hashed_entries.len().min(MAX_GROUP_FILE_ENTRIES));

        for (entry, hashed_size, blake3_bytes) in hashed_entries {
            let transfer_id = ulid::Ulid::new().to_string();
            let blake3_hex = id_to_hex(&blake3_bytes);
            if meta_entries.len() < MAX_GROUP_FILE_ENTRIES {
                meta_entries.push(GroupFileEntryMeta {
                    transfer_id: transfer_id.clone(),
                    file_name: entry.file_name.clone(),
                    rel_path: entry.rel_path.clone(),
                    total_size: hashed_size,
                    chunk_size,
                    blake3_hash: Some(blake3_hex.clone()),
                });
            }
            transfers.push(QueuedTransferInfo {
                transfer_id: transfer_id.clone(),
                msg_id: msg_id.clone(),
                file_name: entry.file_name.clone(),
                rel_path: entry.rel_path.clone(),
                total_size: hashed_size,
            });
            fanout_items.push(GroupFanoutItem {
                transfer_id,
                source_path: entry.abs_path,
                file_name: entry.file_name,
                rel_path: entry.rel_path,
                total_size: hashed_size,
                chunk_size,
                blake3_bytes,
                created_at_ms: now_ms.max(0) as u64,
            });
        }

        let extra_json = meta_entries.first().and_then(|first| {
            let extra = GroupFileExtra {
                transfer_id: first.transfer_id.clone(),
                file_name: first.file_name.clone(),
                rel_path: first.rel_path.clone(),
                total_size: first.total_size,
                chunk_size: first.chunk_size,
                blake3_hash: first.blake3_hash.clone(),
                entries: meta_entries.clone(),
            };
            GroupFileExtra::merge_into_extra_json(None, &extra)
        });

        let summary_json = serde_json::json!({
            "folder_name": folder_name,
            "total_files": transfers.len(),
            "total_bytes": total_bytes,
        })
        .to_string();

        let sort_ts = self.state.next_sort_ts(&conv_id, now_ms).await;
        let msg_rec = MessageRecord {
            msg_id: msg_id.clone(),
            conv_id: conv_id.clone(),
            sender_uid: id_to_hex(&local_uid),
            sender_did: local_did_hex.clone(),
            msg_type: MessageType::Folder,
            content: summary_json,
            reply_to_id: None,
            status: if has_fanout {
                MessageStatus::Sending
            } else {
                MessageStatus::Sent
            },
            created_at: now_ms,
            sort_ts,
            extra_json,
        };
        self.state
            .storage
            .insert_message(msg_rec.clone(), Some(folder_name.clone()))
            .await?;

        for item in &fanout_items {
            self.state
                .storage
                .upsert_file_transfer(FileTransferRecord {
                    transfer_id: item.transfer_id.clone(),
                    msg_id: msg_id.clone(),
                    direction: TransferDirection::Send,
                    peer_did: local_did_hex.clone(),
                    file_name: item.file_name.clone(),
                    rel_path: item.rel_path.clone(),
                    total_size: item.total_size,
                    chunk_size: item.chunk_size,
                    blake3_hash: Some(id_to_hex(&item.blake3_bytes)),
                    local_path: item.source_path.to_string_lossy().into_owned(),
                    chunk_bitmap: Vec::new(),
                    transferred: if has_fanout { 0 } else { item.total_size },
                    state: if has_fanout {
                        TransferState::Queued
                    } else {
                        TransferState::Done
                    },
                    updated_at: now_ms,
                    has_remote_copy: false,
                })
                .await?;
        }

        let any_chat_delivered =
            push_group_file_chat_message(&self.state, &msg_rec, &chat_targets).await;

        if !has_fanout {
            finalize_empty_group_fanout(&self.state, &conv_id, &msg_id, fanout_items).await;
        } else {
            spawn_group_fanout_task(
                Arc::clone(&self.state),
                conv_id.clone(),
                msg_id.clone(),
                any_chat_delivered,
                fanout_targets,
                fanout_items,
            );
        }

        Ok(FolderSendReport {
            msg_id,
            conv_id,
            folder_name,
            total_files: transfers.len(),
            total_bytes,
            transfers,
        })
    }

    /// Direct synchronous-await file send to a peer device (useful for CLI oneshot & deterministic tests).
    pub async fn send_file_now_to_device(
        &self,
        target_device_id: DeviceId,
        file_path: PathBuf,
    ) -> Result<FileSendResult, CoreError> {
        let net = self.state.net()?;
        let mut req = SendFileRequest::from_path(file_path)?;
        req.chunk_size = self.state.config.file_policy.chunk_size;
        let state = Arc::clone(&self.state);
        let res = net
            .send_file_to_peer(target_device_id, req, move |prog| {
                state.emit(CoreEvent::FileTransferProgress(prog));
            })
            .await?;
        Ok(res)
    }

    /// Direct synchronous-await file send to an explicit `SocketAddr` (manual IP / CLI oneshot).
    pub async fn send_file_now_to_addr(
        &self,
        addr: SocketAddr,
        file_path: PathBuf,
    ) -> Result<FileSendResult, CoreError> {
        let net = self.state.net()?;
        let mut req = SendFileRequest::from_path(file_path)?;
        req.chunk_size = self.state.config.file_policy.chunk_size;
        let state = Arc::clone(&self.state);
        let res = net
            .send_file(addr, None, req, move |prog| {
                state.emit(CoreEvent::FileTransferProgress(prog));
            })
            .await?;
        Ok(res)
    }

    /// Pauses an active or queued transfer using a cooperative stop token, preserving any
    /// already-verified `.part` chunks and `chunk_bitmap` in SQLite for lossless resume.
    pub async fn pause_transfer(&self, transfer_id: String) -> Result<bool, CoreError> {
        let Some(rec) = self
            .state
            .storage
            .get_file_transfer(transfer_id.clone())
            .await?
        else {
            return Ok(false);
        };
        if rec.state.is_ended() || rec.state == TransferState::PendingManual {
            return Ok(false);
        }
        self.state.remove_authorized_pull(&transfer_id);
        let signaled = self.state.request_transfer_pause(&transfer_id);
        let updated = self
            .state
            .storage
            .update_transfer_state(
                transfer_id,
                TransferState::Paused,
                None,
                now_unix_ms() as i64,
            )
            .await?;
        Ok(updated || signaled)
    }

    /// Resumes a paused/failed transfer (or triggers on-demand pull for a `pending_manual` card).
    /// - For outbound (`Send`) records: re-enqueues onto the streaming send worker reusing the
    ///   original `transfer_id` and `msg_id` (receiver resumes from `.part` + `chunk_bitmap`).
    /// - For inbound (`Recv`) records: authorizes the receive path locally and sends
    ///   `ControlFrame::FilePullRequest` to the sender to re-stream from the breakpoint.
    pub async fn resume_transfer(&self, transfer_id: String) -> Result<bool, CoreError> {
        let Some(rec) = self
            .state
            .storage
            .get_file_transfer(transfer_id.clone())
            .await?
        else {
            return Ok(false);
        };
        match rec.state {
            TransferState::Paused | TransferState::Failed | TransferState::PendingManual => {}
            _ => return Ok(false),
        }

        match rec.direction {
            TransferDirection::Send => {
                let source_path = PathBuf::from(&rec.local_path);
                let file_len = match tokio::fs::metadata(&source_path).await {
                    Ok(meta) if meta.is_file() => meta.len(),
                    _ => {
                        return Err(CoreError::InvalidArgument(
                            "原文件已移动或删除，无法继续发送".to_string(),
                        ));
                    }
                };
                let target_did = hex_to_id(&rec.peer_did)
                    .map_err(|_| CoreError::InvalidArgument("无效的接收端设备标识".to_string()))?;
                if let Ok(mut set) = self.state.canceled_transfers.lock() {
                    set.remove(&transfer_id);
                }
                self.state
                    .storage
                    .update_transfer_state(
                        transfer_id.clone(),
                        TransferState::Queued,
                        None,
                        now_unix_ms() as i64,
                    )
                    .await?;
                let job = QueuedSendJob {
                    transfer_id: rec.transfer_id,
                    msg_id: rec.msg_id,
                    target_device_id: target_did,
                    source_path,
                    file_name: rec.file_name,
                    rel_path: rec.rel_path,
                    total_size: file_len,
                    chunk_size: rec.chunk_size.clamp(1, lm_proto::MAX_CHUNK_SIZE),
                    mime_type: "application/octet-stream".to_string(),
                    is_cas_media: false,
                };
                self.state
                    .send_queue_tx
                    .send(job)
                    .await
                    .map_err(|_| CoreError::ShuttingDown)?;
                Ok(true)
            }
            TransferDirection::Recv => {
                self.request_incoming_file(transfer_id, None).await?;
                Ok(true)
            }
        }
    }

    /// Cancels a queued or active transfer (signaling any active stop token to delete `.part`,
    /// including all concurrent `group_fanout:<transfer_id>:<target_did>` child streams).
    pub async fn cancel_transfer(&self, transfer_id: String) -> Result<bool, CoreError> {
        self.state.remove_authorized_pull(&transfer_id);
        let rec_opt = self
            .state
            .storage
            .get_file_transfer(transfer_id.clone())
            .await?;
        if rec_opt
            .as_ref()
            .is_some_and(|r| r.direction == TransferDirection::Send && !r.state.is_ended())
        {
            let mut set = match self.state.canceled_transfers.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            set.insert(transfer_id.clone());
        }
        // Record cancellation flag BEFORE signaling active tokens so no semaphore-waiting
        // group fan-out worker can slip through between signal and DB state update.
        let signaled = self.state.request_transfer_cancel(&transfer_id);
        let updated = self
            .state
            .storage
            .update_transfer_state(
                transfer_id,
                TransferState::Canceled,
                None,
                now_unix_ms() as i64,
            )
            .await?;
        Ok(updated || signaled)
    }

    /// Deletes a single ended (`done`, `failed`, or `canceled`) transfer history record.
    ///
    /// Rejects active transfers and never deletes real files on disk.
    pub async fn delete_transfer_record(&self, transfer_id: String) -> Result<bool, CoreError> {
        let Some(rec) = self
            .state
            .storage
            .get_file_transfer(transfer_id.clone())
            .await?
        else {
            return Ok(false);
        };
        if !rec.state.is_ended() {
            return Err(CoreError::InvalidArgument(
                "进行中的传输任务不可删除，请先取消或等待完成".to_string(),
            ));
        }
        Ok(self
            .state
            .storage
            .delete_ended_file_transfer(transfer_id)
            .await?)
    }

    /// Bulk-clears ended transfer history records according to `scope`.
    ///
    /// Always skips in-progress transfers and never deletes real files on disk.
    pub async fn clear_transfer_records(
        &self,
        scope: TransferCleanupScope,
    ) -> Result<usize, CoreError> {
        Ok(self
            .state
            .storage
            .clear_ended_file_transfers(scope.target_states())
            .await?)
    }

    /// Approves an incoming large file (`pending_manual`, e.g., Android `>20MB` card).
    ///
    /// - If the initial Stream `0x02` is still waiting in `pending_transfers`, accepts it inline.
    /// - Otherwise (initial stream already closed, or resuming a `Paused`/`Failed` receive),
    ///   authorizes the destination path locally and sends `ControlFrame::FilePullRequest` to the
    ///   original sender to re-stream reusing `transfer_id` (supporting `.part` chunk resume).
    pub async fn request_incoming_file(
        &self,
        transfer_id: String,
        custom_save_dir: Option<PathBuf>,
    ) -> Result<(), CoreError> {
        let target = match custom_save_dir {
            Some(dir) => IncomingSaveTarget::Dir(dir),
            None => IncomingSaveTarget::Default,
        };
        self.request_incoming_file_inner(transfer_id, target).await
    }

    /// Approves an incoming large file (`pending_manual`), accepting an in-memory pending stream
    /// inline when available or falling back to multi-source `ControlFrame::FilePullRequest` with
    /// an exact destination file path (e.g., Desktop "Save As...").
    pub async fn accept_or_pull_incoming_file(
        &self,
        transfer_id: String,
        custom_save_path: Option<PathBuf>,
    ) -> Result<(), CoreError> {
        let target = match custom_save_path {
            Some(path) => IncomingSaveTarget::FilePath(path),
            None => IncomingSaveTarget::Default,
        };
        self.request_incoming_file_inner(transfer_id, target).await
    }

    async fn request_incoming_file_inner(
        &self,
        transfer_id: String,
        custom_save_target: IncomingSaveTarget,
    ) -> Result<(), CoreError> {
        request_incoming_file_with_state(&self.state, transfer_id, custom_save_target).await
    }

    /// Approves an incoming large file waiting in `pending_manual` (desktop `[Accept]` or `[Save As...]`).
    pub async fn accept_pending_transfer(
        &self,
        transfer_id: String,
        custom_save_path: Option<PathBuf>,
    ) -> Result<(), CoreError> {
        let entry = {
            let mut guard = match self.state.pending_transfers.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.remove(&transfer_id)
        };
        let Some(entry) = entry else {
            return Err(CoreError::TransferNotFound(transfer_id));
        };
        let _ = entry.decision_tx.send(FileOfferDecision::Accept {
            custom_final_path: custom_save_path,
        });
        if !is_system_transfer_msg_id(&entry.msg_id) {
            let now_ms = now_unix_ms();
            let local_did = self.state.local_device_id();
            self.state
                .record_transfer_claimed(&entry.transfer_id, local_did, false, now_ms);
            let st_claim = Arc::clone(&self.state);
            let claim = FileTransferClaimSync {
                transfer_id: entry.transfer_id,
                claimed_by_device_id: local_did,
                completed: false,
                blake3_hash: None,
                updated_at_ms: now_ms,
            };
            tokio::spawn(async move {
                push_file_transfer_claim_to_own_devices(st_claim, claim).await;
            });
        }
        Ok(())
    }

    /// Declines an incoming large file waiting in `pending_manual` (desktop `[Decline]`).
    pub async fn reject_pending_transfer(&self, transfer_id: String) -> Result<(), CoreError> {
        let entry = {
            let mut guard = match self.state.pending_transfers.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.remove(&transfer_id)
        };
        let Some(entry) = entry else {
            return Err(CoreError::TransferNotFound(transfer_id));
        };
        let _ = self
            .state
            .storage
            .update_transfer_state(
                transfer_id,
                TransferState::Canceled,
                None,
                now_unix_ms() as i64,
            )
            .await;
        let _ = entry.decision_tx.send(FileOfferDecision::Reject {
            reason: FileRejectReason::UserDeclined,
            detail: "declined by user".to_string(),
        });
        Ok(())
    }
}

pub(crate) struct SendStopGuard {
    state: Arc<SharedCoreState>,
    transfer_id: String,
    token: lm_net::TransferStopToken,
}

impl SendStopGuard {
    pub(crate) fn new(
        state: Arc<SharedCoreState>,
        transfer_id: String,
        token: lm_net::TransferStopToken,
    ) -> Self {
        Self {
            state,
            transfer_id,
            token,
        }
    }
}

impl Drop for SendStopGuard {
    fn drop(&mut self) {
        self.state
            .unregister_transfer_stop(&self.transfer_id, &self.token);
    }
}

pub(crate) async fn run_outbound_send_job(
    state: &Arc<SharedCoreState>,
    job: QueuedSendJob,
    respect_queue_state: bool,
) {
    run_outbound_send_job_with_token(state, job, respect_queue_state, None).await;
}

pub(crate) async fn run_outbound_send_job_with_token(
    state: &Arc<SharedCoreState>,
    job: QueuedSendJob,
    respect_queue_state: bool,
    pre_registered_token: Option<lm_net::TransferStopToken>,
) {
    let is_canceled = state
        .canceled_transfers
        .lock()
        .map(|mut set| set.remove(&job.transfer_id))
        .unwrap_or(false);
    if is_canceled {
        return;
    }

    if respect_queue_state
        && let Ok(Some(rec)) = state
            .storage
            .get_file_transfer(job.transfer_id.clone())
            .await
        && matches!(
            rec.state,
            TransferState::Paused | TransferState::Canceled | TransferState::Done
        )
    {
        return;
    }

    let (stop_token, _owned_guard) = match pre_registered_token {
        Some(tok) => (tok, None),
        None => {
            let Some(tok) = state.try_register_transfer_stop(job.transfer_id.clone()) else {
                debug!(
                    transfer_id = %job.transfer_id,
                    "skipping outbound send job because transfer_id is already active"
                );
                return;
            };
            let guard = SendStopGuard::new(Arc::clone(state), job.transfer_id.clone(), tok.clone());
            (tok, Some(guard))
        }
    };

    let now_ms = now_unix_ms() as i64;
    let _ = state
        .storage
        .update_transfer_state(
            job.transfer_id.clone(),
            TransferState::Transferring,
            None,
            now_ms,
        )
        .await;

    let Ok(net) = state.net() else {
        return;
    };

    let req = SendFileRequest {
        source_path: job.source_path.clone(),
        transfer_id: job.transfer_id.clone(),
        msg_id: job.msg_id.clone(),
        file_id: job.transfer_id.clone(),
        file_name: job.file_name.clone(),
        rel_path: job.rel_path.clone(),
        chunk_size: job.chunk_size,
        is_cas_media: job.is_cas_media,
        mime_type: job.mime_type.clone(),
    };

    let st_prog = Arc::clone(state);
    match net
        .send_file_to_peer_with_stop(
            job.target_device_id,
            req,
            Some(stop_token.clone()),
            move |prog| {
                st_prog.emit(CoreEvent::FileTransferProgress(prog));
            },
        )
        .await
    {
        Ok(res) => {
            let done_ts = now_unix_ms() as i64;
            let hash_hex = id_to_hex(&res.blake3_file_hash);
            let mut completed_conv_id: Option<String> = None;
            if let Ok(Some(mut ft)) = state
                .storage
                .get_file_transfer(job.transfer_id.clone())
                .await
            {
                ft.state = TransferState::Done;
                ft.updated_at = done_ts;
                ft.has_remote_copy = true;
                if ft.blake3_hash.is_none() {
                    ft.blake3_hash = Some(hash_hex);
                }
                if ft.total_size == 0 && res.total_size > 0 {
                    ft.total_size = res.total_size;
                }
                let _ = state.storage.upsert_file_transfer(ft.clone()).await;
                if let Ok(Some(msg)) = state.storage.get_message(ft.msg_id.clone()).await {
                    completed_conv_id = Some(msg.conv_id.clone());
                    if !is_system_transfer_msg_id(&ft.msg_id) {
                        let st_meta = Arc::clone(state);
                        tokio::spawn(async move {
                            if let Some(item) =
                                build_file_transfer_meta_item(&st_meta, &msg, &ft, None).await
                            {
                                push_file_transfer_meta_to_own_devices(st_meta, vec![item]).await;
                            }
                        });
                    }
                }
            } else {
                let _ = state
                    .storage
                    .update_transfer_state(
                        job.transfer_id.clone(),
                        TransferState::Done,
                        None,
                        done_ts,
                    )
                    .await;
                let _ = state
                    .storage
                    .mark_transfer_has_remote_copy(job.transfer_id.clone(), done_ts)
                    .await;
                completed_conv_id = state
                    .storage
                    .get_message(job.msg_id.clone())
                    .await
                    .ok()
                    .flatten()
                    .map(|m| m.conv_id);
            }
            let _ = state
                .storage
                .update_message_status(job.msg_id.clone(), MessageStatus::Delivered)
                .await;
            state.emit(CoreEvent::FileTransferCompleted {
                transfer_id: job.transfer_id,
                conv_id: completed_conv_id,
                msg_id: Some(job.msg_id),
                direction: TransferDirection::Send,
                file_name: res.file_name,
                rel_path: job.rel_path,
                total_size: res.total_size,
                local_path: job.source_path,
                instant_matched: res.instant_matched,
            });
        }
        Err(NetError::TransferPaused { .. }) => {
            // Only transition Transferring -> Paused so we never clobber a concurrent Queued resume.
            if let Ok(Some(cur)) = state
                .storage
                .get_file_transfer(job.transfer_id.clone())
                .await
                && cur.state == TransferState::Transferring
            {
                let _ = state
                    .storage
                    .update_transfer_state(
                        job.transfer_id.clone(),
                        TransferState::Paused,
                        None,
                        now_unix_ms() as i64,
                    )
                    .await;
            }
        }
        Err(NetError::TransferCanceled { .. }) => {
            let current_state = state
                .storage
                .get_file_transfer(job.transfer_id.clone())
                .await
                .ok()
                .flatten()
                .map(|r| r.state);
            if current_state != Some(TransferState::Done) {
                let _ = state
                    .storage
                    .update_transfer_state(
                        job.transfer_id.clone(),
                        TransferState::Canceled,
                        None,
                        now_unix_ms() as i64,
                    )
                    .await;
            }
        }
        Err(NetError::TransferRejected { reason, detail }) => {
            let _ = state
                .storage
                .update_transfer_state(
                    job.transfer_id.clone(),
                    TransferState::Failed,
                    None,
                    now_unix_ms() as i64,
                )
                .await;
            state.emit(CoreEvent::FileTransferRejected {
                transfer_id: Some(job.transfer_id),
                peer_device_id: job.target_device_id,
                file_name: job.file_name,
                reason,
                detail,
            });
        }
        Err(err) => {
            if stop_token.kind() == lm_net::TransferAbortKind::Pause {
                if let Ok(Some(cur)) = state
                    .storage
                    .get_file_transfer(job.transfer_id.clone())
                    .await
                    && cur.state == TransferState::Transferring
                {
                    let _ = state
                        .storage
                        .update_transfer_state(
                            job.transfer_id.clone(),
                            TransferState::Paused,
                            None,
                            now_unix_ms() as i64,
                        )
                        .await;
                }
                return;
            }
            if stop_token.kind() == lm_net::TransferAbortKind::Cancel {
                let current_state = state
                    .storage
                    .get_file_transfer(job.transfer_id.clone())
                    .await
                    .ok()
                    .flatten()
                    .map(|r| r.state);
                if current_state != Some(TransferState::Done) {
                    let _ = state
                        .storage
                        .update_transfer_state(
                            job.transfer_id.clone(),
                            TransferState::Canceled,
                            None,
                            now_unix_ms() as i64,
                        )
                        .await;
                }
                return;
            }
            let current_state = state
                .storage
                .get_file_transfer(job.transfer_id.clone())
                .await
                .ok()
                .flatten()
                .map(|r| r.state);
            if matches!(
                current_state,
                Some(TransferState::Paused | TransferState::Canceled)
            ) {
                return;
            }
            let _ = state
                .storage
                .update_transfer_state(
                    job.transfer_id.clone(),
                    TransferState::Failed,
                    None,
                    now_unix_ms() as i64,
                )
                .await;
            state.emit(CoreEvent::FileTransferFailed {
                transfer_id: Some(job.transfer_id),
                peer_device_id: job.target_device_id,
                reason: err.to_string(),
            });
        }
    }
}

pub(super) enum IncomingSaveTarget {
    Default,
    Dir(PathBuf),
    FilePath(PathBuf),
}

pub(super) fn resolve_incoming_save_path(
    target: &IncomingSaveTarget,
    file_name: &str,
) -> Option<PathBuf> {
    match target {
        IncomingSaveTarget::Default => None,
        IncomingSaveTarget::Dir(dir) => (!dir.as_os_str().is_empty())
            .then(|| dir.join(lm_storage::sanitize_sender_name(file_name))),
        IncomingSaveTarget::FilePath(path) => (!path.as_os_str().is_empty()).then(|| path.clone()),
    }
}

pub(super) async fn rollback_failed_file_pull(
    state: &Arc<SharedCoreState>,
    transfer_id: &str,
    prev_record: &FileTransferRecord,
) {
    state.remove_authorized_pull(transfer_id);
    if let Ok(Some(cur)) = state
        .storage
        .get_file_transfer(transfer_id.to_string())
        .await
        && cur.state == TransferState::Queued
    {
        if prev_record.state == TransferState::Done {
            let mut restored = prev_record.clone();
            restored.updated_at = now_unix_ms() as i64;
            let _ = state.storage.upsert_file_transfer(restored).await;
        } else {
            let _ = state
                .storage
                .update_transfer_state(
                    transfer_id.to_string(),
                    prev_record.state,
                    None,
                    now_unix_ms() as i64,
                )
                .await;
        }
    }
}

pub(crate) async fn request_incoming_file_auto(
    state: &Arc<SharedCoreState>,
    transfer_id: String,
) -> Result<(), CoreError> {
    request_incoming_file_with_state(state, transfer_id, IncomingSaveTarget::Default).await
}

pub(super) async fn request_incoming_file_with_state(
    state: &Arc<SharedCoreState>,
    transfer_id: String,
    custom_save_target: IncomingSaveTarget,
) -> Result<(), CoreError> {
    // 1. Fast path: initial Stream 0x02 is still open awaiting manual confirmation.
    let pending_entry = {
        let mut guard = match state.pending_transfers.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.remove(&transfer_id)
    };
    if let Some(entry) = pending_entry {
        let custom_path = resolve_incoming_save_path(&custom_save_target, &entry.file_name);
        let _ = entry.decision_tx.send(FileOfferDecision::Accept {
            custom_final_path: custom_path,
        });
        if !is_system_transfer_msg_id(&entry.msg_id) {
            let now_ms = now_unix_ms();
            let local_did = state.local_device_id();
            state.record_transfer_claimed(&entry.transfer_id, local_did, false, now_ms);
            let st_claim = Arc::clone(state);
            let claim = FileTransferClaimSync {
                transfer_id: entry.transfer_id,
                claimed_by_device_id: local_did,
                completed: false,
                blake3_hash: None,
                updated_at_ms: now_ms,
            };
            tokio::spawn(async move {
                push_file_transfer_claim_to_own_devices(st_claim, claim).await;
            });
        }
        return Ok(());
    }

    // 2. On-demand pull path: look up persisted transfer metadata and request sender re-stream.
    let Some(rec) = state.storage.get_file_transfer(transfer_id.clone()).await? else {
        return Err(CoreError::TransferNotFound(transfer_id));
    };
    if rec.direction != TransferDirection::Recv {
        return Err(CoreError::InvalidArgument(
            "仅支持拉取接收方向的文件记录".to_string(),
        ));
    }
    let is_redownload = rec.state == TransferState::Done;
    if is_redownload {
        let exists_on_disk = !rec.local_path.trim().is_empty()
            && tokio::fs::metadata(&rec.local_path)
                .await
                .is_ok_and(|m| m.is_file());
        if exists_on_disk {
            return Ok(());
        }
    }
    if rec.state == TransferState::Canceled {
        return Err(CoreError::InvalidArgument("该传输已取消".to_string()));
    }
    if state.is_transfer_active(&transfer_id) {
        return Ok(());
    }

    let net = state.net()?;
    let local_did = state.local_device_id();
    let online_routes: HashSet<DeviceId> = net
        .routes()
        .into_iter()
        .filter(|r| {
            r.device_id != local_did
                && !state.is_user_blocked(&r.user_id)
                && !state.is_device_revoked_for_user(&r.user_id, &r.device_id)
        })
        .map(|r| r.device_id)
        .collect();

    // Ordered multi-source candidate list (deduplicated, excluding local device):
    // 1. Original sender device (`messages.sender_did`) if it is another online own device.
    // 2. Own other online device marked `completed == true` in `claimed_transfers`.
    // 3. Remaining own other online devices (Primary > others, Desktop > Android, Direct > Relayed).
    // 4. Persisted `file_transfers.peer_did` if online.
    // 5. External original `messages.sender_did` if online.
    let msg_opt = if !rec.msg_id.trim().is_empty() {
        state
            .storage
            .get_message(rec.msg_id.clone())
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    let msg_sender_did = msg_opt
        .as_ref()
        .and_then(|m| hex_to_id(&m.sender_did).ok())
        .filter(|did| *did != local_did);
    let own_online = state.own_other_online_devices();
    let own_online_set: HashSet<DeviceId> = own_online.iter().copied().collect();
    let completed_claim_did = state.completed_claim_device(&transfer_id);

    let mut candidates = Vec::new();
    let mut push_candidate = |did: DeviceId| {
        if did != local_did && online_routes.contains(&did) && !candidates.contains(&did) {
            candidates.push(did);
        }
    };
    if let Some(sender_did) = msg_sender_did
        && own_online_set.contains(&sender_did)
    {
        push_candidate(sender_did);
    }
    if let Some(claim_did) = completed_claim_did
        && own_online_set.contains(&claim_did)
    {
        push_candidate(claim_did);
    }
    for did in &own_online {
        push_candidate(*did);
    }
    if let Ok(rec_peer_did) = hex_to_id(&rec.peer_did) {
        push_candidate(rec_peer_did);
    }
    if let Some(sender_did) = msg_sender_did {
        push_candidate(sender_did);
    }

    if candidates.is_empty() {
        return Err(CoreError::InvalidArgument(
            "暂无在线的可用文件来源设备（己方已收设备与原发送方均不在线）".to_string(),
        ));
    }
    let origin_online = msg_sender_did.is_some_and(|d| online_routes.contains(&d));

    let has_partial_progress =
        !is_redownload && (!rec.chunk_bitmap.is_empty() || rec.transferred > 0);
    let custom_save_path = if !has_partial_progress {
        resolve_incoming_save_path(&custom_save_target, &rec.file_name)
    } else {
        None
    };

    let expected_size = (rec.total_size > 0).then_some(rec.total_size);
    let expected_blake3 = rec.blake3_hash.clone();
    let prev_record = rec.clone();
    if is_redownload {
        let mut reset_rec = rec.clone();
        reset_rec.chunk_bitmap = Vec::new();
        reset_rec.transferred = 0;
        reset_rec.state = TransferState::Queued;
        reset_rec.updated_at = now_unix_ms() as i64;
        let _ = state.storage.upsert_file_transfer(reset_rec).await;
    } else {
        let _ = state
            .storage
            .update_transfer_state(
                transfer_id.clone(),
                TransferState::Queued,
                None,
                now_unix_ms() as i64,
            )
            .await;
    }

    let mut err_tracker = PullErrorTracker::new(origin_online);
    for candidate_did in candidates {
        let is_origin = msg_sender_did == Some(candidate_did);
        let is_own_sibling = own_online_set.contains(&candidate_did);
        // Authorize incoming Stream 0x02 offer BEFORE sending FilePullRequest to avoid races,
        // pinning expected size and BLAKE3 digest to block bait-and-switch responses.
        state.register_authorized_pull_expected(
            transfer_id.clone(),
            candidate_did,
            custom_save_path.clone(),
            expected_size,
            expected_blake3.clone(),
        );

        let req = FilePullRequest {
            transfer_id: transfer_id.clone(),
        };
        let reply = tokio::time::timeout(
            Duration::from_secs(5),
            net.send_control_frame_to_peer_if_capable(
                candidate_did,
                CAP_ON_DEMAND_FILE_PULL,
                ControlFrame::FilePullRequest(req),
                true,
            ),
        )
        .await;

        match reply {
            Ok(Ok(Some(ControlFrame::FilePullResponse(FilePullResponse::Accepted { .. })))) => {
                if !is_system_transfer_msg_id(&rec.msg_id) {
                    let now_ms = now_unix_ms();
                    state.record_transfer_claimed(&transfer_id, local_did, false, now_ms);
                    let claim_hash = expected_blake3.as_deref().and_then(|h| hex_to_id(h).ok());
                    let st_claim = Arc::clone(state);
                    let claim = FileTransferClaimSync {
                        transfer_id,
                        claimed_by_device_id: local_did,
                        completed: false,
                        blake3_hash: claim_hash,
                        updated_at_ms: now_ms,
                    };
                    tokio::spawn(async move {
                        push_file_transfer_claim_to_own_devices(st_claim, claim).await;
                    });
                }
                return Ok(());
            }
            Ok(Ok(Some(ControlFrame::FilePullResponse(FilePullResponse::Rejected {
                reason,
                ..
            })))) => {
                state.remove_authorized_pull(&transfer_id);
                err_tracker.record_rejection(reason, is_origin, is_own_sibling);
            }
            Ok(Ok(None)) => {
                state.remove_authorized_pull(&transfer_id);
                err_tracker.record_error(
                    3,
                    "对方当前版本暂不支持按需拉取，请让发送端重新发送".to_string(),
                );
            }
            Ok(Ok(other)) => {
                state.remove_authorized_pull(&transfer_id);
                err_tracker.record_error(3, format!("来源设备返回异常响应：{other:?}"));
            }
            Ok(Err(err)) => {
                state.remove_authorized_pull(&transfer_id);
                err_tracker.record_error(3, format!("连接来源设备失败：{err}"));
            }
            Err(_) => {
                state.remove_authorized_pull(&transfer_id);
                err_tracker.record_error(3, "请求来源设备超时（5 秒）".to_string());
            }
        }
    }

    rollback_failed_file_pull(state, &transfer_id, &prev_record).await;
    Err(CoreError::InvalidArgument(err_tracker.into_message()))
}

const INCOMPLETE_SIBLING_ERR: &str = "该设备尚未接收完成该文件";
const MISSING_RECORD_ERR: &str = "发送端未找到该文件传输记录";

#[derive(Debug)]
pub(crate) struct PullErrorTracker {
    origin_online: bool,
    saw_incomplete_own_sibling: bool,
    best: Option<(u8, String)>,
}

impl PullErrorTracker {
    pub(crate) fn new(origin_online: bool) -> Self {
        Self {
            origin_online,
            saw_incomplete_own_sibling: false,
            best: None,
        }
    }

    pub(crate) fn record_rejection(
        &mut self,
        reason: String,
        is_origin: bool,
        is_own_sibling: bool,
    ) {
        if reason == INCOMPLETE_SIBLING_ERR {
            if is_own_sibling {
                self.saw_incomplete_own_sibling = true;
            }
            self.record_error(1, reason);
        } else if reason == MISSING_RECORD_ERR {
            let prio = if is_origin { 3 } else { 2 };
            self.record_error(prio, reason);
        } else {
            self.record_error(4, reason);
        }
    }

    pub(crate) fn record_error(&mut self, priority: u8, message: String) {
        match &self.best {
            Some((cur_prio, _)) if *cur_prio >= priority => {}
            _ => self.best = Some((priority, message)),
        }
    }

    pub(crate) fn into_message(self) -> String {
        if self.saw_incomplete_own_sibling
            && !self.origin_online
            && self.best.as_ref().is_none_or(|(prio, _)| *prio <= 2)
        {
            return "原发送设备不在线，且其他在线设备尚未下载该文件".to_string();
        }
        self.best.map(|(_, msg)| msg).unwrap_or_else(|| {
            "暂无在线的可用文件来源设备（己方已收设备与原发送方均不在线）".to_string()
        })
    }
}

pub(crate) async fn finalize_local_only_self_transfer(
    state: &Arc<SharedCoreState>,
    ft_record: FileTransferRecord,
    hashed_size: u64,
    blake3_bytes: lm_proto::HashBytes,
    done_ts: i64,
) -> Option<FileTransferRecord> {
    let tid = ft_record.transfer_id.clone();
    let is_canceled_mem = state
        .canceled_transfers
        .lock()
        .map(|mut set| set.remove(&tid))
        .unwrap_or(false);
    let current = state
        .storage
        .get_file_transfer(tid.clone())
        .await
        .ok()
        .flatten();
    if is_canceled_mem
        || current
            .as_ref()
            .is_some_and(|r| r.state == TransferState::Canceled)
    {
        debug!(
            transfer_id = %tid,
            "skipping local self-transfer completion because task was canceled during hashing"
        );
        return None;
    }

    let mut updated = current.unwrap_or(ft_record);
    updated.total_size = hashed_size;
    updated.transferred = hashed_size;
    updated.blake3_hash = Some(id_to_hex(&blake3_bytes));
    updated.state = TransferState::Done;
    updated.updated_at = done_ts;
    if let Err(err) = state.storage.upsert_file_transfer(updated.clone()).await {
        warn!(%err, transfer_id = %tid, "failed marking local self-transfer Done");
        return None;
    }
    Some(updated)
}

/// Cancels non-ended transfers in `transfers`, drops pending Stream `0x02` offers and pull
/// authorizations, and removes any leftover `<local_path>.part` files for receive transfers.
async fn cancel_and_cleanup_transfers(state: &SharedCoreState, transfers: Vec<FileTransferRecord>) {
    for ft in transfers {
        if ft.state.is_ended() {
            continue;
        }
        state.remove_authorized_pull(&ft.transfer_id);
        let pending_opt = {
            let mut guard = match state.pending_transfers.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.remove(&ft.transfer_id)
        };
        if let Some(entry) = pending_opt {
            let _ = entry.decision_tx.send(FileOfferDecision::Reject {
                reason: FileRejectReason::UserDeclined,
                detail: "associated message or conversation deleted".to_string(),
            });
        }
        if ft.direction == TransferDirection::Send {
            let mut set = match state.canceled_transfers.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            set.insert(ft.transfer_id.clone());
        }
        let _ = state.request_transfer_cancel(&ft.transfer_id);
        if ft.direction == TransferDirection::Recv && !ft.local_path.trim().is_empty() {
            let part_path = lm_storage::part_path_for(Path::new(&ft.local_path));
            if part_path.is_file() {
                let _ = std::fs::remove_file(&part_path);
            }
        }
    }
}

pub(crate) async fn cancel_and_cleanup_transfers_for_message(
    state: &SharedCoreState,
    msg_id: &str,
) {
    if let Ok(transfers) = state
        .storage
        .list_file_transfers_for_message(msg_id.to_string())
        .await
    {
        cancel_and_cleanup_transfers(state, transfers).await;
    }
}

pub(crate) async fn cancel_and_cleanup_transfers_for_conv(state: &SharedCoreState, conv_id: &str) {
    if let Ok(transfers) = state
        .storage
        .list_file_transfers_for_conversation(conv_id.to_string())
        .await
    {
        cancel_and_cleanup_transfers(state, transfers).await;
    }
}

pub(super) fn hash_file_blake3_sync(
    path: &Path,
) -> Result<(u64, lm_proto::HashBytes), std::io::Error> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total = total.saturating_add(n as u64);
    }
    Ok((total, *hasher.finalize().as_bytes()))
}

// ---------------------------------------------------------------------------
// Group File / Folder Read-Only Multi-Member Fan-Out
// ---------------------------------------------------------------------------

const GROUP_FANOUT_CONCURRENCY: usize = 4;

struct GroupFanoutItem {
    transfer_id: String,
    source_path: PathBuf,
    file_name: String,
    rel_path: String,
    total_size: u64,
    chunk_size: u32,
    blake3_bytes: lm_proto::HashBytes,
    created_at_ms: u64,
}

impl GroupFanoutItem {
    fn to_meta_item(
        &self,
        msg_id: &str,
        conv_id: &str,
        local_uid: UserId,
        local_did: DeviceId,
    ) -> FileTransferMetaItem {
        FileTransferMetaItem {
            transfer_id: self.transfer_id.clone(),
            msg_id: msg_id.to_string(),
            conv_id: conv_id.to_string(),
            sender_uid: local_uid,
            sender_did: local_did,
            origin_peer_did: local_did,
            file_name: self.file_name.clone(),
            rel_path: self.rel_path.clone(),
            total_size: self.total_size,
            chunk_size: self.chunk_size.clamp(1, lm_proto::MAX_CHUNK_SIZE),
            blake3_hash: Some(self.blake3_bytes),
            created_at_ms: self.created_at_ms,
        }
    }
}

/// Returns `(chat_targets, fanout_targets)`:
/// - `chat_targets`: all online devices for non-self, non-blocked group members (Stream `0x01`).
/// - `fanout_targets`: the single best online device per non-self, non-blocked group member (Stream `0x02`).
fn collect_group_online_targets(
    state: &Arc<SharedCoreState>,
    members: &[GroupMemberRecord],
) -> (Vec<DeviceId>, Vec<DeviceId>) {
    let local_uid = state.local_user_id();
    let mut chat_targets = Vec::new();
    let mut fanout_targets = Vec::new();
    let mut seen_chat = HashSet::new();

    for m in members {
        let Ok(member_uid) = hex_to_id(&m.user_id) else {
            continue;
        };
        if member_uid == local_uid || state.is_user_blocked(&member_uid) {
            continue;
        }
        let online_dids = state.online_devices_for_user(&member_uid);
        if let Some(&best_did) = online_dids.first() {
            fanout_targets.push(best_did);
        }
        for did in online_dids {
            if seen_chat.insert(did) {
                chat_targets.push(did);
            }
        }
    }
    (chat_targets, fanout_targets)
}

/// Sends the canonical group file/folder `ChatMessage` (Stream `0x01`) to all online group member
/// devices first (bounded timeout per device), then mirrors to own other online devices.
/// Returns `true` if at least one non-self member device acknowledged the message.
async fn push_group_file_chat_message(
    state: &Arc<SharedCoreState>,
    msg_rec: &MessageRecord,
    chat_targets: &[DeviceId],
) -> bool {
    let Ok(net) = state.net() else {
        return false;
    };
    let Some(wire) = state.record_to_wire_message_with_cas(msg_rec).await else {
        return false;
    };

    let mut join_set = tokio::task::JoinSet::new();
    for &did in chat_targets {
        let net_c = Arc::clone(&net);
        let wire_c = wire.clone();
        join_set.spawn(async move {
            tokio::time::timeout(Duration::from_secs(5), net_c.send_chat_to_peer(did, wire_c))
                .await
                .is_ok_and(|r| r.is_ok())
        });
    }
    let mut any_member_delivered = false;
    while let Some(res) = join_set.join_next().await {
        if matches!(res, Ok(true)) {
            any_member_delivered = true;
        }
    }

    for own_did in state.own_other_online_devices() {
        let net_c = Arc::clone(&net);
        let wire_c = wire.clone();
        tokio::spawn(async move {
            let _ = tokio::time::timeout(
                Duration::from_secs(5),
                net_c.send_chat_to_peer(own_did, wire_c),
            )
            .await;
        });
    }

    any_member_delivered
}

async fn finalize_empty_group_fanout(
    state: &Arc<SharedCoreState>,
    conv_id: &str,
    msg_id: &str,
    items: Vec<GroupFanoutItem>,
) {
    let local_uid = state.local_user_id();
    let local_did = state.local_device_id();
    let mut meta_items = Vec::with_capacity(items.len());
    for item in items {
        state.emit(CoreEvent::FileTransferCompleted {
            transfer_id: item.transfer_id.clone(),
            conv_id: Some(conv_id.to_string()),
            msg_id: Some(msg_id.to_string()),
            direction: TransferDirection::Send,
            file_name: item.file_name.clone(),
            rel_path: item.rel_path.clone(),
            total_size: item.total_size,
            local_path: item.source_path.clone(),
            instant_matched: false,
        });
        let meta = item.to_meta_item(msg_id, conv_id, local_uid, local_did);
        if meta.validate().is_ok() {
            meta_items.push(meta);
        }
    }
    if !meta_items.is_empty() {
        let st_meta = Arc::clone(state);
        tokio::spawn(async move {
            push_file_transfer_meta_to_own_devices(st_meta, meta_items).await;
        });
    }
}

fn spawn_group_fanout_task(
    state: Arc<SharedCoreState>,
    conv_id: String,
    msg_id: String,
    initial_chat_delivered: bool,
    fanout_targets: Vec<DeviceId>,
    items: Vec<GroupFanoutItem>,
) {
    tokio::spawn(async move {
        let Ok(net) = state.net() else {
            return;
        };
        let local_uid = state.local_user_id();
        let local_did = state.local_device_id();
        let sem = Arc::new(tokio::sync::Semaphore::new(GROUP_FANOUT_CONCURRENCY));
        let progress_map: Arc<Mutex<HashMap<(String, DeviceId), u64>>> =
            Arc::new(Mutex::new(HashMap::new()));

        let mut remaining_by_tid: HashMap<String, (usize, bool, bool)> = HashMap::new();
        let mut items_by_tid: HashMap<String, GroupFanoutItem> = HashMap::new();
        let mut join_set = tokio::task::JoinSet::new();

        for item in items {
            let is_canceled_mem = state
                .canceled_transfers
                .lock()
                .map(|set| set.contains(&item.transfer_id))
                .unwrap_or(false);
            let cur_state = state
                .storage
                .get_file_transfer(item.transfer_id.clone())
                .await
                .ok()
                .flatten()
                .map(|r| r.state);
            if is_canceled_mem || cur_state == Some(TransferState::Canceled) {
                continue;
            }
            let _ = state
                .storage
                .update_transfer_state(
                    item.transfer_id.clone(),
                    TransferState::Transferring,
                    None,
                    now_unix_ms() as i64,
                )
                .await;

            remaining_by_tid.insert(
                item.transfer_id.clone(),
                (fanout_targets.len(), false, false),
            );

            for &target_did in &fanout_targets {
                let st_task = Arc::clone(&state);
                let net_task = Arc::clone(&net);
                let sem_task = Arc::clone(&sem);
                let prog_map = Arc::clone(&progress_map);
                let tid = item.transfer_id.clone();
                let msg_id_c = msg_id.clone();
                let source_path = item.source_path.clone();
                let file_name = item.file_name.clone();
                let rel_path = item.rel_path.clone();
                let chunk_size = item.chunk_size;

                join_set.spawn(async move {
                    let Ok(_permit) = sem_task.acquire_owned().await else {
                        return (tid, false, false);
                    };
                    let canceled_now = st_task
                        .canceled_transfers
                        .lock()
                        .map(|set| set.contains(&tid))
                        .unwrap_or(false);
                    if canceled_now {
                        return (tid, false, false);
                    }
                    let stop_key = format!("group_fanout:{tid}:{}", id_to_hex(&target_did));
                    let Some(stop_token) = st_task.try_register_transfer_stop(stop_key.clone())
                    else {
                        return (tid, false, false);
                    };
                    let _guard =
                        SendStopGuard::new(Arc::clone(&st_task), stop_key, stop_token.clone());
                    // Double-check after token registration to close the cancel_transfer race window.
                    let canceled_after_reg = st_task
                        .canceled_transfers
                        .lock()
                        .map(|set| set.contains(&tid))
                        .unwrap_or(false);
                    if canceled_after_reg {
                        return (tid, false, false);
                    }
                    let send_req = SendFileRequest {
                        source_path,
                        transfer_id: tid.clone(),
                        msg_id: msg_id_c,
                        file_id: tid.clone(),
                        file_name,
                        rel_path,
                        chunk_size,
                        is_cas_media: false,
                        mime_type: "application/octet-stream".to_string(),
                    };
                    let st_prog = Arc::clone(&st_task);
                    let tid_prog = tid.clone();
                    match net_task
                        .send_file_to_peer_with_stop(
                            target_did,
                            send_req,
                            Some(stop_token),
                            move |prog| {
                                let should_emit = match prog_map.lock() {
                                    Ok(mut map) => {
                                        let prev_max = map
                                            .iter()
                                            .filter(|((t, _), _)| t == &tid_prog)
                                            .map(|(_, &b)| b)
                                            .max()
                                            .unwrap_or(0);
                                        map.insert(
                                            (tid_prog.clone(), target_did),
                                            prog.transferred_bytes,
                                        );
                                        prog.transferred_bytes >= prev_max
                                    }
                                    Err(_) => true,
                                };
                                if should_emit {
                                    st_prog.emit(CoreEvent::FileTransferProgress(prog));
                                }
                            },
                        )
                        .await
                    {
                        Ok(res) => (tid, true, res.instant_matched),
                        Err(err) => {
                            debug!(
                                transfer_id = %tid,
                                target_did = %id_to_hex(&target_did),
                                %err,
                                "group fan-out Stream 0x02 to member failed"
                            );
                            (tid, false, false)
                        }
                    }
                });
            }

            items_by_tid.insert(item.transfer_id.clone(), item);
        }

        let mut any_stream_ok = false;
        let mut meta_items = Vec::new();
        while let Some(joined) = join_set.join_next().await {
            let Ok((tid, ok, instant_matched)) = joined else {
                continue;
            };
            if ok {
                any_stream_ok = true;
            }
            let finished = if let Some(entry) = remaining_by_tid.get_mut(&tid) {
                entry.0 = entry.0.saturating_sub(1);
                entry.1 |= ok;
                entry.2 |= instant_matched;
                if entry.0 == 0 {
                    Some((entry.1, entry.2))
                } else {
                    None
                }
            } else {
                None
            };
            if let Some((item_any_ok, item_instant)) = finished
                && let Some(item) = items_by_tid.remove(&tid)
            {
                let canceled_mem = state
                    .canceled_transfers
                    .lock()
                    .map(|mut set| set.remove(&item.transfer_id))
                    .unwrap_or(false);
                let existing = state
                    .storage
                    .get_file_transfer(item.transfer_id.clone())
                    .await
                    .ok()
                    .flatten();
                if canceled_mem
                    || existing
                        .as_ref()
                        .is_some_and(|r| r.state == TransferState::Canceled)
                {
                    continue;
                }
                let done_ts = now_unix_ms() as i64;
                if let Some(mut ft) = existing {
                    ft.state = TransferState::Done;
                    ft.transferred = item.total_size;
                    ft.updated_at = done_ts;
                    ft.has_remote_copy |= item_any_ok;
                    if ft.blake3_hash.is_none() {
                        ft.blake3_hash = Some(id_to_hex(&item.blake3_bytes));
                    }
                    let _ = state.storage.upsert_file_transfer(ft).await;
                }
                state.emit(CoreEvent::FileTransferCompleted {
                    transfer_id: item.transfer_id.clone(),
                    conv_id: Some(conv_id.clone()),
                    msg_id: Some(msg_id.clone()),
                    direction: TransferDirection::Send,
                    file_name: item.file_name.clone(),
                    rel_path: item.rel_path.clone(),
                    total_size: item.total_size,
                    local_path: item.source_path.clone(),
                    instant_matched: item_instant,
                });
                let meta = item.to_meta_item(&msg_id, &conv_id, local_uid, local_did);
                if meta.validate().is_ok() {
                    meta_items.push(meta);
                }
            }
        }

        if any_stream_ok || initial_chat_delivered {
            let _ = state
                .storage
                .update_message_status(msg_id.clone(), MessageStatus::Delivered)
                .await;
            state.emit(CoreEvent::MessageStatusUpdated {
                msg_id,
                conv_id,
                status: MessageStatus::Delivered,
            });
        }

        if !meta_items.is_empty() {
            push_file_transfer_meta_to_own_devices(state, meta_items).await;
        }
    });
}

// ---------------------------------------------------------------------------
// Recursive Folder Collector
// ---------------------------------------------------------------------------

pub(super) struct CollectedFolderEntry {
    abs_path: PathBuf,
    file_name: String,
    rel_path: String,
    size: u64,
}

pub(super) fn collect_folder_entries(
    folder_path: &Path,
) -> Result<(String, Vec<CollectedFolderEntry>), CoreError> {
    let meta = std::fs::metadata(folder_path)?;
    if !meta.is_dir() {
        return Err(CoreError::InvalidArgument(format!(
            "path is not a directory: {}",
            folder_path.display()
        )));
    }
    let root_name = folder_path
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Folder")
        .to_string();

    let mut out = Vec::new();
    walk_dir_recursive(folder_path, &root_name, &mut out)?;
    out.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok((root_name, out))
}

pub(super) fn walk_dir_recursive(
    dir: &Path,
    rel_prefix: &str,
    out: &mut Vec<CollectedFolderEntry>,
) -> Result<(), CoreError> {
    let mut entries: Vec<std::fs::DirEntry> =
        std::fs::read_dir(dir)?.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            // Never follow symlinks outside the user's selected folder.
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(ToString::to_string) else {
            continue;
        };
        if file_type.is_dir() {
            let next_prefix = format!("{rel_prefix}/{name}");
            walk_dir_recursive(&path, &next_prefix, out)?;
        } else if file_type.is_file() {
            let size = entry.metadata()?.len();
            let rel_path = format!("{rel_prefix}/{name}");
            out.push(CollectedFolderEntry {
                abs_path: path,
                file_name: name,
                rel_path,
                size,
            });
        }
    }
    Ok(())
}
