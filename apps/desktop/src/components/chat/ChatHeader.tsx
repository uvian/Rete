import type { RefObject } from "react";
import {
  ChevronLeft,
  FolderOpen,
  Image as ImageIcon,
  Info,
  Pin,
  RotateCcw,
  Search,
  Upload,
  Users,
} from "lucide-react";
import { WALLPAPER_PRESETS } from "../../lib/appearance";
import { PRESENCE_META } from "../../lib/format";
import { useConversationTyping } from "../../stores/typingStore";
import type {
  ConversationDto,
  GroupDto,
  MessageDto,
  PeerDto,
} from "../../types/limes";
import { AnchoredPopover } from "../ui/AnchoredPopover";
import { Avatar } from "../ui/Avatar";
import type { AvatarPreviewTarget } from "../AvatarPreviewModal";
import { EmojiText } from "../ui/EmojiGlyph";
import { Tooltip } from "../ui/Tooltip";
import { formatTypingLabel, TypingDots } from "../ui/TypingDots";
import type { UnifiedSearchTab } from "../UnifiedSearchModal";
import {
  USER_PROFILE_POPOVER_CLASS,
  UserProfilePopoverCard,
} from "./UserProfilePopoverCard";

interface ChatHeaderProps {
  conversation: ConversationDto;
  peer: PeerDto | null;
  group: GroupDto | null;
  offlineBannerText: string | null;
  latestAnnouncementMsg: MessageDto | null;
  announcementExpanded: boolean;
  onToggleAnnouncementExpanded: () => void;
  isDark: boolean;
  effectiveWallpaper: string;
  convWallpaperOverride: string | null;
  wallpaperBusy: boolean;
  isHistoryWindow: boolean;
  showBackButton: boolean;
  onBack?: () => void;
  peerPopoverOpen: boolean;
  onTogglePeerPopover: () => void;
  onClosePeerPopover: () => void;
  peerAvatarBtnRef: RefObject<HTMLButtonElement | null>;
  wallpaperPopoverOpen: boolean;
  onToggleWallpaperPopover: () => void;
  onCloseWallpaperPopover: () => void;
  wallpaperBtnRef: RefObject<HTMLButtonElement | null>;
  onUpdateConvWallpaper: (
    convId: string,
    wallpaperRef: string | null,
  ) => Promise<boolean>;
  onPickConvWallpaperImage: () => Promise<void>;
  onOpenGroupManage: (tab: "profile" | "announcement" | "members") => void;
  onOpenGroupReadStatus: (groupId: string, msgId: string) => void;
  onOpenChatSearch: (initialTab?: UnifiedSearchTab) => void;
  onPreviewAvatar?: (target: AvatarPreviewTarget) => void;
  onReturnToLatest?: (convId: string) => Promise<void>;
}

