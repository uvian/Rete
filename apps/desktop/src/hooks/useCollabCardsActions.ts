import type { Dispatch, RefObject, SetStateAction } from "react";
import type { CreateRaffleSubmitPayload } from "../components/CollabCards";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type {
  MessageDto,
  PollMode,
  WorkbenchSnapshotDto,
} from "../types/limes";

export function useCollabCardsActions({
  snapshot,
  activeConvIdRef,
  setMessagesByConv,
  refreshSnapshot,
  loadConversationMessages,
  notify,
}: {
  snapshot: WorkbenchSnapshotDto | null;
  activeConvIdRef: RefObject<string | null>;
  setMessagesByConv: Dispatch<SetStateAction<Record<string, MessageDto[]>>>;
  refreshSnapshot: () => Promise<void>;
  loadConversationMessages: (
    convId: string,
    markRead?: boolean,
  ) => Promise<void>;
  notify: (message: string, tone?: "info" | "error") => void;
}) {
  const handleSendAckNotice = async (
    convId: string,
    title: string,
    body: string,
    replyToId: string | null,
  ) => {
    if (!isTauriRuntime() && snapshot) {
      const grp = snapshot.groups.find((g) => g.conv_id === convId);
      const targets = grp
        ? grp.members
            .filter((m) => m.user_id !== snapshot.self_profile.user_id)
            .map((m) => ({
              user_id: m.user_id,
              display_name: m.display_name,
              acked_at: null,
            }))
        : [];
      const localMsg: MessageDto = {
        msg_id: `preview-ack-${Date.now()}`,
        conv_id: convId,
        sender_uid: snapshot.self_profile.user_id,
        sender_did: snapshot.self_profile.device_id,
        sender_name: snapshot.self_profile.display_name,
        msg_type: "text",
        content: body,
        extra_json: null,
        sticker: null,
        ack_card: {
          title,
          my_acked: false,
          confirmed_count: 0,
          total_target_count: targets.length,
          confirmed_members: [],
          unconfirmed_members: targets,
        },
        poll_card: null,
        raffle_card: null,
        burn_card: null,
        reply_to_id: replyToId,
        reply_preview: null,
        mentions: [],
        mention_all: false,
        status: "delivered",
        created_at: Date.now(),
        read_count: 0,
        transfers: [],
        reactions: [],
      };
      setMessagesByConv((prev) => ({
        ...prev,
        [convId]: [...(prev[convId] ?? []), localMsg],
      }));
      return;
    }
    try {
      await limesApi.sendAckNotice(convId, title, body, replyToId);
      await refreshSnapshot();
      await loadConversationMessages(convId, false);
    } catch (err) {
      notify(`发送确认通知失败：${String(err)}`, "error");
      throw err;
    }
  };

  const handleSendPollCard = async (payload: {
    convId: string;
    mode: PollMode;
    title: string;
    description: string;
    options: string[];
    replyToId: string | null;
  }) => {
    if (!isTauriRuntime() && snapshot) {
      const localMsg: MessageDto = {
        msg_id: `preview-poll-${Date.now()}`,
        conv_id: payload.convId,
        sender_uid: snapshot.self_profile.user_id,
        sender_did: snapshot.self_profile.device_id,
        sender_name: snapshot.self_profile.display_name,
        msg_type: "text",
        content: payload.title,
        extra_json: null,
        sticker: null,
        ack_card: null,
        poll_card: {
          mode: payload.mode,
          title: payload.title,
          description: payload.description,
          closed: false,
          can_close: true,
          total_participants: 0,
          options: payload.options.map((label, idx) => ({
            id: `opt_${idx + 1}`,
            label,
            vote_count: 0,
            voted_by_me: false,
            voter_names: [],
          })),
          my_vote_option_ids: [],
          jielong_entries: [],
          my_jielong_text: "",
        },
        raffle_card: null,
        burn_card: null,
        reply_to_id: payload.replyToId,
        reply_preview: null,
        mentions: [],
        mention_all: false,
        status: "delivered",
        created_at: Date.now(),
        read_count: 0,
        transfers: [],
        reactions: [],
      };
      setMessagesByConv((prev) => ({
        ...prev,
        [payload.convId]: [...(prev[payload.convId] ?? []), localMsg],
      }));
      return;
    }
    try {
      await limesApi.sendPollCard(payload);
      await refreshSnapshot();
      await loadConversationMessages(payload.convId, false);
    } catch (err) {
      notify(`发布卡片失败：${String(err)}`, "error");
      throw err;
    }
  };

  const handleConfirmAck = async (msgId: string) => {
    const cid = activeConvIdRef.current;
    if (!isTauriRuntime() && cid && snapshot) {
      const selfUid = snapshot.self_profile.user_id;
      setMessagesByConv((prev) => ({
        ...prev,
        [cid]: (prev[cid] ?? []).map((m) => {
          if (m.msg_id !== msgId || !m.ack_card || m.ack_card.my_acked) return m;
          const remaining = m.ack_card.unconfirmed_members.filter(
            (u) => u.user_id !== selfUid,
          );
          return {
            ...m,
            ack_card: {
              ...m.ack_card,
              my_acked: true,
              confirmed_count: m.ack_card.confirmed_count + 1,
              confirmed_members: [
                ...m.ack_card.confirmed_members,
                { user_id: selfUid, display_name: "我", acked_at: Date.now() },
              ],
              unconfirmed_members: remaining,
            },
          };
        }),
      }));
      notify("已回传确认状态");
      return;
    }
    try {
      await limesApi.confirmAckNotice(msgId);
      if (cid) await loadConversationMessages(cid, false);
    } catch (err) {
      notify(`确认失败：${String(err)}`, "error");
    }
  };

  const handleVotePoll = async (msgId: string, optionIds: string[]) => {
    const cid = activeConvIdRef.current;
    if (!isTauriRuntime() && cid) {
      setMessagesByConv((prev) => ({
        ...prev,
        [cid]: (prev[cid] ?? []).map((m) => {
          if (m.msg_id !== msgId || !m.poll_card) return m;
          const hadVote = m.poll_card.my_vote_option_ids.length > 0;
          const nextHasVote = optionIds.length > 0;
          const delta = (nextHasVote ? 1 : 0) - (hadVote ? 1 : 0);
          const nextOptions = m.poll_card.options.map((opt) => {
            const wasMine = opt.voted_by_me;
            const isMine = optionIds.includes(opt.id);
            const names = opt.voter_names.filter((n) => n !== "我");
            if (isMine) names.push("我");
            return {
              ...opt,
              voted_by_me: isMine,
              vote_count: opt.vote_count + (isMine ? 1 : 0) - (wasMine ? 1 : 0),
              voter_names: names,
            };
          });
          return {
            ...m,
            poll_card: {
              ...m.poll_card,
              my_vote_option_ids: optionIds,
              options: nextOptions,
              total_participants: Math.max(
                0,
                m.poll_card.total_participants + delta,
              ),
            },
          };
        }),
      }));
      return;
    }
    try {
      await limesApi.votePollCard(msgId, optionIds);
      if (cid) await loadConversationMessages(cid, false);
    } catch (err) {
      notify(`投票失败：${String(err)}`, "error");
    }
  };

  const handleSubmitJielong = async (msgId: string, text: string) => {
    const cid = activeConvIdRef.current;
    if (!isTauriRuntime() && cid && snapshot) {
      const selfUid = snapshot.self_profile.user_id;
      setMessagesByConv((prev) => ({
        ...prev,
        [cid]: (prev[cid] ?? []).map((m) => {
          if (m.msg_id !== msgId || !m.poll_card) return m;
          const others = m.poll_card.jielong_entries.filter(
            (e) => e.user_id !== selfUid,
          );
          const nextEntries = text.trim()
            ? [
                ...others,
                {
                  user_id: selfUid,
                  display_name: "我",
                  text: text.trim(),
                  updated_at: Date.now(),
                  is_mine: true,
                },
              ]
            : others;
          return {
            ...m,
            poll_card: {
              ...m.poll_card,
              jielong_entries: nextEntries,
              my_jielong_text: text.trim(),
              total_participants: nextEntries.length,
            },
          };
        }),
      }));
      return;
    }
    try {
      await limesApi.submitJielongEntry(msgId, text);
      if (cid) await loadConversationMessages(cid, false);
    } catch (err) {
      notify(`接龙提交失败：${String(err)}`, "error");
    }
  };

  const handleClosePoll = async (msgId: string) => {
    const cid = activeConvIdRef.current;
    if (!isTauriRuntime() && cid) {
      setMessagesByConv((prev) => ({
        ...prev,
        [cid]: (prev[cid] ?? []).map((m) =>
          m.msg_id === msgId && m.poll_card
            ? {
                ...m,
                poll_card: { ...m.poll_card, closed: true, can_close: false },
              }
            : m,
        ),
      }));
      notify("已截止该卡片");
      return;
    }
    try {
      await limesApi.closePollCard(msgId);
      if (cid) await loadConversationMessages(cid, false);
      notify("已截止");
    } catch (err) {
      notify(`截止失败：${String(err)}`, "error");
    }
  };

  const handleSendRaffleCard = async (
    payload: CreateRaffleSubmitPayload & { replyToId?: string | null },
  ) => {
    if (!isTauriRuntime() && snapshot) {
      const now = Date.now();
      const localMsg: MessageDto = {
        msg_id: `preview-raffle-${now}`,
        conv_id: payload.convId,
        sender_uid: snapshot.self_profile.user_id,
        sender_did: snapshot.self_profile.device_id,
        sender_name: snapshot.self_profile.display_name,
        msg_type: "text",
        content: payload.title,
        extra_json: null,
        sticker: null,
        ack_card: null,
        poll_card: null,
        raffle_card:
          payload.kind === "signup"
            ? {
                mode: "signup",
                title: payload.title,
                description: payload.description,
                finalized: false,
                finalized_at: 0,
                is_host: true,
                can_finalize: false,
                sub_mode: payload.subMode,
                draw_count: payload.drawCount,
                group_count: payload.groupCount,
                max_participants: payload.maxParticipants,
                joined_by_me: false,
                participants: [],
                winners: [],
                ordered_names: [],
                teams: [],
                combined_seed_short: null,
                signup_verified: false,
                reveal_mode: null,
                pool_total: 0,
                remaining_count: 0,
                drawn_by_me: false,
                my_lot_text: null,
                my_slot_index: null,
                seed_commit_short: null,
                revealed_seed_short: null,
                blind_box_verified: false,
                can_reveal_early: false,
                draws: [],
                unclaimed_lots: [],
              }
            : {
                mode: "blind_box",
                title: payload.title,
                description: payload.description,
                finalized: false,
                finalized_at: 0,
                is_host: true,
                can_finalize: false,
                sub_mode: null,
                draw_count: 0,
                group_count: 0,
                max_participants: null,
                joined_by_me: false,
                participants: [],
                winners: [],
                ordered_names: [],
                teams: [],
                combined_seed_short: null,
                signup_verified: false,
                reveal_mode: payload.revealMode,
                pool_total: payload.pool.length,
                remaining_count: payload.pool.length,
                drawn_by_me: false,
                my_lot_text: null,
                my_slot_index: null,
                seed_commit_short: "9c4a12e8f031",
                revealed_seed_short: null,
                blind_box_verified: false,
                can_reveal_early: true,
                draws: [],
                unclaimed_lots: [],
              },
        burn_card: null,
        reply_to_id: payload.replyToId ?? null,
        reply_preview: null,
        mentions: [],
        mention_all: false,
        status: "delivered",
        created_at: now,
        read_count: 0,
        transfers: [],
        reactions: [],
      };
      setMessagesByConv((prev) => ({
        ...prev,
        [payload.convId]: [...(prev[payload.convId] ?? []), localMsg],
      }));
      return;
    }
    try {
      if (payload.kind === "signup") {
        await limesApi.sendSignupRaffleCard({
          convId: payload.convId,
          title: payload.title,
          description: payload.description,
          subMode: payload.subMode,
          drawCount: payload.drawCount,
          groupCount: payload.groupCount,
          maxParticipants: payload.maxParticipants,
          replyToId: payload.replyToId ?? null,
        });
      } else {
        await limesApi.sendBlindBoxRaffleCard({
          convId: payload.convId,
          title: payload.title,
          description: payload.description,
          pool: payload.pool,
          revealMode: payload.revealMode,
          replyToId: payload.replyToId ?? null,
        });
      }
      await refreshSnapshot();
      await loadConversationMessages(payload.convId, false);
    } catch (err) {
      notify(`发布抓阄卡片失败：${String(err)}`, "error");
      throw err;
    }
  };

  const handleJoinSignupRaffle = async (msgId: string) => {
    const cid = activeConvIdRef.current;
    if (!isTauriRuntime() && cid && snapshot) {
      const selfUid = snapshot.self_profile.user_id;
      setMessagesByConv((prev) => ({
        ...prev,
        [cid]: (prev[cid] ?? []).map((m) => {
          if (m.msg_id !== msgId || !m.raffle_card || m.raffle_card.joined_by_me) {
            return m;
          }
          const nextParticipants = [
            ...m.raffle_card.participants,
            {
              user_id: selfUid,
              display_name: "我",
              nonce_short: "f2a418d9c03b",
              joined_at: Date.now(),
              is_mine: true,
            },
          ];
          const reachedMax =
            m.raffle_card.max_participants !== null &&
            nextParticipants.length >= m.raffle_card.max_participants;
          const names = nextParticipants.map((p) => p.display_name);
          return {
            ...m,
            raffle_card: {
              ...m.raffle_card,
              joined_by_me: true,
              participants: nextParticipants,
              can_finalize: !reachedMax && m.raffle_card.is_host,
              finalized: reachedMax,
              finalized_at: reachedMax ? Date.now() : 0,
              winners: reachedMax
                ? names.slice(0, Math.max(1, m.raffle_card.draw_count))
                : [],
              ordered_names: reachedMax ? names : [],
              combined_seed_short: reachedMax ? "e319c7b04a52" : null,
              signup_verified: reachedMax,
            },
          };
        }),
      }));
      return;
    }
    try {
      await limesApi.joinSignupRaffle(msgId);
      if (cid) await loadConversationMessages(cid, false);
    } catch (err) {
      notify(`参与抽签失败：${String(err)}`, "error");
    }
  };

  const handleFinalizeSignupRaffle = async (msgId: string) => {
    const cid = activeConvIdRef.current;
    if (!isTauriRuntime() && cid) {
      setMessagesByConv((prev) => ({
        ...prev,
        [cid]: (prev[cid] ?? []).map((m) => {
          if (m.msg_id !== msgId || !m.raffle_card) return m;
          const names = m.raffle_card.participants.map((p) => p.display_name);
          return {
            ...m,
            raffle_card: {
              ...m.raffle_card,
              finalized: true,
              finalized_at: Date.now(),
              can_finalize: false,
              winners: names.slice(0, Math.max(1, m.raffle_card.draw_count)),
              ordered_names: names,
              combined_seed_short: "e319c7b04a52",
              signup_verified: true,
            },
          };
        }),
      }));
      return;
    }
    try {
      await limesApi.finalizeSignupRaffle(msgId);
      if (cid) await loadConversationMessages(cid, false);
    } catch (err) {
      notify(`开奖失败：${String(err)}`, "error");
    }
  };

  const handleDrawBlindBoxLot = async (msgId: string) => {
    const cid = activeConvIdRef.current;
    if (!isTauriRuntime() && cid && snapshot) {
      const selfUid = snapshot.self_profile.user_id;
      setMessagesByConv((prev) => ({
        ...prev,
        [cid]: (prev[cid] ?? []).map((m) => {
          if (m.msg_id !== msgId || !m.raffle_card || m.raffle_card.drawn_by_me) {
            return m;
          }
          const slot = m.raffle_card.draws.length;
          const lotText =
            m.raffle_card.reveal_mode === "immediate"
              ? `B 区地库巡检（示例签 #${slot + 1}）`
              : null;
          const nextDraws = [
            ...m.raffle_card.draws,
            {
              drawer_uid: selfUid,
              display_name: "我",
              slot_index: slot,
              lot_text: lotText,
              drawn_at: Date.now(),
              is_mine: true,
            },
          ];
          const remaining = Math.max(0, m.raffle_card.pool_total - nextDraws.length);
          const finished = remaining === 0;
          return {
            ...m,
            raffle_card: {
              ...m.raffle_card,
              drawn_by_me: true,
              my_slot_index: slot,
              my_lot_text: lotText ?? (finished ? `签 #${slot + 1}` : null),
              remaining_count: remaining,
              draws: nextDraws,
              finalized: finished,
              revealed_seed_short: finished ? "61d9a2e4b70c" : null,
              blind_box_verified: finished,
              can_reveal_early: !finished && m.raffle_card.can_reveal_early,
            },
          };
        }),
      }));
      return;
    }
    try {
      await limesApi.drawBlindBoxLot(msgId);
      if (cid) await loadConversationMessages(cid, false);
    } catch (err) {
      notify(`抽签失败：${String(err)}`, "error");
    }
  };

  const handleRevealBlindBoxRaffle = async (msgId: string) => {
    const cid = activeConvIdRef.current;
    if (!isTauriRuntime() && cid) {
      setMessagesByConv((prev) => ({
        ...prev,
        [cid]: (prev[cid] ?? []).map((m) =>
          m.msg_id === msgId && m.raffle_card
            ? {
                ...m,
                raffle_card: {
                  ...m.raffle_card,
                  finalized: true,
                  finalized_at: Date.now(),
                  can_reveal_early: false,
                  revealed_seed_short: "61d9a2e4b70c",
                  blind_box_verified: true,
                },
              }
            : m,
        ),
      }));
      return;
    }
    try {
      await limesApi.revealBlindBoxRaffle(msgId);
      if (cid) await loadConversationMessages(cid, false);
    } catch (err) {
      notify(`揭晓失败：${String(err)}`, "error");
    }
  };

  return {
    handleSendAckNotice,
    handleSendPollCard,
    handleConfirmAck,
    handleVotePoll,
    handleSubmitJielong,
    handleClosePoll,
    handleSendRaffleCard,
    handleJoinSignupRaffle,
    handleFinalizeSignupRaffle,
    handleDrawBlindBoxLot,
    handleRevealBlindBoxRaffle,
  };
}
