import { AtSign, Monitor, Smartphone } from "lucide-react";
import { CONNECTION_META, peerLabel, PRESENCE_META } from "../../lib/format";
import type { PeerDto, SelfProfileDto } from "../../types/limes";
import type { AvatarPreviewTarget } from "../AvatarPreviewModal";
import { Avatar } from "../ui/Avatar";
import { Tooltip } from "../ui/Tooltip";

export const USER_PROFILE_POPOVER_CLASS =
  "w-72 max-w-[calc(100vw-24px)] rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-4 shadow-xl";

export interface UserProfilePopoverCardProps {
  /** Colleague profile when viewing a known peer in DM or group chat. */
  peer?: PeerDto | null;
  /** Own profile when viewing self avatar. */
  selfProfile?: SelfProfileDto | null;
  /** Explicit flag selecting self card mode (with graceful fallback when `selfProfile` is omitted). */
  isSelf?: boolean;
  /** Preferred card title (e.g., DM `conversation.title` or `peerLabel(peer)`). */
  displayTitle?: string;
  /** Fallback identity when viewing a group member missing from contacts/discovery or omitted `selfProfile`. */
  fallbackUid?: string;
  fallbackName?: string;
  fallbackDepartment?: string;
  fallbackAvatarHash?: string | null;
  fallbackStatusLabel?: string;
  /** Override offline notice text (e.g., live override from DM session). */
  offlineNotice?: string | null;
  /** Close the hosting popover (invoked before opening HD avatar preview or triggering `@TA`). */
  onClose: () => void;
  /** Open the 512px HD avatar preview modal. */
  onPreviewAvatar?: (target: AvatarPreviewTarget) => void;
  /** Optional `@TA` quick action shown at the bottom when inspecting another member in a group chat. */
  onMentionMember?: (userId: string, displayName: string) => void;
  /** Explicit mention display name if distinct from `displayTitle`. */
  mentionDisplayName?: string;
}