export function ChatHeader({
  conversation,
  peer,
  group,
  offlineBannerText,
  latestAnnouncementMsg,
  announcementExpanded,
  onToggleAnnouncementExpanded,
  isDark,
  effectiveWallpaper,
  convWallpaperOverride,
  wallpaperBusy,
  isHistoryWindow,
  showBackButton,
  onBack,
  peerPopoverOpen,
  onTogglePeerPopover,
  onClosePeerPopover,
  peerAvatarBtnRef,
  wallpaperPopoverOpen,
  onToggleWallpaperPopover,
  onCloseWallpaperPopover,
  wallpaperBtnRef,
  onUpdateConvWallpaper,
  onPickConvWallpaperImage,
  onOpenGroupManage,
  onOpenGroupReadStatus,
  onOpenChatSearch,
  onPreviewAvatar,
  onReturnToLatest,
}: ChatHeaderProps) {
  const typingUsers = useConversationTyping(conversation.conv_id);
  const headerTypingLabel = formatTypingLabel(
    typingUsers,
    conversation.conv_type === "group",
  );

  return (
    <>
      {/* Pure 48px app chat header (caption controls live in dedicated top window strip) */}
      <header className="relative z-20 flex h-12 shrink-0 items-center justify-between gap-2 border-b border-[var(--lm-divider)] bg-[var(--lm-sidebar-bg)] px-3 sm:px-5">
        <div className="flex min-w-0 flex-1 items-center gap-2.5">
          {showBackButton && onBack ? (
            <Tooltip label="返回会话列表" side="bottom">
              <button
                type="button"
                onClick={onBack}
                className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                aria-label="返回会话列表"
              >
                <ChevronLeft size={18} strokeWidth={1.75} />
              </button>
            </Tooltip>
          ) : null}

          {conversation.conv_type === "dm" && peer ? (
            <div className="relative shrink-0">
              <Tooltip
                label="查看状态与连接详情"
                side="bottom"
                disabled={peerPopoverOpen}
              >
                <button
                  ref={peerAvatarBtnRef}
                  type="button"
                  onClick={onTogglePeerPopover}
                  aria-label="查看联系人状态与连接详情"
                  aria-expanded={peerPopoverOpen}
                  className="inline-flex rounded-full transition hover:ring-2 hover:ring-[var(--lm-brand)]/25 focus:outline-none"
                >
                  <Avatar
                    name={conversation.title}
                    avatarHash={peer.avatar_hash}
                    size="sm"
                    variant="user"
                    presence={peer.presence}
                    online={peer.is_online}
                    showPresenceDot
                  />
                </button>
              </Tooltip>

              <AnchoredPopover
                open={peerPopoverOpen}
                anchorRef={peerAvatarBtnRef}
                onClose={onClosePeerPopover}
                side="bottom"
                align="start"
                ariaLabel="联系人状态详情"
                className={USER_PROFILE_POPOVER_CLASS}
              >
                <UserProfilePopoverCard
                  peer={peer}
                  displayTitle={conversation.title}
                  offlineNotice={offlineBannerText}
                  onClose={onClosePeerPopover}
                  onPreviewAvatar={onPreviewAvatar}
                />
              </AnchoredPopover>
            </div>
          ) : (
            conversation.conv_type === "group" &&
            (group?.avatar_hash ?? conversation.avatar_hash) &&
            onPreviewAvatar ? (
              <Tooltip label="查看群头像" side="bottom">
                <button
                  type="button"
                  onClick={() =>
                    onPreviewAvatar({
                      avatarHash: (group?.avatar_hash ?? conversation.avatar_hash)!,
                      displayName: conversation.title,
                      subtitle: group?.description || null,
                    })
                  }
                  aria-label="查看群头像"
                  className="inline-flex shrink-0 rounded-full transition hover:ring-2 hover:ring-[var(--lm-brand)]/25 focus:outline-none"
                >
                  <Avatar
                    name={conversation.title}
                    avatarHash={group?.avatar_hash ?? conversation.avatar_hash ?? null}
                    size="sm"
                    variant="group"
                    online
                  />
                </button>
              </Tooltip>
            ) : (
              <Avatar
                name={conversation.title}
                avatarHash={
                  conversation.conv_type === "group"
                    ? (group?.avatar_hash ?? conversation.avatar_hash ?? null)
                    : null
                }
                size="sm"
                variant={
                  conversation.conv_type === "self_chat" ? "self" : "group"
                }
                online={conversation.conv_type === "self_chat"}
              />
            )
          )}

          <div className="flex min-w-0 flex-1 flex-col justify-center select-none">
            <div className="flex h-5 min-w-0 items-center gap-2">
              <h1 className="truncate text-[14px] leading-5 font-semibold text-[var(--lm-text-primary)]">
                {conversation.title}
              </h1>

              {headerTypingLabel ? (
                <span
                  aria-live="polite"
                  className="inline-flex shrink-0 items-center gap-1.5 rounded-full bg-[var(--lm-brand-soft)] px-2 py-0.5 text-[11px] leading-4 font-medium text-[var(--lm-brand-text)]"
                >
                  <TypingDots />
                  <span className="max-w-[160px] truncate">{headerTypingLabel}</span>
                </span>
              ) : conversation.conv_type === "group" && group ? (
                <span className="shrink-0 text-xs text-[var(--lm-text-muted)] tabular-nums">
                  ({group.members.length})
                </span>
              ) : conversation.conv_type === "dm" && peer ? (
                <span
                  className={`shrink-0 rounded px-1.5 py-0.5 text-[10.5px] leading-4 font-medium ${
                    peer.is_online
                      ? PRESENCE_META[peer.presence].badgeClass
                      : "bg-[var(--lm-surface)] text-[var(--lm-text-muted)]"
                  }`}
                >
                  {peer.is_online
                    ? PRESENCE_META[peer.presence].label
                    : "离线"}
                </span>
              ) : null}
            </div>
            {conversation.conv_type === "group" && group?.description ? (
              <button
                type="button"
                onClick={() => onOpenGroupManage("profile")}
                title={group.description}
                className="truncate text-left text-[11px] leading-3.5 text-[var(--lm-text-muted)] transition hover:text-[var(--lm-text-secondary)]"
              >
                {group.description}
              </button>
            ) : null}
          </div>
        </div>

        {/* Pure borderless ghost header actions (zero OS chrome mixed in) */}
        <div className="flex h-full shrink-0 items-center gap-0.5">
          {conversation.conv_type === "group" && group ? (
            <>
              <Tooltip label="群资料" side="bottom">
                <button
                  type="button"
                  onClick={() => onOpenGroupManage("profile")}
                  className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  aria-label="群资料"
                >
                  <Info size={16} strokeWidth={1.75} />
                </button>
              </Tooltip>
              <Tooltip label="群公告" side="bottom">
                <button
                  type="button"
                  onClick={() => onOpenGroupManage("announcement")}
                  className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  aria-label="群公告"
                >
                  <Pin size={16} strokeWidth={1.75} />
                </button>
              </Tooltip>
              <Tooltip label="群成员" side="bottom">
                <button
                  type="button"
                  onClick={() => onOpenGroupManage("members")}
                  className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  aria-label="群成员"
                >
                  <Users size={16} strokeWidth={1.75} />
                </button>
              </Tooltip>
              <div className="mx-1 h-4 w-px bg-[var(--lm-border)]" />
            </>
          ) : null}

          <Tooltip label="查找聊天记录" shortcut="Ctrl+F" side="bottom">
            <button
              type="button"
              onClick={() => onOpenChatSearch("all")}
              className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              aria-label="查找聊天记录"
            >
              <Search size={16} strokeWidth={1.75} />
            </button>
          </Tooltip>

          <Tooltip label="会话文件与图片" side="bottom">
            <button
              type="button"
              onClick={() => onOpenChatSearch("files")}
              className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              aria-label="会话文件与图片"
            >
              <FolderOpen size={16} strokeWidth={1.75} />
            </button>
          </Tooltip>

          <div className="relative">
            <Tooltip
              label="本会话聊天背景"
              side="bottom"
              disabled={wallpaperPopoverOpen}
            >
              <button
                ref={wallpaperBtnRef}
                type="button"
                onClick={onToggleWallpaperPopover}
                className={`inline-flex h-8 w-8 items-center justify-center rounded-md transition ${
                  wallpaperPopoverOpen
                    ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                    : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                }`}
                aria-label="本会话聊天背景"
                aria-expanded={wallpaperPopoverOpen}
              >
                <ImageIcon size={16} strokeWidth={1.75} />
              </button>
            </Tooltip>

            <AnchoredPopover
              open={wallpaperPopoverOpen}
              anchorRef={wallpaperBtnRef}
              onClose={onCloseWallpaperPopover}
              side="bottom"
              align="end"
              ariaLabel="当前会话背景"
              className="w-64 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-3 shadow-xl"
            >
              <div className="mb-2 flex items-center justify-between gap-2">
                <span className="text-xs font-semibold text-[var(--lm-text-primary)]">
                  当前会话背景
                </span>
                {convWallpaperOverride !== null ? (
                  <button
                    type="button"
                    disabled={wallpaperBusy}
                    onClick={() =>
                      void onUpdateConvWallpaper(conversation.conv_id, null)
                    }
                    className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--lm-brand-text)] hover:underline disabled:opacity-45"
                  >
                    <RotateCcw size={11} strokeWidth={1.75} />
                    跟随全局
                  </button>
                ) : (
                  <span className="text-[10px] text-[var(--lm-text-muted)]">
                    当前跟随全局
                  </span>
                )}
              </div>

              <div className="grid grid-cols-3 gap-1.5">
                {WALLPAPER_PRESETS.map((preset) => {
                  const active = effectiveWallpaper === preset.id;
                  return (
                    <button
                      key={preset.id}
                      type="button"
                      disabled={wallpaperBusy}
                      onClick={() =>
                        void onUpdateConvWallpaper(
                          conversation.conv_id,
                          preset.id,
                        )
                      }
                      className={`group flex min-w-0 flex-col items-center gap-1 rounded-lg border p-1 transition disabled:opacity-45 ${
                        active
                          ? "border-[var(--lm-brand)] bg-[var(--lm-brand-soft)]"
                          : "border-[var(--lm-border)] hover:bg-[var(--lm-surface)]"
                      }`}
                    >
                      <span
                        style={
                          isDark ? preset.previewDark : preset.previewLight
                        }
                        className="h-9 w-full rounded border border-[var(--lm-border-subtle)]"
                      />
                      <span className="max-w-full truncate text-[10px] text-[var(--lm-text-secondary)]">
                        {preset.label}
                      </span>
                    </button>
                  );
                })}
              </div>

              <div className="mt-2.5 border-t border-[var(--lm-border-subtle)] pt-2.5">
                <button
                  type="button"
                  disabled={wallpaperBusy}
                  onClick={() => void onPickConvWallpaperImage()}
                  className="inline-flex h-8 w-full items-center justify-center gap-1.5 rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] text-xs font-medium text-[var(--lm-text-primary)] transition hover:bg-[var(--lm-hover)] disabled:opacity-45"
                >
                  <Upload size={13} strokeWidth={1.75} />
                  {wallpaperBusy ? "导入中..." : "选择本地图片..."}
                </button>
              </div>
            </AnchoredPopover>
          </div>
        </div>
      </header>

      {/* Pinned Group Announcement Strip */}
      {conversation.conv_type === "group" && group && group.announcement ? (
        <div className="relative z-10 shrink-0 border-b border-[var(--lm-border-subtle)] bg-[var(--lm-brand-soft)] px-3 py-2 sm:px-5">
          <div className="flex items-start justify-between gap-3">
            <div
              className="flex min-w-0 flex-1 cursor-pointer items-start gap-2"
              onClick={onToggleAnnouncementExpanded}
            >
              <Pin
                size={13}
                strokeWidth={1.75}
                className="mt-0.5 shrink-0 text-[var(--lm-brand-text)]"
              />
              <div className="min-w-0 flex-1 text-xs text-[var(--lm-text-primary)]">
                <span className="mr-1.5 font-medium text-[var(--lm-brand-text)]">
                  群公告
                </span>
                <span
                  className={
                    announcementExpanded
                      ? "whitespace-pre-wrap [overflow-wrap:anywhere]"
                      : "line-clamp-1"
                  }
                >
                  <EmojiText text={group.announcement} />
                </span>
              </div>
            </div>
            <div className="flex shrink-0 items-center gap-3 text-[11px]">
              {latestAnnouncementMsg ? (
                <button
                  type="button"
                  onClick={() =>
                    onOpenGroupReadStatus(
                      group.group_id,
                      latestAnnouncementMsg.msg_id,
                    )
                  }
                  className="font-medium text-[var(--lm-brand-text)] hover:underline"
                >
                  已读名单
                </button>
              ) : null}
              <button
                type="button"
                onClick={() => onOpenGroupManage("announcement")}
                className="text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
              >
                编辑
              </button>
            </div>
          </div>
        </div>
      ) : null}

      {/* Pre-synced Offline Notice Strip */}
      {offlineBannerText ? (
        <div className="relative z-10 min-w-0 shrink-0 border-b border-[var(--lm-border-subtle)] bg-[#FFF7EB] px-3 py-2 text-xs whitespace-pre-wrap [overflow-wrap:anywhere] text-[#A85500] sm:px-5 dark:bg-[#3A2B18] dark:text-[#FFBE73]">
          <span className="font-medium">对方离线留言：</span>
          {offlineBannerText}
        </div>
      ) : null}

      {/* History Date/Search Jump Strip */}
      {isHistoryWindow && onReturnToLatest ? (
        <div className="relative z-10 flex shrink-0 items-center justify-between gap-2 border-b border-[var(--lm-border-subtle)] bg-[var(--lm-brand-soft)] px-3 py-1.5 text-xs text-[var(--lm-text-primary)] sm:px-5">
          <span className="truncate">正在查看历史聊天记录片段</span>
          <button
            type="button"
            onClick={() => void onReturnToLatest(conversation.conv_id)}
            className="shrink-0 font-medium text-[var(--lm-brand-text)] hover:underline"
          >
            回到最新消息
          </button>
        </div>
      ) : null}
    </>
  );
}
