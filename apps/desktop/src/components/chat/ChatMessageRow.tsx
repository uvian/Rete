import type { MouseEvent as ReactMouseEvent } from "react";
import { AlertCircle, Pin, SmilePlus } from "lucide-react";
import { isImageName } from "../../lib/format";
import type {
  ConversationDto,
  GroupDto,
  LiveTransferProgress,
  MessageDto,
  PeerDto,
  ReplyPreviewDto,
  TransferDto,
} from "../../types/limes";
import type { AvatarPreviewTarget } from "../AvatarPreviewModal";
import { AckNoticeCard, LiveRaffleCard, PollJielongCard } from "../CollabCards";
import type { LightboxImageItem } from "../ImageLightbox";
import { Avatar } from "../ui/Avatar";
import { EmojiGlyph, EmojiText } from "../ui/EmojiGlyph";
import { Tooltip } from "../ui/Tooltip";
import {
  BubbleMetaFooter,
  FileTransferCard,
  FolderSummaryCard,
  ImageTransferCard,
  PlainFileFallbackCard,
  ReplyQuoteCard,
  StickerBubble,
} from "./ChatCards";
import { getBubbleRadiusClass, TelegramBubbleTail } from "./chatHelpers";
import { MentionEmojiText } from "./MentionPopover";

