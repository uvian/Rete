import { lazy, Suspense } from "react";
import type {
  ConversationDto,
  GroupDto,
  GroupReadStatusDto,
  MessageDto,
  PeerDto,
  WorkbenchSnapshotDto,
} from "../types/limes";
import { AvatarCropModal } from "./AvatarCropModal";
import {
  AvatarPreviewModal,
  type AvatarPreviewTarget,
} from "./AvatarPreviewModal";
import { ClearConversationModal } from "./ClearConversationModal";
import {
  BroadcastModal,
  CreateGroupModal,
  ForwardModal,
  GroupManageModal,
  GroupReadStatusModal,
} from "./Modals";
import { OcrResultModal, type OcrTargetRequest } from "./OcrResultModal";
import { RemoveContactModal } from "./RemoveContactModal";
import type { UnifiedSearchTab } from "./UnifiedSearchModal";

const UnifiedSearchModal = lazy(() =>
  import("./UnifiedSearchModal").then((m) => ({
    default: m.UnifiedSearchModal,
  })),
);

export function AppModals({
  snapshot,
  messagesByConv,
  activeConvId,
  broadcastOpen,
  onCloseBroadcast,
  createGroupOpen,
  onCloseCreateGroup,
  groupManageState,
  managedGroup,
  onCloseGroupManage,
  forwardMsg,
  onCloseForward,
  groupReadModal,
  onCloseGroupReadModal,
  searchModalState,
  onCloseSearchModal,
  removeContactTarget,
  onConfirmRemoveContact,
  onCloseRemoveContact,
  clearConvTarget,
  onConfirmClearConversation,
  onCloseClearConversation,
  avatarCropOpen,
  onSaveAvatar,
  onCloseAvatarCrop,
  avatarPreviewTarget,
  onPreviewAvatar,
  onCloseAvatarPreview,
  workbenchOcrTarget,
  onCloseOcrTarget,
  onInsertTextToActiveChat,
  onMentionMemberInGroup,
  onRefreshSnapshot,
  onLoadConversationMessages,
  onSelectConversation,
  onJumpToConversation,
  onJumpToDate,
  onOpenFile,
  onRevealFile,
  onNotify,
}: {
  snapshot: WorkbenchSnapshotDto;
  messagesByConv: Record<string, MessageDto[]>;
  activeConvId: string | null;
  broadcastOpen: boolean;
  onCloseBroadcast: () => void;
  createGroupOpen: boolean;
  onCloseCreateGroup: () => void;
  groupManageState: {
    groupId: string;
    tab: "profile" | "announcement" | "members";
  } | null;
  managedGroup: GroupDto | null;
  onCloseGroupManage: () => void;
  forwardMsg: MessageDto | null;
  onCloseForward: () => void;
  groupReadModal: { loading: boolean; status: GroupReadStatusDto | null } | null;
  onCloseGroupReadModal: () => void;
  searchModalState: { scope: "current" | "all"; tab: UnifiedSearchTab } | null;
  onCloseSearchModal: () => void;
  removeContactTarget: PeerDto | null;
  onConfirmRemoveContact: (
    uid: string,
    deleteChatHistory: boolean,
  ) => Promise<void>;
  onCloseRemoveContact: () => void;
  clearConvTarget: ConversationDto | null;
  onConfirmClearConversation: (conversation: ConversationDto) => Promise<void>;
  onCloseClearConversation: () => void;
  avatarCropOpen: boolean;
  onSaveAvatar: (bytes: number[], previewDataUrl: string) => Promise<void>;
  onCloseAvatarCrop: () => void;
  avatarPreviewTarget: AvatarPreviewTarget | null;
  onPreviewAvatar?: (target: AvatarPreviewTarget) => void;
  onCloseAvatarPreview: () => void;
  workbenchOcrTarget: OcrTargetRequest | null;
  onCloseOcrTarget: () => void;
  onInsertTextToActiveChat: (text: string) => void;
  onMentionMemberInGroup?: (
    convId: string,
    userId: string,
    displayName: string,
  ) => void;
  onRefreshSnapshot: () => Promise<void>;
  onLoadConversationMessages: (
    convId: string,
    markRead?: boolean,
  ) => Promise<void>;
  onSelectConversation: (
    convId: string | null,
    opts?: { switchToMessages?: boolean },
  ) => void;
  onJumpToConversation: (
    convId: string,
    targetMsgId?: string | null,
  ) => Promise<void>;
  onJumpToDate: (
    convId: string,
    year: number,
    month: number,
    day: number,
  ) => Promise<void>;
  onOpenFile: (path: string) => Promise<void>;
  onRevealFile: (path: string) => Promise<void>;
  onNotify: (message: string, tone?: "info" | "error") => void;
}) {
  return (
    <>
      {broadcastOpen ? (
        <BroadcastModal
          peers={snapshot.peers}
          onClose={onCloseBroadcast}
          onSent={onRefreshSnapshot}
          onNotify={onNotify}
        />
      ) : null}

      {createGroupOpen ? (
        <CreateGroupModal
          peers={snapshot.peers}
          onClose={onCloseCreateGroup}
          onCreated={async (grp) => {
            await onRefreshSnapshot();
            onSelectConversation(grp.conv_id, { switchToMessages: true });
            onNotify(`已创建群聊「${grp.name}」`);
          }}
          onNotify={onNotify}
        />
      ) : null}

      {groupManageState && managedGroup ? (
        <GroupManageModal
          group={managedGroup}
          selfUserId={snapshot.self_profile.user_id}
          peers={snapshot.peers}
          initialTab={groupManageState.tab}
          onClose={onCloseGroupManage}
          onPreviewAvatar={onPreviewAvatar}
          onUpdated={async () => {
            await onRefreshSnapshot();
            if (activeConvId) {
              await onLoadConversationMessages(activeConvId, false);
            }
          }}
          onMentionMember={
            onMentionMemberInGroup
              ? (userId, displayName) =>
                  onMentionMemberInGroup(
                    managedGroup.conv_id,
                    userId,
                    displayName,
                  )
              : undefined
          }
          onNotify={onNotify}
        />
      ) : null}

      {forwardMsg ? (
        <ForwardModal
          conversations={snapshot.conversations}
          msgId={forwardMsg.msg_id}
          previewText={forwardMsg.content}
          onClose={onCloseForward}
          onForwarded={(count) => {
            onNotify(`已转发给 ${count} 个会话`);
            void onRefreshSnapshot();
          }}
          onNotify={onNotify}
        />
      ) : null}

      {groupReadModal ? (
        <GroupReadStatusModal
          status={groupReadModal.status}
          loading={groupReadModal.loading}
          onClose={onCloseGroupReadModal}
        />
      ) : null}

      {searchModalState ? (
        <Suspense fallback={null}>
          <UnifiedSearchModal
            conversations={snapshot.conversations}
            peers={snapshot.peers}
            selfProfile={snapshot.self_profile}
            groups={snapshot.groups}
            messagesByConv={messagesByConv}
            activeConvId={activeConvId}
            initialScope={searchModalState.scope}
            initialTab={searchModalState.tab}
            onJumpToConversation={(cid, mid) => {
              void onJumpToConversation(cid, mid);
            }}
            onJumpToDate={onJumpToDate}
            onOpenFile={onOpenFile}
            onRevealFile={onRevealFile}
            onNotify={onNotify}
            onClose={onCloseSearchModal}
          />
        </Suspense>
      ) : null}

      {removeContactTarget ? (
        <RemoveContactModal
          peer={removeContactTarget}
          onConfirm={onConfirmRemoveContact}
          onClose={onCloseRemoveContact}
        />
      ) : null}

      {clearConvTarget ? (
        <ClearConversationModal
          conversation={clearConvTarget}
          onConfirm={onConfirmClearConversation}
          onClose={onCloseClearConversation}
        />
      ) : null}

      {avatarCropOpen ? (
        <AvatarCropModal
          displayName={snapshot.self_profile.display_name}
          onConfirm={onSaveAvatar}
          onClose={onCloseAvatarCrop}
          onNotify={onNotify}
        />
      ) : null}

      <AvatarPreviewModal
        target={avatarPreviewTarget}
        onClose={onCloseAvatarPreview}
        onNotify={onNotify}
      />

      <OcrResultModal
        target={workbenchOcrTarget}
        onClose={onCloseOcrTarget}
        onInsertToChat={onInsertTextToActiveChat}
        onNotify={onNotify}
      />
    </>
  );
}