export function UserProfilePopoverCard({
  peer = null,
  selfProfile = null,
  isSelf = false,
  displayTitle,
  fallbackUid = "",
  fallbackName = "",
  fallbackDepartment = "",
  fallbackAvatarHash = null,
  fallbackStatusLabel = "群成员 · 离线",
  offlineNotice = null,
  onClose,
  onPreviewAvatar,
  onMentionMember,
  mentionDisplayName,
}: UserProfilePopoverCardProps) {
  const renderLargeAvatar = ({
    name,
    avatarHash,
    subtitle,
    presence,
    online,
    showPresenceDot,
  }: {
    name: string;
    avatarHash: string | null;
    subtitle: string | null;
    presence?: PeerDto["presence"];
    online: boolean;
    showPresenceDot: boolean;
  }) => {
    const avatarNode = (
      <Avatar
        name={name}
        avatarHash={avatarHash}
        size="lg"
        variant="user"
        presence={presence}
        online={online}
        showPresenceDot={showPresenceDot}
      />
    );

    if (avatarHash && onPreviewAvatar) {
      return (
        <Tooltip label="查看高清头像" side="top">
          <button
            type="button"
            onClick={() => {
              onClose();
              onPreviewAvatar({
                avatarHash,
                displayName: name,
                subtitle,
              });
            }}
            className="inline-flex shrink-0 cursor-pointer rounded-full transition hover:ring-2 hover:ring-[var(--lm-brand)]/35 focus:outline-none"
            aria-label={`查看 ${name} 的高清头像`}
          >
            {avatarNode}
          </button>
        </Tooltip>
      );
    }

    return avatarNode;
  };

  if (isSelf) {
    const title =
      displayTitle || selfProfile?.display_name || fallbackName || "我";
    const department = selfProfile
      ? selfProfile.department
      : fallbackDepartment;
    const avatarHash = selfProfile
      ? selfProfile.avatar_hash
      : fallbackAvatarHash;
    const statusText = selfProfile?.status_text ?? "";

    return (
      <>
        <div className="flex items-start gap-3">
          {renderLargeAvatar({
            name: title,
            avatarHash,
            subtitle: department || null,
            presence: selfProfile?.presence ?? "online",
            online: true,
            showPresenceDot: Boolean(selfProfile),
          })}
          <div className="min-w-0 flex-1">
            <div className="truncate text-sm font-semibold text-[var(--lm-text-primary)]">
              {title}
            </div>
            {department ? (
              <div className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px] text-[var(--lm-text-muted)]">
                <span className="truncate">{department}</span>
              </div>
            ) : null}
            <div className="mt-2 flex flex-wrap items-center gap-1.5">
              {selfProfile ? (
                <span
                  className={`rounded px-1.5 py-0.5 text-[10.5px] font-medium ${PRESENCE_META[selfProfile.presence].badgeClass}`}
                >
                  {PRESENCE_META[selfProfile.presence].label}
                </span>
              ) : (
                <span className="rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[10.5px] font-medium text-[var(--lm-text-muted)]">
                  本人
                </span>
              )}
            </div>
          </div>
        </div>

        {statusText ? (
          <div className="mt-3 rounded-lg bg-[var(--lm-surface)] px-3 py-2 text-xs text-[var(--lm-text-secondary)]">
            <div className="mb-0.5 text-[10.5px] text-[var(--lm-text-muted)]">
              工作签名
            </div>
            <div className="[overflow-wrap:anywhere]">{statusText}</div>
          </div>
        ) : null}
      </>
    );
  }

  if (peer) {
    const title = displayTitle || peerLabel(peer);
    const routeMeta = peer.is_online
      ? CONNECTION_META[peer.connection_kind]
      : null;
    const effectiveOfflineNotice = offlineNotice ?? peer.offline_notice;
    const mentionName = (mentionDisplayName || title).trim();
    const previewSubtitle =
      peer.department ||
      (peer.remark && peer.remark !== peer.display_name
        ? peer.display_name
        : null);

    return (
      <>
        <div className="flex items-start gap-3">
          {renderLargeAvatar({
            name: title,
            avatarHash: peer.avatar_hash,
            subtitle: previewSubtitle,
            presence: peer.presence,
            online: peer.is_online,
            showPresenceDot: true,
          })}
          <div className="min-w-0 flex-1">
            <div className="truncate text-sm font-semibold text-[var(--lm-text-primary)]">
              {title}
            </div>
            <div className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px] text-[var(--lm-text-muted)]">
              {peer.remark && peer.remark !== peer.display_name ? (
                <span className="truncate">{peer.display_name}</span>
              ) : null}
              {peer.department ? (
                <span className="truncate">{peer.department}</span>
              ) : null}
            </div>
            <div className="mt-2 flex flex-wrap items-center gap-1.5">
              <span
                className={`rounded px-1.5 py-0.5 text-[10.5px] font-medium ${
                  peer.is_online
                    ? PRESENCE_META[peer.presence].badgeClass
                    : "bg-[var(--lm-surface)] text-[var(--lm-text-muted)]"
                }`}
              >
                {peer.is_online
                  ? PRESENCE_META[peer.presence].label
                  : "离线"}
              </span>
              {routeMeta ? (
                <span
                  className={`rounded px-1.5 py-0.5 text-[10.5px] font-medium ${routeMeta.pillClass}`}
                >
                  {routeMeta.label}
                </span>
              ) : null}
            </div>
          </div>
        </div>

        {peer.status_text ? (
          <div className="mt-3 rounded-lg bg-[var(--lm-surface)] px-3 py-2 text-xs text-[var(--lm-text-secondary)]">
            <div className="mb-0.5 text-[10.5px] text-[var(--lm-text-muted)]">
              工作签名
            </div>
            <div className="[overflow-wrap:anywhere]">{peer.status_text}</div>
          </div>
        ) : null}

        {!peer.is_online && effectiveOfflineNotice ? (
          <div className="mt-3 rounded-lg bg-[var(--lm-surface)] px-3 py-2 text-xs text-[var(--lm-text-secondary)]">
            <div className="mb-0.5 text-[10.5px] text-[var(--lm-text-muted)]">
              离线留言
            </div>
            <div className="[overflow-wrap:anywhere]">
              {effectiveOfflineNotice}
            </div>
          </div>
        ) : null}

        {peer.online_devices.length > 0 ? (
          <div className="mt-3 border-t border-[var(--lm-border-subtle)] pt-3">
            <div className="mb-1.5 text-[11px] font-medium text-[var(--lm-text-muted)]">
              在线设备（{peer.online_devices.length}）
            </div>
            <div className="space-y-1.5">
              {peer.online_devices.map((dev) => {
                const DevIcon =
                  dev.device_type === "android" ? Smartphone : Monitor;
                const devRoute = CONNECTION_META[dev.connection_kind];
                return (
                  <div
                    key={dev.device_id}
                    className="flex items-center justify-between gap-2 rounded-md bg-[var(--lm-surface)] px-2.5 py-1.5 text-xs"
                  >
                    <div className="flex min-w-0 items-center gap-2">
                      <DevIcon
                        size={13}
                        strokeWidth={1.75}
                        className="shrink-0 text-[var(--lm-text-secondary)]"
                      />
                      <span className="truncate font-medium text-[var(--lm-text-primary)]">
                        {dev.device_name}
                      </span>
                    </div>
                    <div className="flex shrink-0 items-center gap-1.5 text-[10.5px] text-[var(--lm-text-muted)] tabular-nums">
                      <span>{devRoute.shortLabel}</span>
                      {dev.rtt_ms !== null ? (
                        <span>{dev.rtt_ms}ms</span>
                      ) : null}
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        ) : null}

        {onMentionMember && peer.user_id && mentionName ? (
          <div className="mt-3 border-t border-[var(--lm-border-subtle)] pt-3">
            <button
              type="button"
              onClick={() => {
                onClose();
                onMentionMember(peer.user_id, mentionName);
              }}
              className="inline-flex h-8 w-full cursor-pointer items-center justify-center gap-1.5 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] px-3 text-xs font-medium text-[var(--lm-text-primary)] transition hover:border-[var(--lm-brand)]/45 hover:bg-[var(--lm-brand-soft)] hover:text-[var(--lm-brand-text)] focus:outline-none"
            >
              <AtSign size={14} strokeWidth={1.75} />
              <span>提及 TA</span>
            </button>
          </div>
        ) : null}
      </>
    );
  }

  // Fallback mode for group members missing from contacts/discovery (or removed DM peers)
  const fallbackTitle =
    displayTitle || fallbackName || fallbackUid.slice(0, 10) || "群成员";
  const mentionName = (mentionDisplayName || fallbackName || fallbackTitle).trim();

  return (
    <>
      <div className="flex items-start gap-3">
        {renderLargeAvatar({
          name: fallbackTitle,
          avatarHash: fallbackAvatarHash,
          subtitle: fallbackDepartment || null,
          online: false,
          showPresenceDot: true,
        })}
        <div className="min-w-0 flex-1">
          <div className="truncate text-sm font-semibold text-[var(--lm-text-primary)]">
            {fallbackTitle}
          </div>
          {fallbackDepartment ? (
            <div className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px] text-[var(--lm-text-muted)]">
              <span className="truncate">{fallbackDepartment}</span>
            </div>
          ) : null}
          <div className="mt-2 flex flex-wrap items-center gap-1.5">
            <span className="rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[10.5px] font-medium text-[var(--lm-text-muted)]">
              {fallbackStatusLabel}
            </span>
          </div>
        </div>
      </div>

      {onMentionMember && fallbackUid && mentionName ? (
        <div className="mt-3 border-t border-[var(--lm-border-subtle)] pt-3">
          <button
            type="button"
            onClick={() => {
              onClose();
              onMentionMember(fallbackUid, mentionName);
            }}
            className="inline-flex h-8 w-full cursor-pointer items-center justify-center gap-1.5 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] px-3 text-xs font-medium text-[var(--lm-text-primary)] transition hover:border-[var(--lm-brand)]/45 hover:bg-[var(--lm-brand-soft)] hover:text-[var(--lm-brand-text)] focus:outline-none"
          >
            <AtSign size={14} strokeWidth={1.75} />
            <span>提及 TA</span>
          </button>
        </div>
      ) : null}
    </>
  );
}
