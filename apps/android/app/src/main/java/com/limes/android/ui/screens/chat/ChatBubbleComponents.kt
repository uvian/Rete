package com.limes.android.ui.screens.chat

import android.graphics.Bitmap
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.BrokenImage
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.SaveAlt
import androidx.compose.material.icons.rounded.Whatshot
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.limes.android.core.AndroidTransferCardKind
import com.limes.android.core.BurnMeta
import com.limes.android.core.CardParser
import com.limes.android.core.CollabCard
import com.limes.android.core.FileUriHelper
import com.limes.android.core.GroupFileMeta
import com.limes.android.core.MentionHelper
import com.limes.android.core.MentionsMeta
import com.limes.android.core.ResolvedMessageTransfer
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.classifyAndroidTransferCard
import com.limes.android.core.formatReplyPreview
import com.limes.android.ffi.FfiMessage
import com.limes.android.ffi.FfiMessageReaction
import com.limes.android.ffi.FfiMessageStatus
import com.limes.android.ffi.FfiMessageType
import com.limes.android.ffi.FfiPeerInfo
import com.limes.android.ffi.FfiTransferDirection
import com.limes.android.ffi.FfiTransferState
import com.limes.android.ui.components.AvatarBadge
import com.limes.android.ui.components.SafeBitmapLoader
import com.limes.android.ui.components.formatBytes
import com.limes.android.ui.components.formatClockTime
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

internal fun messageContentType(msg: FfiMessage): String = when {
    msg.status == FfiMessageStatus.RECALLED -> "recalled"
    msg.msgType == FfiMessageType.SYSTEM -> "system"
    BurnMeta.hasBurnMarker(msg.extraJson) -> "burn"
    msg.msgType == FfiMessageType.IMAGE -> "image"
    msg.msgType == FfiMessageType.FILE || msg.msgType == FfiMessageType.FOLDER -> "file"
    !msg.extraJson.isNullOrBlank() -> "card"
    else -> "text"
}