interface ReactionRect {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

interface ChatMessageRowProps {
  msg: MessageDto;
  groupedWithPrev: boolean;
  groupedWithNext: boolean;
  conversation: ConversationDto;
  group: GroupDto | null;
  groupTargetCount: number;
  selfUserId: string;
  selfDisplayName?: string;
  selfDepartment?: string;
  selfAvatarHash: string | null;
  peersById: Map<string, PeerDto>;
  replyPreview: ReplyPreviewDto | null;
  isHighlighted: boolean;
  isContextSelected: boolean;
  hasActiveWallpaper: boolean;
  isDark: boolean;
  liveProgress: Record<string, LiveTransferProgress>;
  promptedTransferIds?: ReadonlySet<string>;
  dismissedTransferIds?: ReadonlySet<string>;
  busyTransferIds: ReadonlySet<string>;
  floatingReactionMsgId: string | null;
  conversationImages: LightboxImageItem[];
  onOpenMessageContextMenu: (
    e: ReactMouseEvent<HTMLElement>,
    msg: MessageDto,
    transferId?: string | null,
  ) => void;
  onMentionMember?: (userId: string, displayName: string) => void;
  onOpenAvatarContextMenu?: (
    e: ReactMouseEvent<HTMLElement>,
    userId: string,
    displayName: string,
  ) => void;
  onPreviewAvatar?: (target: AvatarPreviewTarget) => void;
  onOpenGroupReadStatus: (groupId: string, msgId: string) => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
  onJumpToMessage: (msgId: string) => void;
  onConfirmAck: (msgId: string) => Promise<void>;
  onVotePoll: (msgId: string, optionIds: string[]) => Promise<void>;
  onSubmitJielong: (msgId: string, text: string) => Promise<void>;
  onClosePoll: (msgId: string) => Promise<void>;
  onJoinSignupRaffle: (msgId: string) => Promise<void>;
  onFinalizeSignupRaffle: (msgId: string) => Promise<void>;
  onDrawBlindBoxLot: (msgId: string) => Promise<void>;
  onRevealBlindBoxRaffle: (msgId: string) => Promise<void>;
  onMediaLoaded: (msgId: string) => void;
  onOpenLightbox: (index: number) => void;
  onOpenFile: (path: string) => Promise<void>;
  onRevealFile: (path: string) => Promise<void>;
  onRunTransferAction: (
    transferId: string,
    action: () => Promise<void>,
  ) => Promise<void>;
  onAcceptTransfer: (
    transferId: string,
    customSavePath?: string | null,
  ) => Promise<void>;
  onSaveAsPending: (transfer: TransferDto) => Promise<void>;
  onRejectTransfer: (transferId: string) => Promise<void>;
  onCancelTransfer: (transferId: string) => Promise<void>;
  onToggleFloatingReaction: (msgId: string, rect: ReactionRect) => void;
  onToggleReaction: (msgId: string, emoji: string) => Promise<void>;
  onRetryMessage: (msgId: string) => Promise<void>;
}

export function ChatMessageRow({
  msg,
  groupedWithPrev,
  groupedWithNext,
  conversation,
  group,
  groupTargetCount,
  selfUserId,
  selfDisplayName = "",
  selfDepartment = "",
  selfAvatarHash,
  peersById,
  replyPreview,
  isHighlighted,
  isContextSelected,
  hasActiveWallpaper,
  isDark,
  liveProgress,
  promptedTransferIds,
  dismissedTransferIds,
  busyTransferIds,
  floatingReactionMsgId,
  conversationImages,
  onOpenMessageContextMenu,
  onMentionMember,
  onOpenAvatarContextMenu,
  onPreviewAvatar,
  onOpenGroupReadStatus,
  onNotify,
  onJumpToMessage,
  onConfirmAck,
  onVotePoll,
  onSubmitJielong,
  onClosePoll,
  onJoinSignupRaffle,
  onFinalizeSignupRaffle,
  onDrawBlindBoxLot,
  onRevealBlindBoxRaffle,
  onMediaLoaded,
  onOpenLightbox,
  onOpenFile,
  onRevealFile,
  onRunTransferAction,
  onAcceptTransfer,
  onSaveAsPending,
  onRejectTransfer,
  onCancelTransfer,
  onToggleFloatingReaction,
  onToggleReaction,
  onRetryMessage,
}: ChatMessageRowProps) {
  const isSelf = msg.sender_uid === selfUserId;

  if (msg.status === "recalled") {
    return (
      <div className="flex justify-center py-1">
        <span className="max-w-full rounded-full bg-[var(--lm-surface)]/85 px-2.5 py-0.5 text-center text-[11px] [overflow-wrap:anywhere] text-[var(--lm-text-muted)]">
          {isSelf
            ? "你撤回了一条消息"
            : `${msg.sender_name} 撤回了一条消息`}
        </span>
      </div>
    );
  }

  if (msg.msg_type === "system") {
    return (
      <div className="flex justify-center py-1">
        <div className="flex max-w-full min-w-0 items-center gap-2 rounded-lg bg-[var(--lm-surface)]/95 px-3.5 py-2 text-xs text-[var(--lm-text-secondary)] sm:max-w-lg">
          <Pin
            size={13}
            strokeWidth={1.75}
            className="shrink-0 text-[var(--lm-brand-text)]"
          />
          <span className="min-w-0 whitespace-pre-wrap [overflow-wrap:anywhere]">
            <EmojiText text={msg.content} />
          </span>
          {conversation.conv_type === "group" && group ? (
            <button
              type="button"
              onClick={() => onOpenGroupReadStatus(group.group_id, msg.msg_id)}
              className="ml-1 shrink-0 font-medium text-[var(--lm-brand-text)] hover:underline"
            >
              已读明细
            </button>
          ) : null}
        </div>
      </div>
    );
  }

  const handleReplyJump = () => {
    if (replyPreview?.is_deleted) {
      onNotify("原消息已被删除");
      return;
    }
    onJumpToMessage(msg.reply_to_id!);
  };

  const senderPeer = isSelf ? null : (peersById.get(msg.sender_uid) ?? null);
  const senderAvatarHash = isSelf
    ? selfAvatarHash
    : (senderPeer?.avatar_hash ?? null);
  const senderAvatarDisplayName = isSelf
    ? selfDisplayName || msg.sender_name
    : msg.sender_name;
  const senderAvatarSubtitle = isSelf
    ? selfDepartment || null
    : senderPeer?.department || null;

  const canPreviewAvatar = Boolean(senderAvatarHash && onPreviewAvatar);
  const isGroupPeerAvatar =
    conversation.conv_type === "group" && !isSelf && Boolean(onMentionMember);

  const renderMetaFooter = (
    variant: "inline" | "overlay" | "sticker" | "card",
  ) => (
    <BubbleMetaFooter
      msg={msg}
      isSelf={isSelf}
      convType={conversation.conv_type}
      groupId={group?.group_id ?? null}
      groupTargetCount={groupTargetCount}
      variant={variant}
      onOpenGroupReadStatus={onOpenGroupReadStatus}
    />
  );

  return (
    <div
      onContextMenu={(e) => onOpenMessageContextMenu(e, msg)}
      className={`group/msg relative flex min-w-0 max-w-full items-start gap-2.5 rounded-lg px-1.5 py-0.5 transition-colors ${
        isSelf ? "flex-row-reverse" : "flex-row"
      } ${
        isHighlighted
          ? "bg-[var(--lm-brand-soft)]"
          : isContextSelected
            ? "bg-[var(--lm-brand-soft)]/55"
            : ""
      }`}
    >
      {groupedWithPrev ? (
        <div className="w-8 shrink-0" aria-hidden="true" />
      ) : canPreviewAvatar && senderAvatarHash && onPreviewAvatar ? (
        <Tooltip label="查看高清头像" side="top">
          <button
            type="button"
            onClick={(e) => {
              e.stopPropagation();
              onPreviewAvatar({
                avatarHash: senderAvatarHash,
                displayName: senderAvatarDisplayName,
                subtitle: senderAvatarSubtitle,
              });
            }}
            onContextMenu={(e) => {
              if (!isGroupPeerAvatar || !onOpenAvatarContextMenu) return;
              e.preventDefault();
              e.stopPropagation();
              onOpenAvatarContextMenu(e, msg.sender_uid, msg.sender_name);
            }}
            className="inline-flex shrink-0 cursor-pointer rounded-full transition hover:ring-2 hover:ring-[var(--lm-brand)]/35 focus:outline-none"
            aria-label={`查看 ${senderAvatarDisplayName} 的高清头像`}
          >
            <Avatar
              name={msg.sender_name}
              avatarHash={senderAvatarHash}
              size="sm"
              variant={conversation.conv_type === "self_chat" ? "self" : "user"}
            />
          </button>
        </Tooltip>
      ) : isGroupPeerAvatar && onMentionMember ? (
        <Tooltip label={`点击 @${msg.sender_name}`} side="top">
          <button
            type="button"
            onClick={(e) => {
              e.stopPropagation();
              onMentionMember(msg.sender_uid, msg.sender_name);
            }}
            onContextMenu={(e) => {
              if (!onOpenAvatarContextMenu) return;
              e.preventDefault();
              e.stopPropagation();
              onOpenAvatarContextMenu(e, msg.sender_uid, msg.sender_name);
            }}
            className="inline-flex shrink-0 cursor-pointer rounded-full transition hover:ring-2 hover:ring-[var(--lm-brand)]/35 focus:outline-none"
            aria-label={`@${msg.sender_name}`}
          >
            <Avatar
              name={msg.sender_name}
              avatarHash={senderAvatarHash}
              size="sm"
              variant="user"
            />
          </button>
        </Tooltip>
      ) : (
        <Avatar
          name={msg.sender_name}
          avatarHash={senderAvatarHash}
          size="sm"
          variant={conversation.conv_type === "self_chat" ? "self" : "user"}
        />
      )}

      <div
        className={`flex min-w-0 max-w-[calc(100%-44px)] flex-1 flex-col ${
          isSelf ? "items-end" : "items-start"
        }`}
      >
        {/* Group sender nickname (only on first incoming message of a merged run) */}
        {!isSelf && !groupedWithPrev && conversation.conv_type === "group" ? (
          <div className="mb-1 min-w-0 max-w-full truncate text-[11px] font-medium text-[var(--lm-text-secondary)]">
            {msg.sender_name}
          </div>
        ) : null}

        {/* Bubble container with strict narrow-window constraints */}
        <div
          className={`flex w-full min-w-0 max-w-full items-end gap-1.5 ${
            isSelf ? "flex-row-reverse" : "flex-row"
          }`}
        >
          <div
            className={`relative min-w-0 max-w-[calc(100%-44px)] sm:max-w-[78%] ${
              msg.ack_card || msg.poll_card || msg.raffle_card
                ? "w-full sm:w-auto"
                : "w-fit"
            }`}
          >
            {msg.ack_card ? (
              <div
                className={`flex min-w-0 max-w-full flex-col ${
                  isSelf ? "items-end" : "items-start"
                }`}
              >
                {msg.reply_to_id ? (
                  <div className="w-full max-w-[320px]">
                    <ReplyQuoteCard
                      replyToId={msg.reply_to_id}
                      preview={replyPreview}
                      onJump={handleReplyJump}
                    />
                  </div>
                ) : null}
                <AckNoticeCard
                  msgId={msg.msg_id}
                  body={msg.content}
                  card={msg.ack_card}
                  isSelf={isSelf}
                  metaFooter={renderMetaFooter("card")}
                  onConfirm={onConfirmAck}
                />
              </div>
            ) : msg.poll_card ? (
              <div
                className={`flex min-w-0 max-w-full flex-col ${
                  isSelf ? "items-end" : "items-start"
                }`}
              >
                {msg.reply_to_id ? (
                  <div className="w-full max-w-[340px]">
                    <ReplyQuoteCard
                      replyToId={msg.reply_to_id}
                      preview={replyPreview}
                      onJump={handleReplyJump}
                    />
                  </div>
                ) : null}
                <PollJielongCard
                  msgId={msg.msg_id}
                  card={msg.poll_card}
                  metaFooter={renderMetaFooter("card")}
                  onVote={onVotePoll}
                  onSubmitJielong={onSubmitJielong}
                  onClosePoll={onClosePoll}
                />
              </div>
            ) : msg.raffle_card ? (
              <div
                className={`flex min-w-0 max-w-full flex-col ${
                  isSelf ? "items-end" : "items-start"
                }`}
              >
                {msg.reply_to_id ? (
                  <div className="w-full max-w-[340px]">
                    <ReplyQuoteCard
                      replyToId={msg.reply_to_id}
                      preview={replyPreview}
                      onJump={handleReplyJump}
                    />
                  </div>
                ) : null}
                <LiveRaffleCard
                  msgId={msg.msg_id}
                  card={msg.raffle_card}
                  metaFooter={renderMetaFooter("card")}
                  onJoinSignup={onJoinSignupRaffle}
                  onFinalizeSignup={onFinalizeSignupRaffle}
                  onDrawBlindBox={onDrawBlindBoxLot}
                  onRevealBlindBox={onRevealBlindBoxRaffle}
                />
              </div>
            ) : msg.msg_type === "text" ? (
              (() => {
                const showTail = !groupedWithPrev;
                const radiusClass = getBubbleRadiusClass(
                  isSelf,
                  groupedWithPrev,
                  groupedWithNext,
                );
                const bubbleFilter = hasActiveWallpaper
                  ? isDark
                    ? "drop-shadow(0 0 0.75px rgba(255,255,255,0.16)) drop-shadow(0 1px 2px rgba(0,0,0,0.28))"
                    : "drop-shadow(0 0 0.75px rgba(0,0,0,0.12)) drop-shadow(0 1px 2px rgba(0,0,0,0.06))"
                  : undefined;

                return (
                  <div
                    className="relative max-w-full min-w-0"
                    style={bubbleFilter ? { filter: bubbleFilter } : undefined}
                  >
                    {showTail ? <TelegramBubbleTail isSelf={isSelf} /> : null}
                    <div
                      style={{
                        fontSize: "var(--lm-chat-font-size)",
                      }}
                      className={`relative min-w-0 max-w-full px-3.5 pt-[7px] pb-[8px] leading-[1.55] text-[var(--lm-text-primary)] ${radiusClass} ${
                        isSelf
                          ? "bg-[var(--lm-bubble-out)]"
                          : "bg-[var(--lm-bubble-in)]"
                      }`}
                    >
                      {msg.reply_to_id ? (
                        <ReplyQuoteCard
                          replyToId={msg.reply_to_id}
                          preview={replyPreview}
                          onJump={handleReplyJump}
                        />
                      ) : null}

                      <div className="flow-root [overflow-wrap:anywhere]">
                        <span className="whitespace-pre-wrap">
                          <MentionEmojiText
                            text={msg.content}
                            mentions={msg.mentions}
                            mentionAll={msg.mention_all}
                            selfUserId={selfUserId}
                            selfDisplayName={selfDisplayName}
                            peersById={peersById}
                            group={group}
                          />
                        </span>
                        <span className="relative top-[2px] float-right mt-[0.38em] -mr-1 ml-2.5 inline-flex items-end leading-none whitespace-nowrap">
                          {renderMetaFooter("inline")}
                        </span>
                      </div>
                    </div>
                  </div>
                );
              })()
            ) : msg.sticker ? (
              <div
                className={`flex min-w-0 max-w-full flex-col ${
                  isSelf ? "items-end" : "items-start"
                }`}
              >
                {msg.reply_to_id ? (
                  <div className="w-full max-w-[220px]">
                    <ReplyQuoteCard
                      replyToId={msg.reply_to_id}
                      preview={replyPreview}
                      onJump={handleReplyJump}
                    />
                  </div>
                ) : null}
                <StickerBubble
                  sticker={msg.sticker}
                  metaFooter={renderMetaFooter("sticker")}
                  onLoaded={() => onMediaLoaded(msg.msg_id)}
                  onOpenPreview={() => {
                    const idx = conversationImages.findIndex(
                      (it) => it.id === `sticker:${msg.msg_id}`,
                    );
                    if (idx >= 0) onOpenLightbox(idx);
                  }}
                />
              </div>
            ) : (
              <div
                className={`flex min-w-0 max-w-full flex-col space-y-2 ${
                  isSelf ? "items-end" : "items-start"
                }`}
              >
                {msg.msg_type === "folder" && msg.transfers.length === 0 ? (
                  <FolderSummaryCard
                    content={msg.content}
                    isSelf={isSelf}
                    showTail={!groupedWithPrev}
                    radiusClass={getBubbleRadiusClass(
                      isSelf,
                      groupedWithPrev,
                      groupedWithNext,
                    )}
                    metaFooter={renderMetaFooter("card")}
                    onOpenFile={onOpenFile}
                    onRevealFile={onRevealFile}
                  />
                ) : null}

                {msg.transfers.length === 0 && msg.msg_type !== "folder" ? (
                  <PlainFileFallbackCard
                    content={msg.content}
                    isSelf={isSelf}
                    showTail={!groupedWithPrev}
                    radiusClass={getBubbleRadiusClass(
                      isSelf,
                      groupedWithPrev,
                      groupedWithNext,
                    )}
                    metaFooter={renderMetaFooter("card")}
                  />
                ) : null}

                {msg.transfers.slice(0, 6).map((ft, ftIdx) => {
                  const visibleTransfers = msg.transfers.slice(0, 6);
                  const isLastVisible = ftIdx === visibleTransfers.length - 1;
                  const cardGroupedPrev = groupedWithPrev || ftIdx > 0;
                  const cardGroupedNext = !isLastVisible
                    ? true
                    : groupedWithNext;
                  const showCardTail = !cardGroupedPrev;
                  const cardRadiusClass = getBubbleRadiusClass(
                    isSelf,
                    cardGroupedPrev,
                    cardGroupedNext,
                  );
                  const hasLocalPath = Boolean(
                    ft.local_path && ft.local_path.trim().length > 0,
                  );
                  const canOpenLocal =
                    hasLocalPath &&
                    ft.local_exists &&
                    (ft.direction === "send" || ft.state === "done");
                  const canRevealLocal = hasLocalPath && ft.local_exists;
                  const isImageTransfer =
                    canOpenLocal &&
                    (ft.is_image ||
                      msg.msg_type === "image" ||
                      isImageName(ft.file_name));

                  if (isImageTransfer && ft.state !== "pending_manual") {
                    const lbIdx = conversationImages.findIndex(
                      (it) => it.id === ft.transfer_id,
                    );
                    return (
                      <ImageTransferCard
                        key={ft.transfer_id}
                        msg={msg}
                        transfer={ft}
                        cardRadiusClass={cardRadiusClass}
                        lbIdx={lbIdx}
                        metaFooter={renderMetaFooter("overlay")}
                        onContextMenu={onOpenMessageContextMenu}
                        onOpenLightbox={onOpenLightbox}
                        onRevealFile={onRevealFile}
                        onLoaded={onMediaLoaded}
                      />
                    );
                  }

                  return (
                    <FileTransferCard
                      key={ft.transfer_id}
                      msg={msg}
                      transfer={ft}
                      isSelf={isSelf}
                      showCardTail={showCardTail}
                      cardRadiusClass={cardRadiusClass}
                      canOpenLocal={canOpenLocal}
                      canRevealLocal={canRevealLocal}
                      live={liveProgress[ft.transfer_id]}
                      busyTransferIds={busyTransferIds}
                      promptedTransferIds={promptedTransferIds}
                      dismissedTransferIds={dismissedTransferIds}
                      metaFooter={
                        isLastVisible ? renderMetaFooter("card") : undefined
                      }
                      onContextMenu={onOpenMessageContextMenu}
                      onRunTransferAction={onRunTransferAction}
                      onAcceptTransfer={onAcceptTransfer}
                      onSaveAsPending={onSaveAsPending}
                      onRejectTransfer={onRejectTransfer}
                      onCancelTransfer={onCancelTransfer}
                      onOpenFile={onOpenFile}
                      onRevealFile={onRevealFile}
                    />
                  );
                })}

                {msg.transfers.length > 6 ? (
                  <div className="text-[11px] text-[var(--lm-text-muted)]">
                    另有 {msg.transfers.length - 6} 项，可在「传输」查看全部进度
                  </div>
                ) : null}
              </div>
            )}

            {/* Minimalist hover quick-reaction circular button outside bubble corner (never squeezes layout) */}
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                const r = e.currentTarget.getBoundingClientRect();
                onToggleFloatingReaction(msg.msg_id, {
                  left: r.left,
                  top: r.top,
                  right: r.right,
                  bottom: r.bottom,
                });
              }}
              title="添加表情评论"
              aria-label="添加表情评论"
              className={`absolute bottom-0.5 z-10 inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-[var(--lm-text-muted)] shadow-xs transition-opacity duration-150 hover:border-[var(--lm-brand)]/45 hover:text-[var(--lm-brand-text)] ${
                isSelf ? "-left-7" : "-right-7"
              } ${
                floatingReactionMsgId === msg.msg_id
                  ? "opacity-100"
                  : "opacity-0 pointer-events-none group-hover/msg:opacity-100 group-hover/msg:pointer-events-auto"
              }`}
            >
              <SmilePlus size={13} strokeWidth={1.75} />
            </button>
          </div>
        </div>

