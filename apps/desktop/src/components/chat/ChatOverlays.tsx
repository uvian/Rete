import type { RefObject } from "react";
import type {
  ConversationDto,
  CustomStickerDto,
  DroppedItemInfoDto,
  MessageDto,
  PollMode,
  QuickPhraseDto,
} from "../../types/limes";
import {
  CreatePollModal,
  CreateRaffleModal,
  type CreateRaffleSubmitPayload,
} from "../CollabCards";
import { EmojiStickerPicker } from "../EmojiStickerPicker";
import { ImageLightbox, type LightboxImageItem } from "../ImageLightbox";
import { DropConfirmModal } from "../Modals";
import { OcrResultModal, type OcrTargetRequest } from "../OcrResultModal";
import { QuickPhrasePopover } from "../QuickPhrasePopover";
import {
  FloatingReactionPopover,
  QuickReactionCapsule,
} from "../ReactionPickerBar";
import { ContextMenu, type ContextMenuGroup } from "../ui/ContextMenu";
import type { MessageContextMenuState } from "./buildMessageContextMenu";

export function ChatMainModals({
  conversation,
  pendingDropItems,
  onCancelDrop,
  onConfirmDrop,
  lightboxIndex,
  conversationImages,
  activeBurnLightboxItem,
  onCloseLightbox,
  onRevealFile,
  ocrTarget,
  onSetOcrTarget,
  onInsertEmojiAtCursor,
  onNotify,
}: {
  conversation: ConversationDto;
  pendingDropItems: DroppedItemInfoDto[] | null;
  onCancelDrop: () => void;
  onConfirmDrop: (paths: string[]) => Promise<void>;
  lightboxIndex: number | null;
  conversationImages: LightboxImageItem[];
  activeBurnLightboxItem: LightboxImageItem | null;
  onCloseLightbox: () => void;
  onRevealFile: (path: string) => Promise<void>;
  ocrTarget: OcrTargetRequest | null;
  onSetOcrTarget: (req: OcrTargetRequest | null) => void;
  onInsertEmojiAtCursor: (text: string) => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}) {
  return (
    <>
      {pendingDropItems ? (
        <DropConfirmModal
          targetTitle={conversation.title}
          items={pendingDropItems}
          onCancel={onCancelDrop}
          onConfirm={() => onConfirmDrop(pendingDropItems.map((i) => i.path))}
        />
      ) : null}

      {activeBurnLightboxItem ? (
        <ImageLightbox
          key={activeBurnLightboxItem.id}
          items={[activeBurnLightboxItem]}
          initialIndex={0}
          onClose={onCloseLightbox}
          onRevealFile={onRevealFile}
          onRequestOcr={(req) => onSetOcrTarget(req)}
          onNotify={onNotify}
        />
      ) : lightboxIndex !== null && conversationImages.length > 0 ? (
        <ImageLightbox
          items={conversationImages}
          initialIndex={lightboxIndex}
          onClose={onCloseLightbox}
          onRevealFile={onRevealFile}
          onRequestOcr={(req) => onSetOcrTarget(req)}
          onNotify={onNotify}
        />
      ) : null}

      <OcrResultModal
        target={ocrTarget}
        onClose={() => onSetOcrTarget(null)}
        onInsertToChat={onInsertEmojiAtCursor}
        onNotify={onNotify}
      />
    </>
  );
}

