use std::sync::Arc;

use lm_net::ControlHandshakeInfo;
use lm_proto::{
    BurnRevealSync, CAP_INTERACTIVE_RAFFLE, CardAction, ChatMessage, ControlFrame, DeliveryAck,
    DeviceId, MessageKind, MessageReaction, MessageRecall, NudgeAck, NudgeAckStatus,
    PresenceStatus, RaffleAction, RaffleActionKind, UserId,
};
use lm_storage::{MessageReactionRecord, MessageRecord, MessageStatus, MessageType};
use tracing::{debug, warn};

use crate::burn::{
    BurnExtra, burn_message_now, is_burn_eligible_conv_id, merge_burn_reveal_into_extra,
    schedule_burn_deadline,
};
use crate::events::CoreEvent;
use crate::identity::{dm_conv_id, hex_to_id, id_to_hex, now_unix_ms};
use crate::raffle::{
    BlindBoxRevealMode, RaffleCardExtra, RaffleCardMode, compute_blind_box_deck,
    merge_raffle_action_into_extra, next_unclaimed_blind_box_slot,
};
use crate::state::{
    GroupFileExtra, SharedCoreState, ensure_group_file_pending_transfers,
    is_sender_member_of_group, merge_card_action_into_extra,
};

pub(super) async fn handle_incoming_chat(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    msg: ChatMessage,
) -> Option<ControlFrame> {
    // Reject spoofed sender_uid when message is NOT coming from one of our own synced devices.
    let local_uid = state.local_user_id();
    if peer.peer_user_id != local_uid && msg.sender_uid != peer.peer_user_id {
        warn!("rejected ChatMessage with spoofed sender_uid != authenticated peer_user_id");
        return None;
    }

    let conv_id = state.resolve_local_conv_id(&msg, peer.peer_user_id);
    let now_ms = now_unix_ms() as i64;
    if let Err(err) = state.ensure_conversation_for_id(&conv_id, now_ms).await {
        warn!(%err, %conv_id, "failed ensuring conversation for incoming ChatMessage");
        return None;
    }

    let Some(record) = state
        .hydrate_incoming_chat_record(
            &msg,
            conv_id.clone(),
            now_ms,
            state.next_sort_ts(&conv_id, now_ms).await,
        )
        .await
    else {
        warn!(msg_id = %msg.msg_id, %conv_id, "dropped invalid incoming burn ChatMessage");
        return None;
    };

    let inserted = match state.storage.insert_message(record.clone(), None).await {
        Ok(b) => b,
        Err(err) => {
            warn!(%err, msg_id = %msg.msg_id, "failed persisting incoming ChatMessage");
            return None;
        }
    };

    let is_group_file = conv_id.starts_with("grp:")
        && record
            .extra_json
            .as_deref()
            .and_then(GroupFileExtra::parse)
            .is_some();
    let mut healed_group_file = false;
    if !inserted
        && is_group_file
        && let Some(gid) = conv_id.strip_prefix("grp:")
        && is_sender_member_of_group(state, gid, &record.sender_uid).await
    {
        match state
            .storage
            .heal_file_message_to_group(
                record.msg_id.clone(),
                conv_id.clone(),
                record.sender_uid.clone(),
                record.sender_did.clone(),
                record.msg_type,
                record.content.clone(),
                record.extra_json.clone(),
            )
            .await
        {
            Ok(true) => {
                healed_group_file = true;
            }
            Ok(false) => {}
            Err(err) => {
                warn!(%err, msg_id = %msg.msg_id, "failed healing out-of-order group file message");
            }
        }
    }

    if is_group_file && msg.sender_uid != local_uid {
        ensure_group_file_pending_transfers(state, &record).await;
    }

    if inserted || healed_group_file {
        let mut burn_destroyed = false;
        if let Some(burn) = record.extra_json.as_deref().and_then(BurnExtra::parse) {
            if burn.burned {
                let _ = burn_message_now(state, &record.msg_id).await;
                burn_destroyed = true;
            } else if let Some(exp) = burn.expires_at_ms {
                if now_ms >= exp {
                    let _ = burn_message_now(state, &record.msg_id).await;
                    burn_destroyed = true;
                } else {
                    schedule_burn_deadline(state, record.msg_id.clone(), exp);
                }
            }
        }
        if !burn_destroyed {
            if msg.sender_uid != local_uid {
                let _ = state.storage.increment_unread(conv_id.clone(), 1).await;
            }
            state.emit(CoreEvent::MessageReceived {
                message: record,
                is_auto_reply: msg.is_auto_reply,
            });

            // Away/Busy/DND auto-reply for normal colleague DMs ONLY (strict anti-loop & 600s cooldown).
            let is_colleague_dm = msg.group_id.is_none()
                && !conv_id.starts_with("grp:")
                && msg.sender_uid != local_uid;
            if is_colleague_dm
                && let Some(reply_text) =
                    state.check_and_consume_auto_reply(msg.sender_uid, msg.is_auto_reply)
            {
                let state_bg = Arc::clone(state);
                let target_uid = msg.sender_uid;
                let target_did = peer.peer_device_id;
                tokio::spawn(async move {
                    send_auto_reply_bg(state_bg, target_uid, target_did, reply_text).await;
                });
            }
        }
    }

    Some(ControlFrame::DeliveryAck(DeliveryAck {
        msg_id: msg.msg_id,
        receiver_uid: local_uid,
        receiver_did: state.local_device_id(),
        delivered_at_ms: now_unix_ms(),
    }))
}