@OptIn(ExperimentalFoundationApi::class, ExperimentalLayoutApi::class)
@Composable
internal fun ChatMessageRow(
    msg: FfiMessage,
    isMine: Boolean,
    isSelfChat: Boolean,
    isHighlighted: Boolean,
    maxBubbleWidth: Dp,
    showSenderName: Boolean,
    senderName: String,
    senderAvatarHash: String?,
    selfUid: String,
    peersById: Map<String, FfiPeerInfo>,
    isGroup: Boolean,
    groupMemberNames: Collection<String> = emptyList(),
    groupReadCount: Int,
    groupTargetCount: Int,
    transferView: ResolvedMessageTransfer?,
    groupFileMeta: GroupFileMeta?,
    autoLimitBytes: Long,
    isTransferBusy: Boolean,
    isCardBusy: Boolean,
    quotedMessage: FfiMessage?,
    quotedSenderName: String?,
    reactions: List<FfiMessageReaction>,
    onTapQuote: () -> Unit,
    onTapFailedRetry: () -> Unit,
    onLongPress: () -> Unit,
    onOpenImage: (path: String, title: String) -> Unit,
    onOpenFile: (path: String) -> Unit,
    onSaveFile: ((path: String, fileName: String) -> Unit)? = null,
    isSavingFile: Boolean = false,
    onPullTransfer: (transferId: String) -> Unit,
    onPauseTransfer: (transferId: String) -> Unit,
    onResumeTransfer: (transferId: String) -> Unit,
    onCancelTransfer: (transferId: String) -> Unit,
    onTapReaction: (emoji: String) -> Unit,
    onTapGroupRead: () -> Unit,
    onCardAck: () -> Unit,
    onCardVote: (List<String>) -> Unit,
    onCardJielong: (String) -> Unit,
    onCardClosePoll: () -> Unit,
    onRaffleAction: (mode: String) -> Unit,
    onRaffleHostDraw: (mode: String) -> Unit,
    burnNowMs: Long = System.currentTimeMillis(),
    isBurnBusy: Boolean = false,
    onRevealBurnText: () -> Unit = {},
    onOpenBurnImage: () -> Unit = {},
    onBurnNow: () -> Unit = {},
    onClickAvatar: (() -> Unit)? = null,
    onLongPressAvatar: (() -> Unit)? = null,
    onTapReadReceipt: (() -> Unit)? = null,
) {
    val colors = MaterialTheme.reteColors
    val isRecalled = msg.status == FfiMessageStatus.RECALLED
    val burnMeta = remember(msg.extraJson) { BurnMeta.parse(msg.extraJson) }
    val isBurnMessage = burnMeta != null || BurnMeta.hasBurnMarker(msg.extraJson)
    val parsedCard = remember(msg.extraJson, selfUid) {
        if (isBurnMessage) null else CardParser.parse(msg.extraJson, selfUid)
    }

    if (isRecalled) {
        Box(modifier = Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
            Text(
                text = if (isMine) "你撤回了一条消息" else "${senderName}撤回了一条消息",
                style = MaterialTheme.typography.labelSmall,
                fontStyle = FontStyle.Italic,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        return
    }

    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = if (isMine) Arrangement.End else Arrangement.Start,
        verticalAlignment = Alignment.Top,
    ) {
        if (!isMine) {
            val avatarMod = if (onClickAvatar != null || (isGroup && onLongPressAvatar != null)) {
                Modifier
                    .clip(CircleShape)
                    .combinedClickable(
                        onClick = { onClickAvatar?.invoke() },
                        onLongClick = if (isGroup) onLongPressAvatar else null,
                    )
            } else {
                Modifier
            }
            AvatarBadge(
                name = senderName,
                seed = msg.senderUid,
                size = 34.dp,
                avatarHash = senderAvatarHash,
                isOnline = true,
                modifier = avatarMod,
            )
            Spacer(modifier = Modifier.width(8.dp))
        }

        Column(
            horizontalAlignment = if (isMine) Alignment.End else Alignment.Start,
            verticalArrangement = Arrangement.spacedBy(4.dp),
            modifier = Modifier.weight(1f, fill = false),
        ) {
            if (showSenderName) {
                Text(
                    text = senderName,
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(start = 2.dp),
                )
            }

            // Bubble content
            val bubbleBg = if (isMine) colors.bubbleOutgoing else colors.bubbleIncoming
            val bubbleFg = if (isMine) colors.bubbleOutgoingText else colors.bubbleIncomingText
            val border = when {
                isHighlighted -> BorderStroke(1.5.dp, MaterialTheme.colorScheme.primary)
                isMine -> null
                else -> BorderStroke(0.5.dp, colors.bubbleIncomingBorder)
            }

            val isLocalImageBubble = (
                msg.msgType == FfiMessageType.IMAGE &&
                    transferView != null &&
                    transferView.localExists &&
                    transferView.primary.localPath.isNotBlank()
                ) || (
                msg.msgType == FfiMessageType.FILE &&
                    transferView?.displayState == FfiTransferState.DONE &&
                    transferView.localExists &&
                    FileUriHelper.isImageFilename(transferView.displayFileName) &&
                    transferView.primary.localPath.isNotBlank()
                )
            val isMediaOnlyBubble = msg.replyToId == null &&
                !isBurnMessage &&
                (parsedCard is CollabCard.Sticker || isLocalImageBubble)

            Surface(
                shape = RoundedCornerShape(
                    topStart = if (isMine) 14.dp else 4.dp,
                    topEnd = if (isMine) 4.dp else 14.dp,
                    bottomStart = 14.dp,
                    bottomEnd = 14.dp,
                ),
                color = bubbleBg,
                border = border,
                modifier = Modifier
                    .widthIn(max = maxBubbleWidth)
                    .combinedClickable(
                        onClick = {},
                        onLongClick = onLongPress,
                    ),
            ) {
                if (isMediaOnlyBubble) {
                    val mediaBadge: @Composable () -> Unit = {
                        BubbleTimestampRow(
                            msg = msg,
                            isMine = isMine,
                            isSelfChat = isSelfChat,
                            isGroup = isGroup,
                            groupReadCount = groupReadCount,
                            groupTargetCount = groupTargetCount,
                            bubbleFg = bubbleFg,
                            isOnMediaOverlay = true,
                            onTapGroupRead = onTapGroupRead,
                            onTapReadReceipt = onTapReadReceipt,
                        )
                    }
                    val fallbackFooter: @Composable () -> Unit = {
                        BubbleTimestampRow(
                            msg = msg,
                            isMine = isMine,
                            isSelfChat = isSelfChat,
                            isGroup = isGroup,
                            groupReadCount = groupReadCount,
                            groupTargetCount = groupTargetCount,
                            bubbleFg = bubbleFg,
                            isOnMediaOverlay = false,
                            onTapGroupRead = onTapGroupRead,
                            onTapReadReceipt = onTapReadReceipt,
                            modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                        )
                    }
                    Box(modifier = Modifier.padding(4.dp)) {
                        if (parsedCard is CollabCard.Sticker) {
                            CasImageThumbnail(
                                hashHex = parsedCard.hash,
                                title = "表情",
                                onOpen = onOpenImage,
                                overlayBadge = mediaBadge,
                                fallbackFooter = fallbackFooter,
                            )
                        } else {
                            val imgPath = transferView?.primary?.localPath.orEmpty()
                            FileImageThumbnail(
                                filePath = imgPath,
                                title = transferView?.displayFileName.orEmpty(),
                                onOpen = onOpenImage,
                                overlayBadge = mediaBadge,
                                fallbackFooter = fallbackFooter,
                            )
                        }
                    }
                } else {
                    Column(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        if (msg.replyToId != null) {
                            Surface(
                                shape = RoundedCornerShape(6.dp),
                                color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.65f),
                                modifier = Modifier.clickable(onClick = onTapQuote),
                            ) {
                                val quoteText = if (quotedMessage != null) {
                                    val preview = formatReplyPreview(quotedMessage, burnNowMs)
                                    val senderPrefix = quotedSenderName?.takeIf { it.isNotBlank() }?.let { "$it：" }.orEmpty()
                                    "$senderPrefix$preview"
                                } else {
                                    "原消息已删除或不在当前记录中"
                                }
                                Text(
                                    text = quoteText,
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                                )
                            }
                        }

                        when {
                            burnMeta != null -> {
                                BurnBubbleContent(
                                    msg = msg,
                                    burnMeta = burnMeta,
                                    isMine = isMine,
                                    nowMs = burnNowMs,
                                    busy = isBurnBusy,
                                    bubbleFg = bubbleFg,
                                    onRevealText = onRevealBurnText,
                                    onOpenImage = onOpenBurnImage,
                                    onBurnNow = onBurnNow,
                                )
                            }

                            isBurnMessage -> {
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.Whatshot,
                                        contentDescription = null,
                                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.size(16.dp),
                                    )
                                    Text(
                                        text = "已销毁（阅后即焚）",
                                        style = MaterialTheme.typography.bodyMedium,
                                        fontStyle = FontStyle.Italic,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                            }

                            parsedCard is CollabCard.Sticker -> {
                                CasImageThumbnail(
                                    hashHex = parsedCard.hash,
                                    title = "表情",
                                    onOpen = onOpenImage,
                                )
                            }

                            parsedCard is CollabCard.AckNotice -> {
                                AckNoticeCardContent(
                                    card = parsedCard,
                                    body = msg.content,
                                    selfUid = selfUid,
                                    busy = isCardBusy,
                                    onAck = onCardAck,
                                )
                            }

                            parsedCard is CollabCard.Poll -> {
                                PollOrJielongCardContent(
                                    msgId = msg.msgId,
                                    card = parsedCard,
                                    isHost = isMine,
                                    selfUid = selfUid,
                                    busy = isCardBusy,
                                    onVote = onCardVote,
                                    onJielong = onCardJielong,
                                    onClosePoll = onCardClosePoll,
                                )
                            }

                            parsedCard is CollabCard.Raffle -> {
                                RaffleCardContent(
                                    msgId = msg.msgId,
                                    card = parsedCard,
                                    isHost = isMine,
                                    selfUid = selfUid,
                                    peersById = peersById,
                                    busy = isCardBusy,
                                    onAction = { onRaffleAction(parsedCard.mode) },
                                    onHostDraw = { onRaffleHostDraw(parsedCard.mode) },
                                )
                            }

                            isLocalImageBubble -> {
                                val imgPath = transferView?.primary?.localPath.orEmpty()
                                FileImageThumbnail(
                                    filePath = imgPath,
                                    title = transferView?.displayFileName.orEmpty(),
                                    onOpen = onOpenImage,
                                )
                            }

                            msg.msgType == FfiMessageType.FILE || msg.msgType == FfiMessageType.FOLDER || msg.msgType == FfiMessageType.IMAGE -> {
                                FileBubbleCard(
                                    fallbackName = msg.content,
                                    transferView = transferView,
                                    groupFileMeta = groupFileMeta,
                                    autoLimitBytes = autoLimitBytes,
                                    busy = isTransferBusy,
                                    isSaving = isSavingFile,
                                    onOpen = onOpenFile,
                                    onSaveToDownloads = if (!isBurnMessage) onSaveFile else null,
                                    onPull = onPullTransfer,
                                    onPause = onPauseTransfer,
                                    onResume = onResumeTransfer,
                                    onCancel = onCancelTransfer,
                                )
                            }

                            else -> {
                                val mentionsMeta = remember(msg.extraJson) { MentionsMeta.parse(msg.extraJson) }
                                val highlightRanges = remember(msg.content, isGroup, mentionsMeta, groupMemberNames) {
                                    MentionHelper.findMentionHighlightRanges(
                                        text = msg.content,
                                        isGroup = isGroup,
                                        mentionsMeta = mentionsMeta,
                                        memberDisplayNames = groupMemberNames,
                                    )
                                }
                                if (highlightRanges.isEmpty()) {
                                    Text(
                                        text = msg.content,
                                        style = MaterialTheme.typography.bodyLarge,
                                        color = bubbleFg,
                                        softWrap = true,
                                    )
                                } else {
                                    val brandText = colors.brandText
                                    val styled = remember(msg.content, highlightRanges, brandText) {
                                        buildAnnotatedString {
                                            var cursor = 0
                                            for (range in highlightRanges) {
                                                if (range.first > cursor) {
                                                    append(msg.content.substring(cursor, range.first))
                                                }
                                                withStyle(
                                                    SpanStyle(
                                                        color = brandText,
                                                        fontWeight = FontWeight.SemiBold,
                                                    ),
                                                ) {
                                                    append(msg.content.substring(range.first, range.last + 1))
                                                }
                                                cursor = range.last + 1
                                            }
                                            if (cursor < msg.content.length) {
                                                append(msg.content.substring(cursor))
                                            }
                                        }
                                    }
                                    Text(
                                        text = styled,
                                        style = MaterialTheme.typography.bodyLarge,
                                        color = bubbleFg,
                                        softWrap = true,
                                    )
                                }
                            }
                        }

                        BubbleTimestampRow(
                            msg = msg,
                            isMine = isMine,
                            isSelfChat = isSelfChat,
                            isGroup = isGroup,
                            groupReadCount = groupReadCount,
                            groupTargetCount = groupTargetCount,
                            bubbleFg = bubbleFg,
                            isOnMediaOverlay = false,
                            onTapGroupRead = onTapGroupRead,
                            onTapReadReceipt = onTapReadReceipt,
                            modifier = Modifier.align(Alignment.End),
                        )
                    }
                }
            }

            // Failed retry action stays outside below the bubble for clear visibility & easy tapping.
            if (isMine && msg.status == FfiMessageStatus.FAILED) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                    modifier = Modifier
                        .clip(RoundedCornerShape(6.dp))
                        .clickable(enabled = !isBurnMessage, onClick = onTapFailedRetry)
                        .padding(horizontal = 4.dp, vertical = 2.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.ErrorOutline,
                        contentDescription = "发送失败",
                        tint = colors.statusBusyText,
                        modifier = Modifier.size(13.dp),
                    )
                    Text(
                        text = "发送失败 · 点击重试",
                        style = MaterialTheme.typography.labelSmall,
                        color = colors.statusBusyText,
                    )
                }
            }

            // Emoji reactions row (disabled on burn-after-reading messages)
            if (!isBurnMessage && reactions.isNotEmpty()) {
                val grouped = reactions.groupBy { it.emoji }
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    grouped.forEach { (emoji, list) ->
                        val mine = list.any { it.userId == selfUid }
                        Surface(
                            shape = RoundedCornerShape(999.dp),
                            color = if (mine) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surface,
                            border = BorderStroke(
                                0.5.dp,
                                if (mine) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.outlineVariant,
                            ),
                            modifier = Modifier.clickable { onTapReaction(emoji) },
                        ) {
                            Text(
                                text = "$emoji ${list.size}",
                                style = MaterialTheme.typography.labelSmall,
                                color = if (mine) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun BubbleTimestampRow(
    msg: FfiMessage,
    isMine: Boolean,
    isSelfChat: Boolean,
    isGroup: Boolean,
    groupReadCount: Int,
    groupTargetCount: Int,
    bubbleFg: Color,
    isOnMediaOverlay: Boolean,
    onTapGroupRead: () -> Unit,
    onTapReadReceipt: (() -> Unit)?,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.reteColors
    val metaColor = if (isOnMediaOverlay) {
        Color.White.copy(alpha = 0.90f)
    } else if (isMine) {
        bubbleFg.copy(alpha = 0.62f)
    } else {
        MaterialTheme.colorScheme.onSurfaceVariant
    }
    val readColor = if (isOnMediaOverlay) Color(0xFF8EE68A) else colors.statusOnlineText
    val groupReadColor = if (isOnMediaOverlay) Color(0xFFB5D2FF) else colors.brandText

    val rowContent: @Composable () -> Unit = {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            if (isMine && isGroup && groupTargetCount > 0 && msg.status != FfiMessageStatus.FAILED) {
                Text(
                    text = "$groupReadCount/$groupTargetCount 已读",
                    style = MaterialTheme.typography.labelSmall,
                    color = groupReadColor,
                    modifier = Modifier
                        .clip(RoundedCornerShape(4.dp))
                        .clickable { onTapGroupRead() }
                        .padding(horizontal = 2.dp),
                )
            } else if (isMine) {
                val statusLabel = when (msg.status) {
                    FfiMessageStatus.SENDING -> "发送中"
                    FfiMessageStatus.SENT,
                    FfiMessageStatus.DELIVERED,
                    -> if (isSelfChat) "已发送" else "未读"
                    FfiMessageStatus.READ -> "已读"
                    FfiMessageStatus.FAILED,
                    FfiMessageStatus.RECALLED,
                    -> ""
                }
                if (statusLabel.isNotEmpty()) {
                    val canInspectDmRead = !isGroup &&
                        !isSelfChat &&
                        msg.status == FfiMessageStatus.READ &&
                        onTapReadReceipt != null
                    Text(
                        text = statusLabel,
                        style = MaterialTheme.typography.labelSmall,
                        color = if (msg.status == FfiMessageStatus.READ) readColor else metaColor,
                        modifier = if (canInspectDmRead) {
                            Modifier
                                .clip(RoundedCornerShape(4.dp))
                                .clickable { onTapReadReceipt?.invoke() }
                                .padding(horizontal = 2.dp)
                        } else {
                            Modifier
                        },
                    )
                }
            }
            Text(
                text = formatClockTime(msg.createdAtMs),
                style = MaterialTheme.typography.labelSmall,
                color = metaColor,
            )
        }
    }

    if (isOnMediaOverlay) {
        Surface(
            modifier = modifier,
            shape = RoundedCornerShape(999.dp),
            color = Color.Black.copy(alpha = 0.52f),
        ) {
            Box(modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp)) {
                rowContent()
            }
        }
    } else {
        Box(modifier = modifier) {
            rowContent()
        }
    }
}

@Composable
private fun FileBubbleCard(
    fallbackName: String,
    transferView: ResolvedMessageTransfer?,
    groupFileMeta: GroupFileMeta?,
    autoLimitBytes: Long,
    busy: Boolean,
    isSaving: Boolean = false,
    onOpen: (String) -> Unit,
    onSaveToDownloads: ((path: String, fileName: String) -> Unit)? = null,
    onPull: (String) -> Unit,
    onPause: (String) -> Unit,
    onResume: (String) -> Unit,
    onCancel: (String) -> Unit,
) {
    val colors = MaterialTheme.reteColors
    val transfer = transferView?.primary
    val actionTransferId = transferView?.actionTransferId ?: transfer?.transferId
    val effectiveState = transferView?.displayState
    val localExists = transferView?.localExists == true
    val isPrompted = transferView?.isPrompted == true
    val isDismissed = transferView?.isDismissed == true
    val fileName = transferView?.displayFileName ?: groupFileMeta?.fileName ?: fallbackName
    val total = transferView?.displayTotalSize ?: groupFileMeta?.totalSize ?: 0L
    val transferred = transferView?.displayTransferred ?: 0L
    val itemCount = transferView?.itemCount ?: groupFileMeta?.entryCount ?: 1
    val progress = if (total > 0L) (transferred.toFloat() / total.toFloat()).coerceIn(0f, 1f) else 0f
    val isSend = transfer?.direction == FfiTransferDirection.SEND
    val cardKind = if (transfer != null && effectiveState != null) {
        classifyAndroidTransferCard(
            isSend = isSend,
            isDone = effectiveState == FfiTransferState.DONE,
            isPendingManual = effectiveState == FfiTransferState.PENDING_MANUAL,
            localPath = transfer.localPath,
            localExists = localExists,
            isPrompted = isPrompted,
            isDismissed = isDismissed,
        )
    } else {
        AndroidTransferCardKind.OTHER
    }

    Column(
        modifier = Modifier
            .widthIn(min = 210.dp, max = 260.dp)
            .clickable(
                enabled = transfer != null &&
                    localExists &&
                    transfer.localPath.isNotBlank() &&
                    (isSend || effectiveState == FfiTransferState.DONE),
            ) {
                transfer?.localPath?.let(onOpen)
            },
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Surface(
                shape = RoundedCornerShape(8.dp),
                color = MaterialTheme.colorScheme.primaryContainer,
                modifier = Modifier.size(38.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Description,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.padding(8.dp),
                )
            }
            Spacer(modifier = Modifier.width(10.dp))
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = fileName,
                    style = MaterialTheme.typography.titleSmall,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                val metaSubtitle = when {
                    itemCount > 1 && total > 0L -> "$itemCount 个文件 · ${formatBytes(total)}"
                    itemCount > 1 -> "$itemCount 个文件"
                    total > 0L -> formatBytes(total)
                    else -> "文件"
                }
                Text(
                    text = metaSubtitle,
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }

        when {
            transfer == null || effectiveState == null -> Unit

            cardKind == AndroidTransferCardKind.LOCAL_READY -> {
                val localPath = transfer.localPath
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Row(
                        modifier = Modifier.weight(1f),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.FolderOpen,
                            contentDescription = null,
                            tint = colors.statusOnlineText,
                            modifier = Modifier.size(14.dp),
                        )
                        Text(
                            text = "已完成 · 点击打开",
                            style = MaterialTheme.typography.labelSmall,
                            color = colors.statusOnlineText,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    if (onSaveToDownloads != null) {
                        IconButton(
                            enabled = !isSaving,
                            onClick = { onSaveToDownloads(localPath, fileName) },
                            modifier = Modifier.size(32.dp),
                        ) {
                            if (isSaving) {
                                CircularProgressIndicator(
                                    modifier = Modifier.size(14.dp),
                                    strokeWidth = 1.75.dp,
                                    color = MaterialTheme.colorScheme.primary,
                                )
                            } else {
                                Icon(
                                    imageVector = Icons.Rounded.SaveAlt,
                                    contentDescription = "保存到本地",
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.size(17.dp),
                                )
                            }
                        }
                    }
                }
            }

            cardKind == AndroidTransferCardKind.REDOWNLOAD -> {
                Text(
                    text = "本地文件已移除，可重新下载",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Button(
                    enabled = !busy,
                    onClick = { actionTransferId?.let(onPull) },
                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp),
                    modifier = Modifier.height(34.dp),
                ) {
                    Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.width(4.dp))
                    Text("重新下载", style = MaterialTheme.typography.labelMedium)
                }
            }

            cardKind == AndroidTransferCardKind.ASK_OFFER -> {
                Text(
                    text = if (total > autoLimitBytes) "文件较大，请确认是否接收" else "收到文件，请确认是否接收",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Button(
                    enabled = !busy,
                    onClick = { actionTransferId?.let(onPull) },
                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp),
                    modifier = Modifier.height(34.dp),
                ) {
                    Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.width(4.dp))
                    Text("接收", style = MaterialTheme.typography.labelMedium)
                }
            }

            cardKind == AndroidTransferCardKind.ON_DEMAND_SYNC -> {
                Text(
                    text = "已同步记录，点击下载至本机",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Button(
                    enabled = !busy,
                    onClick = { actionTransferId?.let(onPull) },
                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp),
                    modifier = Modifier.height(34.dp),
                ) {
                    Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.width(4.dp))
                    Text("下载", style = MaterialTheme.typography.labelMedium)
                }
            }

            effectiveState == FfiTransferState.QUEUED || effectiveState == FfiTransferState.TRANSFERRING -> {
                LinearProgressIndicator(
                    progress = { progress },
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(4.dp)
                        .clip(RoundedCornerShape(2.dp)),
                    color = MaterialTheme.colorScheme.primary,
                    trackColor = MaterialTheme.colorScheme.surfaceVariant,
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = if (total > 0L) "${formatBytes(transferred)} / ${formatBytes(total)}" else "等待传输…",
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    IconButton(
                        enabled = !busy,
                        onClick = { actionTransferId?.let(onPause) },
                        modifier = Modifier.size(36.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Pause,
                            contentDescription = "暂停",
                            tint = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                    IconButton(
                        enabled = !busy,
                        onClick = { actionTransferId?.let(onCancel) },
                        modifier = Modifier.size(36.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = "取消",
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                }
            }

            effectiveState == FfiTransferState.PAUSED || effectiveState == FfiTransferState.FAILED -> {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = if (effectiveState == FfiTransferState.PAUSED) "已暂停，可断点续传" else "传输中断",
                        style = MaterialTheme.typography.labelSmall,
                        color = if (effectiveState == FfiTransferState.PAUSED) colors.statusAwayText else colors.statusBusyText,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(
                        enabled = !busy,
                        onClick = { actionTransferId?.let(onResume) },
                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                    ) {
                        Icon(
                            imageVector = if (effectiveState == FfiTransferState.PAUSED) Icons.Rounded.PlayArrow else Icons.Rounded.Refresh,
                            contentDescription = null,
                            modifier = Modifier.size(15.dp),
                        )
                        Spacer(modifier = Modifier.width(3.dp))
                        Text(
                            text = if (effectiveState == FfiTransferState.PAUSED) "继续" else "重试",
                            style = MaterialTheme.typography.labelSmall,
                            maxLines = 1,
                        )
                    }
                }
            }

            effectiveState == FfiTransferState.DONE -> {
                Text(
                    text = if (isSend) "已发送 · 本地文件已移除" else "已完成",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            effectiveState == FfiTransferState.CANCELED -> {
                Text("已取消", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }

            else -> Unit
        }
    }
}

private sealed interface ThumbState {
    data object Loading : ThumbState
    data class Loaded(val bitmap: Bitmap) : ThumbState
    data object Failed : ThumbState
}

@Composable
private fun FileImageThumbnail(
    filePath: String,
    title: String,
    onOpen: (path: String, title: String) -> Unit,
    overlayBadge: (@Composable () -> Unit)? = null,
    fallbackFooter: (@Composable () -> Unit)? = null,
) {
    var state by remember(filePath) { mutableStateOf<ThumbState>(ThumbState.Loading) }
    LaunchedEffect(filePath) {
        state = ThumbState.Loading
        val bmp = withContext(Dispatchers.IO) {
            SafeBitmapLoader.loadThumbnail(filePath, SafeBitmapLoader.THUMBNAIL_MAX_DIM_PX)
        }
        state = if (bmp != null) ThumbState.Loaded(bmp) else ThumbState.Failed
    }

    when (val current = state) {
        ThumbState.Loading -> {
            Column(
                horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Box(
                    modifier = Modifier
                        .size(width = 160.dp, height = 120.dp)
                        .clip(RoundedCornerShape(10.dp))
                        .background(MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.7f)),
                    contentAlignment = Alignment.Center,
                ) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(20.dp),
                        strokeWidth = 2.dp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.65f),
                    )
                }
                fallbackFooter?.invoke()
            }
        }

        is ThumbState.Loaded -> {
            val imgBitmap = remember(current.bitmap) { current.bitmap.asImageBitmap() }
            Box(
                modifier = Modifier
                    .clip(RoundedCornerShape(10.dp))
                    .clickable { onOpen(filePath, title) },
            ) {
                Image(
                    bitmap = imgBitmap,
                    contentDescription = title,
                    contentScale = ContentScale.Crop,
                    modifier = Modifier
                        .widthIn(min = 120.dp, max = 220.dp)
                        .heightIn(min = 90.dp, max = 240.dp),
                )
                if (overlayBadge != null) {
                    Box(
                        modifier = Modifier
                            .align(Alignment.BottomEnd)
                            .padding(6.dp),
                    ) {
                        overlayBadge()
                    }
                }
            }
        }

        ThumbState.Failed -> {
            Column(
                horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Row(
                    modifier = Modifier
                        .clip(RoundedCornerShape(10.dp))
                        .background(MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.65f))
                        .padding(horizontal = 12.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.BrokenImage,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.size(18.dp),
                    )
                    Text(
                        text = "图片不可用",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                fallbackFooter?.invoke()
            }
        }
    }
}

@Composable
private fun CasImageThumbnail(
    hashHex: String,
    title: String,
    onOpen: (path: String, title: String) -> Unit,
    overlayBadge: (@Composable () -> Unit)? = null,
    fallbackFooter: (@Composable () -> Unit)? = null,
) {
    var resolvedPath by remember(hashHex) { mutableStateOf<String?>(null) }
    var lookupDone by remember(hashHex) { mutableStateOf(false) }

    LaunchedEffect(hashHex) {
        lookupDone = false
        resolvedPath = ReteEngineHolder.resolveCasFilePath(hashHex)
        lookupDone = true
    }

    val path = resolvedPath
    when {
        path != null -> FileImageThumbnail(
            filePath = path,
            title = title,
            onOpen = onOpen,
            overlayBadge = overlayBadge,
            fallbackFooter = fallbackFooter,
        )
        !lookupDone -> {
            Column(
                horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Box(
                    modifier = Modifier
                        .size(width = 120.dp, height = 96.dp)
                        .clip(RoundedCornerShape(10.dp))
                        .background(MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.6f)),
                    contentAlignment = Alignment.Center,
                ) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(18.dp),
                        strokeWidth = 2.dp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f),
                    )
                }
                fallbackFooter?.invoke()
            }
        }
        else -> {
            Column(
                horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.spacedBy(4.dp),
                modifier = Modifier.padding(horizontal = 4.dp, vertical = 2.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    modifier = Modifier.padding(vertical = 4.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.BrokenImage,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.size(16.dp),
                    )
                    Text(
                        text = "表情已失效",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                fallbackFooter?.invoke()
            }
        }
    }
}