        {/* Telegram-style Reaction Capsule Badges */}
        {msg.reactions.length > 0 ? (
          <div
            className={`mt-1 flex max-w-full flex-wrap items-center gap-1 ${
              isSelf ? "justify-end" : "justify-start"
            }`}
          >
            {msg.reactions.map((rxn) => (
              <Tooltip
                key={`${msg.msg_id}-rxn-${rxn.emoji}`}
                label={rxn.reactor_names.join("、")}
                side="top"
              >
                <button
                  type="button"
                  onClick={() => void onToggleReaction(msg.msg_id, rxn.emoji)}
                  className={`inline-flex h-6 items-center gap-1 rounded-full border px-2 text-[12px] leading-none transition ${
                    rxn.reacted_by_me
                      ? "border-[var(--lm-brand)]/45 bg-[var(--lm-brand-soft)] font-medium text-[var(--lm-brand-text)]"
                      : "border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                  }`}
                >
                  <EmojiGlyph emoji={rxn.emoji} size={14} />
                  <span className="text-[11px] tabular-nums">{rxn.count}</span>
                </button>
              </Tooltip>
            ))}
          </div>
        ) : null}

        {/* Failed send retry action (only external receipt line kept outside bubble) */}
        {isSelf && msg.status === "failed" ? (
          <div className="mt-1 flex items-center gap-1 text-[11px]">
            <button
              type="button"
              onClick={() => void onRetryMessage(msg.msg_id)}
              className="inline-flex items-center gap-1 font-medium text-[#D83931] hover:underline dark:text-[#FF827D]"
            >
              <AlertCircle size={12} strokeWidth={1.75} />
              发送失败，点击重发
            </button>
          </div>
        ) : null}
      </div>
    </div>
  );
}