export function ChatSidePopovers({
  conversation,
  emojiPickerOpen,
  emojiBtnRef,
  customStickers,
  uploadingSticker,
  onCloseEmojiPicker,
  onInsertEmojiAtCursor,
  onSendStickerClick,
  onUploadSticker,
  onDeleteSticker,
  onReorderStickers,
  phrasePopoverOpen,
  phraseBtnRef,
  quickPhrases,
  onClosePhrasePopover,
  onUseQuickPhrase,
  onOpenManagePhrases,
  createPollOpen,
  onCloseCreatePoll,
  onSendPollCard,
  createRaffleOpen,
  onCloseCreateRaffle,
  onSendRaffleCard,
  replyTo,
  onClearReplyAfterCard,
  floatingReaction,
  messagesById,
  onToggleReaction,
  onCloseFloatingReaction,
  msgContextMenu,
  contextMenuMsg,
  msgContextMenuGroups,
  contextReactionExpanded,
  onToggleContextReactionExpand,
  onCloseContextMenu,
}: {
  conversation: ConversationDto;
  emojiPickerOpen: boolean;
  emojiBtnRef: RefObject<HTMLButtonElement | null>;
  customStickers: CustomStickerDto[];
  uploadingSticker: boolean;
  onCloseEmojiPicker: () => void;
  onInsertEmojiAtCursor: (text: string) => void;
  onSendStickerClick: (sticker: CustomStickerDto) => Promise<void>;
  onUploadSticker: () => Promise<void>;
  onDeleteSticker: (stickerId: string) => Promise<void>;
  onReorderStickers: (orderedIds: string[]) => Promise<void>;
  phrasePopoverOpen: boolean;
  phraseBtnRef: RefObject<HTMLButtonElement | null>;
  quickPhrases: QuickPhraseDto[];
  onClosePhrasePopover: () => void;
  onUseQuickPhrase: (phraseId: string) => void;
  onOpenManagePhrases: () => void;
  createPollOpen: boolean;
  onCloseCreatePoll: () => void;
  onSendPollCard: (payload: {
    convId: string;
    mode: PollMode;
    title: string;
    description: string;
    options: string[];
    replyToId: string | null;
  }) => Promise<void>;
  createRaffleOpen: boolean;
  onCloseCreateRaffle: () => void;
  onSendRaffleCard: (
    payload: CreateRaffleSubmitPayload & { replyToId?: string | null },
  ) => Promise<void>;
  replyTo: MessageDto | null;
  onClearReplyAfterCard: () => void;
  floatingReaction: {
    msgId: string;
    rect: { left: number; top: number; right: number; bottom: number };
  } | null;
  messagesById: Map<string, MessageDto>;
  onToggleReaction: (msgId: string, emoji: string) => Promise<void>;
  onCloseFloatingReaction: () => void;
  msgContextMenu: MessageContextMenuState | null;
  contextMenuMsg: MessageDto | null;
  msgContextMenuGroups: ContextMenuGroup[];
  contextReactionExpanded: boolean;
  onToggleContextReactionExpand: () => void;
  onCloseContextMenu: () => void;
}) {
  return (
    <>
      <EmojiStickerPicker
        open={emojiPickerOpen}
        anchorRef={emojiBtnRef}
        stickers={customStickers}
        uploadingSticker={uploadingSticker}
        onClose={onCloseEmojiPicker}
        onSelectEmoji={onInsertEmojiAtCursor}
        onSelectSticker={(st) => void onSendStickerClick(st)}
        onUploadSticker={onUploadSticker}
        onDeleteSticker={onDeleteSticker}
        onReorderStickers={onReorderStickers}
      />

      <QuickPhrasePopover
        open={phrasePopoverOpen}
        anchorRef={phraseBtnRef}
        phrases={quickPhrases}
        onClose={onClosePhrasePopover}
        onSelect={(phrase) => {
          onInsertEmojiAtCursor(phrase.content);
          onUseQuickPhrase(phrase.phrase_id);
        }}
        onOpenManage={onOpenManagePhrases}
      />

      {createPollOpen ? (
        <CreatePollModal
          targetTitle={conversation.title}
          onClose={onCloseCreatePoll}
          onSubmit={async (payload) => {
            await onSendPollCard({
              convId: conversation.conv_id,
              mode: payload.mode,
              title: payload.title,
              description: payload.description,
              options: payload.options,
              replyToId: replyTo?.msg_id ?? null,
            });
            onClearReplyAfterCard();
          }}
        />
      ) : null}

      {createRaffleOpen ? (
        <CreateRaffleModal
          fixedConvId={conversation.conv_id}
          fixedTargetTitle={conversation.title}
          onClose={onCloseCreateRaffle}
          onSubmit={async (payload) => {
            await onSendRaffleCard({
              ...payload,
              replyToId: replyTo?.msg_id ?? null,
            });
            onClearReplyAfterCard();
          }}
        />
      ) : null}

      <FloatingReactionPopover
        open={floatingReaction !== null}
        anchorRect={floatingReaction?.rect ?? null}
        reactedByMeEmojis={
          new Set(
            (floatingReaction
              ? (messagesById.get(floatingReaction.msgId)?.reactions ?? [])
              : []
            )
              .filter((r) => r.reacted_by_me)
              .map((r) => r.emoji),
          )
        }
        onPick={(emoji) => {
          if (floatingReaction) {
            void onToggleReaction(floatingReaction.msgId, emoji);
          }
        }}
        onClose={onCloseFloatingReaction}
      />

      <ContextMenu
        open={msgContextMenu !== null && contextMenuMsg !== null}
        x={msgContextMenu?.x ?? 0}
        y={msgContextMenu?.y ?? 0}
        groups={msgContextMenuGroups}
        headerSlot={
          contextMenuMsg &&
          !contextMenuMsg.burn_card &&
          contextMenuMsg.status !== "recalled" &&
          contextMenuMsg.msg_type !== "system" ? (
            <QuickReactionCapsule
              reactedByMeEmojis={
                new Set(
                  contextMenuMsg.reactions
                    .filter((r) => r.reacted_by_me)
                    .map((r) => r.emoji),
                )
              }
              expanded={contextReactionExpanded}
              onToggleExpand={onToggleContextReactionExpand}
              onPick={(emoji) => {
                const mid = contextMenuMsg.msg_id;
                onCloseContextMenu();
                void onToggleReaction(mid, emoji);
              }}
            />
          ) : null
        }
        onClose={onCloseContextMenu}
      />
    </>
  );
}