async fn send_auto_reply_bg(
    state: Arc<SharedCoreState>,
    target_uid: UserId,
    target_did: DeviceId,
    reply_text: String,
) {
    let now_ms = now_unix_ms();
    let local_uid = state.local_user_id();
    let local_did = state.local_device_id();
    let conv_id = match state
        .ensure_dm_conversation(&target_uid, None, now_ms as i64)
        .await
    {
        Ok(c) => c,
        Err(err) => {
            debug!(%err, "failed ensuring DM conv for auto-reply");
            return;
        }
    };

    let msg_id = ulid::Ulid::new().to_string();
    let wire_msg = ChatMessage {
        msg_id: msg_id.clone(),
        conv_id: conv_id.clone(),
        group_id: None,
        sender_uid: local_uid,
        sender_did: local_did,
        msg_type: MessageKind::Text,
        content: reply_text.clone(),
        reply_to_id: None,
        mentions: Vec::new(),
        mention_all: false,
        is_auto_reply: true,
        created_at_ms: now_ms,
    };

    let sort_ts = state.next_sort_ts(&conv_id, now_ms as i64).await;
    let rec = MessageRecord {
        msg_id: msg_id.clone(),
        conv_id: conv_id.clone(),
        sender_uid: id_to_hex(&local_uid),
        sender_did: id_to_hex(&local_did),
        msg_type: MessageType::Text,
        content: reply_text,
        reply_to_id: None,
        status: MessageStatus::Sent,
        created_at: now_ms as i64,
        sort_ts,
        extra_json: None,
    };
    let _ = state.storage.insert_message(rec, None).await;

    let Ok(net) = state.net() else {
        return;
    };
    match net.send_chat_to_peer(target_did, wire_msg).await {
        Ok(_) => {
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
        Err(err) => {
            debug!(%err, "auto-reply delivery failed");
        }
    }
}

pub(super) async fn handle_incoming_nudge(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    nudge: lm_proto::NudgeFrame,
) -> NudgeAck {
    let now_ms = now_unix_ms();
    if nudge.validate().is_err() || nudge.sender_uid != peer.peer_user_id {
        return NudgeAck {
            nudge_id: nudge.nudge_id,
            status: NudgeAckStatus::Blocked,
            retry_after_secs: 0,
            acked_at_ms: now_ms,
        };
    }

    if state.is_user_blocked(&peer.peer_user_id) {
        return NudgeAck {
            nudge_id: nudge.nudge_id,
            status: NudgeAckStatus::Blocked,
            retry_after_secs: 0,
            acked_at_ms: now_ms,
        };
    }

    if !state.allow_nudge.load(std::sync::atomic::Ordering::Acquire) {
        return NudgeAck {
            nudge_id: nudge.nudge_id,
            status: NudgeAckStatus::Disabled,
            retry_after_secs: 0,
            acked_at_ms: now_ms,
        };
    }

    if let Err(retry_after_secs) = state.nudge_check_and_record_recv(peer.peer_user_id) {
        return NudgeAck {
            nudge_id: nudge.nudge_id,
            status: NudgeAckStatus::RateLimited,
            retry_after_secs,
            acked_at_ms: now_ms,
        };
    }

    let presence = state.local_presence();
    let silenced = matches!(
        presence,
        PresenceStatus::Busy | PresenceStatus::DoNotDisturb
    );
    let status = if silenced {
        NudgeAckStatus::SilencedByPresence
    } else {
        NudgeAckStatus::Delivered
    };

    let conv_id = if nudge.conv_id.starts_with("grp:") {
        nudge.conv_id.clone()
    } else {
        dm_conv_id(&peer.peer_user_id)
    };

    state.emit(CoreEvent::NudgeReceived {
        nudge_id: nudge.nudge_id.clone(),
        conv_id,
        sender_uid: peer.peer_user_id,
        sender_did: peer.peer_device_id,
        message: nudge.message,
        silenced,
        sent_at_ms: nudge.sent_at_ms,
    });

    NudgeAck {
        nudge_id: nudge.nudge_id,
        status,
        retry_after_secs: 0,
        acked_at_ms: now_ms,
    }
}

pub(super) async fn handle_incoming_read_receipt(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    receipt: lm_proto::ReadReceipt,
) {
    let local_uid = state.local_user_id();
    if peer.peer_user_id != local_uid && receipt.reader_uid != peer.peer_user_id {
        warn!("dropped ReadReceipt with spoofed reader_uid");
        return;
    }

    let reader_hex = id_to_hex(&receipt.reader_uid);
    let read_at = receipt.read_at_ms as i64;
    let mut existing_ids = Vec::new();
    let mut local_conv_id =
        if receipt.conv_id.starts_with("grp:") || receipt.reader_uid == local_uid {
            receipt.conv_id.clone()
        } else {
            dm_conv_id(&receipt.reader_uid)
        };

    for mid in &receipt.msg_ids {
        if let Ok(Some(msg)) = state.storage.get_message(mid.clone()).await {
            local_conv_id = msg.conv_id.clone();
            existing_ids.push(mid.clone());
            // For DM messages sent by us, upgrade status to `Read`.
            if !msg.conv_id.starts_with("grp:")
                && msg.sender_uid == id_to_hex(&local_uid)
                && msg.status != MessageStatus::Recalled
            {
                let _ = state
                    .storage
                    .update_message_status(mid.clone(), MessageStatus::Read)
                    .await;
                state.emit(CoreEvent::MessageStatusUpdated {
                    msg_id: mid.clone(),
                    conv_id: msg.conv_id,
                    status: MessageStatus::Read,
                });
            }
        }
    }

    let is_own_other_device = peer.peer_user_id == local_uid && receipt.reader_uid == local_uid;
    let mut had_unread = false;
    if is_own_other_device {
        had_unread = state
            .storage
            .get_conversation(local_conv_id.clone())
            .await
            .ok()
            .flatten()
            .is_some_and(|c| c.unread_count > 0);
        if had_unread {
            let _ = state.storage.clear_unread(local_conv_id.clone()).await;
        }
    }

    if !existing_ids.is_empty() {
        let _ = state
            .storage
            .record_read_receipts(existing_ids.clone(), reader_hex, read_at)
            .await;
    }

    if !existing_ids.is_empty() || had_unread {
        state.emit(CoreEvent::ReadReceiptReceived {
            conv_id: local_conv_id,
            msg_ids: existing_ids,
            reader_uid: receipt.reader_uid,
            read_at_ms: read_at,
        });
    }
}

pub(super) async fn handle_incoming_recall(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    recall: MessageRecall,
) {
    let local_uid = state.local_user_id();
    if peer.peer_user_id != local_uid && recall.sender_uid != peer.peer_user_id {
        warn!("dropped MessageRecall with spoofed sender_uid");
        return;
    }

    if let Ok(Some(msg)) = state.storage.get_message(recall.msg_id.clone()).await {
        if msg.sender_uid != id_to_hex(&recall.sender_uid) {
            warn!("dropped MessageRecall from non-author");
            return;
        }
        // Clean up `burn_media/` and deadline BEFORE `recall_message`, because SQLite
        // `recall_message` clears `extra_json = NULL`.
        crate::burn::cleanup_burn_media_for_message(state, &recall.msg_id).await;
        if let Ok(true) = state.storage.recall_message(recall.msg_id.clone()).await {
            state.emit(CoreEvent::MessageRecalled {
                msg_id: recall.msg_id,
                conv_id: msg.conv_id,
                sender_uid: recall.sender_uid,
            });
        }
    }
}

pub(super) async fn handle_incoming_reaction(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    rxn: MessageReaction,
) {
    if rxn.validate().is_err() {
        warn!("dropped invalid MessageReaction frame");
        return;
    }
    let local_uid = state.local_user_id();
    if peer.peer_user_id != local_uid && rxn.user_id != peer.peer_user_id {
        warn!("dropped MessageReaction with spoofed user_id");
        return;
    }
    let Ok(Some(msg)) = state.storage.get_message(rxn.msg_id.clone()).await else {
        debug!(msg_id = %rxn.msg_id, "ignoring MessageReaction for unknown local message");
        return;
    };
    if msg
        .extra_json
        .as_deref()
        .and_then(BurnExtra::parse)
        .is_some()
    {
        debug!(msg_id = %rxn.msg_id, "ignoring MessageReaction on burn-after-reading message");
        return;
    }

    let updated_at = rxn.updated_at_ms as i64;
    if let Ok(true) = state
        .storage
        .upsert_message_reaction(MessageReactionRecord {
            msg_id: rxn.msg_id.clone(),
            user_id: id_to_hex(&rxn.user_id),
            emoji: rxn.emoji.clone(),
            removed: rxn.removed,
            updated_at,
        })
        .await
    {
        state.emit(CoreEvent::MessageReactionUpdated {
            msg_id: rxn.msg_id,
            conv_id: msg.conv_id,
            user_id: rxn.user_id,
            emoji: rxn.emoji,
            removed: rxn.removed,
            updated_at_ms: updated_at,
        });
    }
}

pub(super) async fn handle_incoming_burn_reveal_sync(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    sync: BurnRevealSync,
) {
    if sync.validate().is_err() {
        warn!("dropped invalid BurnRevealSync frame");
        return;
    }
    let local_uid = state.local_user_id();
    let Ok(Some(msg)) = state.storage.get_message(sync.msg_id.clone()).await else {
        debug!(msg_id = %sync.msg_id, "ignoring BurnRevealSync for unknown local message");
        return;
    };
    if !is_burn_eligible_conv_id(&msg.conv_id) {
        return;
    }
    let is_own_sibling = peer.peer_user_id == local_uid;
    let peer_dm_conv = dm_conv_id(&peer.peer_user_id);
    if !is_own_sibling && msg.conv_id != peer_dm_conv {
        warn!("dropped BurnRevealSync from non-participant peer");
        return;
    }
    let reader_hex = id_to_hex(&sync.reader_uid);
    let conv_peer_hex = msg.conv_id.strip_prefix("dm:").unwrap_or("");
    let reader_is_dm_participant =
        sync.reader_uid == local_uid || reader_hex.eq_ignore_ascii_case(conv_peer_hex);
    if !reader_is_dm_participant || reader_hex.eq_ignore_ascii_case(&msg.sender_uid) {
        warn!("dropped BurnRevealSync with invalid reader_uid");
        return;
    }
    if !is_own_sibling && sync.reader_uid != local_uid && sync.reader_uid != peer.peer_user_id {
        warn!("dropped BurnRevealSync with spoofed reader_uid");
        return;
    }
    let Some(local_extra) = msg.extra_json.as_deref() else {
        return;
    };
    let Some(local_burn) = BurnExtra::parse(local_extra) else {
        return;
    };
    let now_ms = now_unix_ms() as i64;
    let Some(merged) =
        merge_burn_reveal_into_extra(&local_burn, sync.revealed_at_ms, sync.expires_at_ms, now_ms)
    else {
        return;
    };
    let Ok(merged_json) = merged.to_extra_json() else {
        return;
    };
    if let Ok(true) = state
        .storage
        .update_message_extra_json(msg.msg_id.clone(), Some(merged_json.clone()))
        .await
        && let Some(exp) = merged.expires_at_ms
    {
        if now_ms >= exp {
            let _ = burn_message_now(state, &msg.msg_id).await;
        } else {
            schedule_burn_deadline(state, msg.msg_id.clone(), exp);
            state.emit(CoreEvent::BurnStateUpdated {
                conv_id: msg.conv_id,
                msg_id: msg.msg_id,
                extra_json: merged_json,
            });
        }
    }
}

pub(super) async fn handle_incoming_card_action(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    action: CardAction,
) {
    if action.validate().is_err() {
        warn!("dropped invalid CardAction frame");
        return;
    }
    let local_uid = state.local_user_id();
    if peer.peer_user_id != local_uid && action.user_id != peer.peer_user_id {
        warn!("dropped CardAction with spoofed user_id");
        return;
    }
    let Ok(Some(msg)) = state.storage.get_message(action.msg_id.clone()).await else {
        debug!(msg_id = %action.msg_id, "ignoring CardAction for unknown local message");
        return;
    };
    let Some(local_extra) = msg.extra_json.as_deref() else {
        debug!(msg_id = %action.msg_id, "ignoring CardAction for non-card message");
        return;
    };
    let actor_hex = id_to_hex(&action.user_id);
    let updated_at = action.updated_at_ms as i64;
    match merge_card_action_into_extra(
        local_extra,
        &msg.sender_uid,
        &actor_hex,
        &action.action,
        updated_at,
    ) {
        Ok(Some(merged)) => {
            if let Ok(true) = state
                .storage
                .update_message_extra_json(msg.msg_id.clone(), Some(merged.clone()))
                .await
            {
                state.emit(CoreEvent::CardUpdated {
                    msg_id: msg.msg_id,
                    conv_id: msg.conv_id,
                    extra_json: merged,
                });
            }
        }
        Ok(None) => {}
        Err(err) => {
            debug!(%err, msg_id = %msg.msg_id, "ignored non-applicable incoming CardAction");
        }
    }
}

async fn broadcast_raffle_frames_bg(
    state: Arc<SharedCoreState>,
    conv_id: String,
    frames: Vec<RaffleAction>,
) {
    let local_uid = state.local_user_id();
    let mut target_users = Vec::new();
    if let Some(uid_hex) = conv_id.strip_prefix("dm:") {
        if let Ok(uid) = hex_to_id(uid_hex)
            && uid != local_uid
        {
            target_users.push(uid);
        }
    } else if let Some(gid) = conv_id.strip_prefix("grp:")
        && let Ok(members) = state.storage.list_group_members(gid.to_string()).await
    {
        for m in members {
            if let Ok(uid) = hex_to_id(&m.user_id)
                && uid != local_uid
            {
                target_users.push(uid);
            }
        }
    }

    let Ok(net) = state.net() else {
        return;
    };
    for frame in frames {
        for uid in &target_users {
            if state.is_user_blocked(uid) {
                continue;
            }
            for did in state.online_devices_for_user(uid) {
                let _ = net
                    .send_control_frame_to_peer_if_capable(
                        did,
                        CAP_INTERACTIVE_RAFFLE,
                        ControlFrame::RaffleAction(frame.clone()),
                        false,
                    )
                    .await;
            }
        }
        for own_did in state.own_other_online_devices() {
            let _ = net
                .send_control_frame_to_peer_if_capable(
                    own_did,
                    CAP_INTERACTIVE_RAFFLE,
                    ControlFrame::RaffleAction(frame.clone()),
                    false,
                )
                .await;
        }
    }
}

pub(super) async fn handle_incoming_raffle_action(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    action: RaffleAction,
) -> Option<ControlFrame> {
    if action.validate().is_err() {
        warn!("dropped invalid RaffleAction frame");
        return None;
    }
    let local_uid = state.local_user_id();
    if peer.peer_user_id != local_uid && action.user_id != peer.peer_user_id {
        warn!("dropped RaffleAction with spoofed user_id");
        return None;
    }

    let _guard = state.raffle_lock.lock().await;

    let Ok(Some(msg)) = state.storage.get_message(action.msg_id.clone()).await else {
        debug!(msg_id = %action.msg_id, "ignoring RaffleAction for unknown local message");
        return None;
    };
    let Some(local_extra) = msg.extra_json.as_deref() else {
        debug!(msg_id = %action.msg_id, "ignoring RaffleAction for non-card message");
        return None;
    };
    let current_raffle = RaffleCardExtra::parse(local_extra)?;

    let local_uid_hex = id_to_hex(&local_uid);
    let actor_hex = id_to_hex(&action.user_id);

    // Special Case: Blind Box draw request routed to the card host -> assign slot & reply in 1 RTT.
    if let RaffleActionKind::BlindBoxDrawRequest { .. } = &action.action {
        if current_raffle.mode != RaffleCardMode::BlindBox || msg.sender_uid != local_uid_hex {
            return None;
        }
        // Verify group membership if this is a group conversation.
        if let Some(gid) = msg.conv_id.strip_prefix("grp:")
            && let Ok(members) = state.storage.list_group_members(gid.to_string()).await
            && !members.iter().any(|m| m.user_id == actor_hex)
        {
            warn!(group_id = %gid, "rejected BlindBoxDrawRequest from non-member");
            return None;
        }

        // Idempotent retry: if requester already owns a slot, re-send their assignment immediately.
        if let Some(existing) = current_raffle.draws.get(&actor_hex) {
            let reply = RaffleAction {
                msg_id: msg.msg_id.clone(),
                conv_id: msg.conv_id.clone(),
                user_id: local_uid,
                action: RaffleActionKind::BlindBoxDrawAssign {
                    drawer_uid: action.user_id,
                    slot_index: existing.slot_index,
                    lot_text: existing.lot_text.clone(),
                    drawn_at_ms: existing.drawn_at.max(0) as u64,
                },
                updated_at_ms: existing.drawn_at.max(0) as u64,
            };
            return Some(ControlFrame::RaffleAction(reply));
        }

        // If box is already revealed/finalized or empty, send reveal frame if available so peer converges.
        if current_raffle.finalized || next_unclaimed_blind_box_slot(&current_raffle).is_none() {
            if let Some(seed_hex) = current_raffle.revealed_seed.as_deref()
                && let Ok(host_seed) = hex_to_id(seed_hex)
            {
                return Some(ControlFrame::RaffleAction(RaffleAction {
                    msg_id: msg.msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    user_id: local_uid,
                    action: RaffleActionKind::BlindBoxReveal { host_seed },
                    updated_at_ms: current_raffle.finalized_at.max(0) as u64,
                }));
            }
            return None;
        }

        let Some(seed_hex) = current_raffle.host_seed_local.as_deref() else {
            warn!(msg_id = %msg.msg_id, "host missing host_seed_local for BlindBox draw");
            return None;
        };
        let Ok(host_seed) = hex_to_id(seed_hex) else {
            return None;
        };
        let slot_index = next_unclaimed_blind_box_slot(&current_raffle)?;

        let deck = compute_blind_box_deck(&msg.msg_id, &host_seed, &current_raffle.pool);
        let lot_text = if current_raffle.reveal_mode == Some(BlindBoxRevealMode::Immediate) {
            deck.get(slot_index as usize).cloned()
        } else {
            None
        };
        let now_ms = now_unix_ms();

        let assign_action = RaffleActionKind::BlindBoxDrawAssign {
            drawer_uid: action.user_id,
            slot_index,
            lot_text,
            drawn_at_ms: now_ms,
        };
        let Ok(Some(after_assign_json)) = merge_raffle_action_into_extra(
            &msg.msg_id,
            local_extra,
            &msg.sender_uid,
            &local_uid_hex,
            &assign_action,
            now_ms as i64,
        ) else {
            return None;
        };

        let assign_frame = RaffleAction {
            msg_id: msg.msg_id.clone(),
            conv_id: msg.conv_id.clone(),
            user_id: local_uid,
            action: assign_action,
            updated_at_ms: now_ms,
        };

        let mut latest_json = after_assign_json;
        let mut to_broadcast = vec![assign_frame.clone()];

        // Auto-reveal `host_seed` as soon as every slot in the Blind Box has been drawn!
        if let Some(parsed_after) = RaffleCardExtra::parse(&latest_json)
            && parsed_after.draws.len() >= parsed_after.pool.len()
            && parsed_after.revealed_seed.is_none()
        {
            let reveal_ms = now_unix_ms().max(now_ms + 1);
            let reveal_kind = RaffleActionKind::BlindBoxReveal { host_seed };
            if let Ok(Some(revealed_json)) = merge_raffle_action_into_extra(
                &msg.msg_id,
                &latest_json,
                &msg.sender_uid,
                &local_uid_hex,
                &reveal_kind,
                reveal_ms as i64,
            ) {
                latest_json = revealed_json;
                to_broadcast.push(RaffleAction {
                    msg_id: msg.msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    user_id: local_uid,
                    action: reveal_kind,
                    updated_at_ms: reveal_ms,
                });
            }
        }

        if let Ok(true) = state
            .storage
            .update_message_extra_json(msg.msg_id.clone(), Some(latest_json.clone()))
            .await
        {
            state.emit(CoreEvent::CardUpdated {
                msg_id: msg.msg_id.clone(),
                conv_id: msg.conv_id.clone(),
                extra_json: latest_json,
            });
        }

        let st_bg = Arc::clone(state);
        let conv_bg = msg.conv_id.clone();
        tokio::spawn(async move {
            broadcast_raffle_frames_bg(st_bg, conv_bg, to_broadcast).await;
        });

        return Some(ControlFrame::RaffleAction(assign_frame));
    }

    let was_finalized = current_raffle.finalized;
    let updated_at = action.updated_at_ms as i64;
    match merge_raffle_action_into_extra(
        &msg.msg_id,
        local_extra,
        &msg.sender_uid,
        &actor_hex,
        &action.action,
        updated_at,
    ) {
        Ok(Some(merged)) => {
            if let Ok(true) = state
                .storage
                .update_message_extra_json(msg.msg_id.clone(), Some(merged.clone()))
                .await
            {
                state.emit(CoreEvent::CardUpdated {
                    msg_id: msg.msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    extra_json: merged.clone(),
                });
            }

            // If we are the host of a Signup raffle and this join just filled `max_participants`,
            // broadcast an authoritative `SignupFinalize` frame so all peers lock the exact same set.
            if !was_finalized
                && msg.sender_uid == local_uid_hex
                && matches!(action.action, RaffleActionKind::SignupJoin { .. })
                && let Some(updated_raffle) = RaffleCardExtra::parse(&merged)
                && updated_raffle.finalized
            {
                let mut pairs = Vec::new();
                for uid_hex in &updated_raffle.finalized_participants {
                    if let Some(p) = updated_raffle.participants.get(uid_hex)
                        && let (Ok(uid), Ok(nonce)) = (hex_to_id(uid_hex), hex_to_id(&p.nonce_hex))
                    {
                        pairs.push((uid, nonce));
                    }
                }
                if !pairs.is_empty() {
                    let finalize_frame = RaffleAction {
                        msg_id: msg.msg_id.clone(),
                        conv_id: msg.conv_id.clone(),
                        user_id: local_uid,
                        action: RaffleActionKind::SignupFinalize {
                            participants: pairs,
                        },
                        updated_at_ms: now_unix_ms(),
                    };
                    let st_bg = Arc::clone(state);
                    let conv_bg = msg.conv_id.clone();
                    tokio::spawn(async move {
                        broadcast_raffle_frames_bg(st_bg, conv_bg, vec![finalize_frame]).await;
                    });
                }
            }
        }
        Ok(None) => {}
        Err(err) => {
            debug!(%err, msg_id = %msg.msg_id, "ignored non-applicable incoming RaffleAction");
        }
    }
    None
}
