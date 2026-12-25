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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.BrokenImage
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.DeleteForever
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material.icons.rounded.LocalFireDepartment
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Verified
import androidx.compose.material.icons.rounded.Whatshot
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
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
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.limes.android.core.AndroidTransferCardKind
import com.limes.android.core.BurnMeta
import com.limes.android.core.CardParser
import com.limes.android.core.CollabCard
import com.limes.android.core.FileUriHelper
import com.limes.android.core.GroupFileMeta
import com.limes.android.core.ResolvedMessageTransfer
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.classifyAndroidTransferCard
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
            AvatarBadge(
                name = senderName,
                seed = msg.senderUid,
                size = 34.dp,
                avatarHash = senderAvatarHash,
                isOnline = true,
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
                Column(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 9.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    if (msg.replyToId != null) {
                        Surface(
                            shape = RoundedCornerShape(6.dp),
                            color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.65f),
                            modifier = Modifier.clickable(onClick = onTapQuote),
                        ) {
                            val quoteText = if (quotedMessage != null) {
                                val quotedBurn = BurnMeta.parse(quotedMessage.extraJson)
                                val preview = when {
                                    quotedMessage.status == FfiMessageStatus.RECALLED -> "消息已撤回"
                                    quotedBurn != null -> when {
                                        quotedBurn.isEffectivelyBurnedAt(burnNowMs) -> BurnMeta.DESTROYED_PLACEHOLDER
                                        quotedMessage.msgType == FfiMessageType.IMAGE || quotedBurn.isImage -> BurnMeta.IMAGE_PLACEHOLDER
                                        else -> BurnMeta.TEXT_PLACEHOLDER
                                    }
                                    BurnMeta.hasBurnMarker(quotedMessage.extraJson) -> BurnMeta.TEXT_PLACEHOLDER
                                    quotedMessage.msgType == FfiMessageType.IMAGE -> "[图片]"
                                    quotedMessage.msgType == FfiMessageType.FILE -> "[文件] ${quotedMessage.content}"
                                    else -> quotedMessage.content
                                }
                                "${quotedSenderName.orEmpty()}：$preview"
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

                        (msg.msgType == FfiMessageType.IMAGE && transferView != null && transferView.localExists) ||
                            (msg.msgType == FfiMessageType.FILE &&
                                transferView?.displayState == FfiTransferState.DONE &&
                                transferView.localExists &&
                                FileUriHelper.isImageFilename(transferView.displayFileName)) -> {
                            val imgPath = transferView?.primary?.localPath?.takeIf { it.isNotBlank() }
                            if (imgPath != null) {
                                FileImageThumbnail(
                                    filePath = imgPath,
                                    title = transferView.displayFileName,
                                    onOpen = onOpenImage,
                                )
                            } else {
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.Image,
                                        contentDescription = null,
                                        tint = bubbleFg.copy(alpha = 0.72f),
                                        modifier = Modifier.size(16.dp),
                                    )
                                    Text(
                                        text = msg.content.ifBlank { "图片" },
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = bubbleFg,
                                    )
                                }
                            }
                        }

                        msg.msgType == FfiMessageType.FILE || msg.msgType == FfiMessageType.FOLDER || msg.msgType == FfiMessageType.IMAGE -> {
                            FileBubbleCard(
                                fallbackName = msg.content,
                                transferView = transferView,
                                groupFileMeta = groupFileMeta,
                                autoLimitBytes = autoLimitBytes,
                                busy = isTransferBusy,
                                onOpen = onOpenFile,
                                onPull = onPullTransfer,
                                onPause = onPauseTransfer,
                                onResume = onResumeTransfer,
                                onCancel = onCancelTransfer,
                            )
                        }

                        else -> {
                            Text(
                                text = msg.content,
                                style = MaterialTheme.typography.bodyLarge,
                                color = bubbleFg,
                                softWrap = true,
                            )
                        }
                    }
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

            // Timestamp & Read/Unread status line
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                modifier = Modifier.padding(horizontal = 2.dp),
            ) {
                if (isMine && isGroup && groupTargetCount > 0) {
                    Text(
                        text = "$groupReadCount/$groupTargetCount 已读",
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.clickable { onTapGroupRead() },
                    )
                } else if (isMine) {
                    val statusLabel = when (msg.status) {
                        FfiMessageStatus.SENDING -> "发送中"
                        FfiMessageStatus.SENT,
                        FfiMessageStatus.DELIVERED,
                        -> if (isSelfChat) "已发送" else "未读"
                        FfiMessageStatus.READ -> "已读"
                        FfiMessageStatus.FAILED -> "发送失败 · 点此重编"
                        FfiMessageStatus.RECALLED -> ""
                    }
                    if (statusLabel.isNotEmpty()) {
                        if (msg.status == FfiMessageStatus.FAILED) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(2.dp),
                                modifier = Modifier.clickable(enabled = !isBurnMessage, onClick = onTapFailedRetry),
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.ErrorOutline,
                                    contentDescription = "发送失败",
                                    tint = colors.statusBusyText,
                                    modifier = Modifier.size(12.dp),
                                )
                                Text(
                                    text = statusLabel,
                                    style = MaterialTheme.typography.labelSmall,
                                    color = colors.statusBusyText,
                                )
                            }
                        } else {
                            Text(
                                text = statusLabel,
                                style = MaterialTheme.typography.labelSmall,
                                color = if (msg.status == FfiMessageStatus.READ) {
                                    colors.statusOnlineText
                                } else {
                                    MaterialTheme.colorScheme.onSurfaceVariant
                                },
                            )
                        }
                    }
                }
                Text(
                    text = formatClockTime(msg.createdAtMs),
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

@Composable
private fun BurnBubbleContent(
    msg: FfiMessage,
    burnMeta: BurnMeta,
    isMine: Boolean,
    nowMs: Long,
    busy: Boolean,
    bubbleFg: androidx.compose.ui.graphics.Color,
    onRevealText: () -> Unit,
    onOpenImage: () -> Unit,
    onBurnNow: () -> Unit,
) {
    val colors = MaterialTheme.reteColors
    val isBurned = burnMeta.isEffectivelyBurnedAt(nowMs)
    val isRevealed = burnMeta.revealedAtMs != null
    val isImage = msg.msgType == FfiMessageType.IMAGE || burnMeta.isImage
    val ttlLabel = BurnMeta.formatTtlLabel(burnMeta.ttlSecs)
    val remainingSecs = burnMeta.remainingSecondsAt(nowMs)

    if (isBurned) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Icon(
                imageVector = Icons.Rounded.Whatshot,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.65f),
                modifier = Modifier.size(16.dp),
            )
            Text(
                text = "已销毁（阅后即焚）",
                style = MaterialTheme.typography.bodyMedium,
                fontStyle = FontStyle.Italic,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        return
    }

    if (!isMine && !isRevealed) {
        val actionLabel = if (isImage) "阅后即焚图片" else "阅后即焚文字"
        Row(
            modifier = Modifier
                .widthIn(min = 196.dp, max = 250.dp)
                .clickable(enabled = !busy) {
                    if (isImage) onOpenImage() else onRevealText()
                },
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Surface(
                shape = RoundedCornerShape(10.dp),
                color = MaterialTheme.colorScheme.primaryContainer,
                modifier = Modifier.size(36.dp),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    if (busy) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(16.dp),
                            strokeWidth = 2.dp,
                            color = MaterialTheme.colorScheme.primary,
                        )
                    } else {
                        Icon(
                            imageVector = if (isImage) Icons.Rounded.Lock else Icons.Rounded.LocalFireDepartment,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                }
            }
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = actionLabel,
                    style = MaterialTheme.typography.titleSmall,
                    color = bubbleFg,
                )
                Text(
                    text = "点击查看（${ttlLabel}后销毁）",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        return
    }

    Column(
        verticalArrangement = Arrangement.spacedBy(8.dp),
        modifier = Modifier.widthIn(min = 196.dp),
    ) {
        if (isImage) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable(enabled = !busy, onClick = onOpenImage),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Surface(
                    shape = RoundedCornerShape(10.dp),
                    color = MaterialTheme.colorScheme.primaryContainer,
                    modifier = Modifier.size(36.dp),
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        if (busy) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(16.dp),
                                strokeWidth = 2.dp,
                                color = MaterialTheme.colorScheme.primary,
                            )
                        } else {
                            Icon(
                                imageVector = Icons.Rounded.Image,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.primary,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                    }
                }
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = if (!isRevealed && isMine) "点击查看已发图片" else "阅后即焚图片",
                        style = MaterialTheme.typography.titleSmall,
                        color = bubbleFg,
                    )
                    Text(
                        text = if (!isRevealed && isMine) {
                            "等待对方查看 · 阅后${ttlLabel}销毁"
                        } else {
                            "点击全屏预览（禁止保存/分享）"
                        },
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        } else {
            Text(
                text = msg.content,
                style = MaterialTheme.typography.bodyLarge,
                color = bubbleFg,
                softWrap = true,
            )
        }

        HorizontalDivider(
            color = colors.subtleDivider,
            thickness = 0.5.dp,
        )

        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            val urgent = isRevealed && remainingSecs <= 5
            val badgeTint = if (urgent) {
                colors.statusBusyText
            } else if (isRevealed) {
                colors.brandText
            } else {
                MaterialTheme.colorScheme.onSurfaceVariant
            }
            Icon(
                imageVector = Icons.Rounded.LocalFireDepartment,
                contentDescription = null,
                tint = badgeTint,
                modifier = Modifier.size(14.dp),
            )
            Text(
                text = if (isRevealed) {
                    "剩余 $remainingSecs 秒"
                } else {
                    "等待查看 · ${ttlLabel}销毁"
                },
                style = MaterialTheme.typography.labelSmall,
                color = badgeTint,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            if (isRevealed) {
                TextButton(
                    enabled = !busy,
                    onClick = onBurnNow,
                    contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
                    modifier = Modifier.height(24.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.DeleteForever,
                        contentDescription = null,
                        tint = colors.statusBusyText,
                        modifier = Modifier.size(14.dp),
                    )
                    Spacer(modifier = Modifier.width(2.dp))
                    Text(
                        text = "销毁",
                        style = MaterialTheme.typography.labelSmall,
                        color = colors.statusBusyText,
                        maxLines = 1,
                    )
                }
            }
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
    onOpen: (String) -> Unit,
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
                Row(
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
                    )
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
        }

        is ThumbState.Loaded -> {
            val imgBitmap = remember(current.bitmap) { current.bitmap.asImageBitmap() }
            Image(
                bitmap = imgBitmap,
                contentDescription = title,
                contentScale = ContentScale.Crop,
                modifier = Modifier
                    .widthIn(min = 120.dp, max = 220.dp)
                    .heightIn(min = 90.dp, max = 240.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .clickable { onOpen(filePath, title) },
            )
        }

        ThumbState.Failed -> {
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
        }
    }
}

@Composable
private fun CasImageThumbnail(
    hashHex: String,
    title: String,
    onOpen: (path: String, title: String) -> Unit,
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
        path != null -> FileImageThumbnail(filePath = path, title = title, onOpen = onOpen)
        !lookupDone -> {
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
        }
        else -> {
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
        }
    }
}

@Composable
private fun AckNoticeCardContent(
    card: CollabCard.AckNotice,
    body: String,
    selfUid: String,
    busy: Boolean,
    onAck: () -> Unit,
) {
    val alreadyAcked = card.ackedUserIds.containsKey(selfUid)
    val onlineTextColor = MaterialTheme.reteColors.statusOnlineText
    Column(verticalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.widthIn(min = 200.dp)) {
        Text(
            text = card.title.ifBlank { "确认通知" },
            style = MaterialTheme.typography.titleSmall,
            fontWeight = FontWeight.SemiBold,
        )
        if (body.isNotBlank()) {
            Text(text = body, style = MaterialTheme.typography.bodySmall)
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "已确认 ${card.ackedUserIds.size} 人",
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.weight(1f),
            )
            if (alreadyAcked) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                    Icon(Icons.Rounded.CheckCircle, contentDescription = null, tint = onlineTextColor, modifier = Modifier.size(15.dp))
                    Text("已收到", style = MaterialTheme.typography.labelSmall, color = onlineTextColor)
                }
            } else {
                Button(
                    enabled = !busy,
                    onClick = onAck,
                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                    modifier = Modifier.height(32.dp),
                ) {
                    Text(if (busy) "提交中…" else "我已收到", style = MaterialTheme.typography.labelSmall, maxLines = 1)
                }
            }
        }
    }
}

@Composable
private fun PollOrJielongCardContent(
    msgId: String,
    card: CollabCard.Poll,
    isHost: Boolean,
    selfUid: String,
    busy: Boolean,
    onVote: (List<String>) -> Unit,
    onJielong: (String) -> Unit,
    onClosePoll: () -> Unit,
) {
    var jielongInput by remember(msgId) { mutableStateOf(card.entriesByUser[selfUid].orEmpty()) }
    var showAllEntries by remember(msgId) { mutableStateOf(false) }
    val myVotes = card.votesByUser[selfUid].orEmpty().toSet()

    Column(verticalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.widthIn(min = 210.dp)) {
        Text(
            text = (if (card.mode == "jielong") "接龙 · " else "投票 · ") + card.title,
            style = MaterialTheme.typography.titleSmall,
            fontWeight = FontWeight.SemiBold,
        )
        if (card.description.isNotBlank()) {
            Text(card.description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        if (card.mode == "jielong") {
            val allEntries = card.entriesByUser.values.toList()
            val visibleEntries = if (showAllEntries) allEntries else allEntries.take(6)
            visibleEntries.forEachIndexed { i, entry ->
                Text(
                    text = "${i + 1}. $entry",
                    style = MaterialTheme.typography.bodySmall,
                )
            }
            if (allEntries.size > 6) {
                Text(
                    text = if (showAllEntries) "收起" else "展开其余 ${allEntries.size - 6} 条",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.clickable { showAllEntries = !showAllEntries },
                )
            }
            if (!card.closed) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    OutlinedTextField(
                        value = jielongInput,
                        onValueChange = { jielongInput = it.take(80) },
                        enabled = !busy,
                        placeholder = { Text("输入接龙内容", style = MaterialTheme.typography.bodySmall) },
                        textStyle = MaterialTheme.typography.bodySmall,
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(
                        enabled = !busy && jielongInput.isNotBlank(),
                        onClick = { onJielong(jielongInput.trim()) },
                    ) { Text(if (busy) "提交中" else "提交", maxLines = 1) }
                }
            }
            if (isHost && !card.closed) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.End,
                ) {
                    OutlinedButton(
                        enabled = !busy,
                        onClick = onClosePoll,
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                        modifier = Modifier.height(30.dp),
                    ) {
                        Text("截止接龙", style = MaterialTheme.typography.labelSmall, maxLines = 1)
                    }
                }
            }
        } else {
            val isMulti = card.mode == "multi"
            card.options.forEach { opt ->
                val count = card.votesByUser.values.count { opt.id in it }
                val selected = opt.id in myVotes
                OutlinedButton(
                    enabled = !busy && !card.closed,
                    onClick = {
                        if (card.closed) return@OutlinedButton
                        val next = if (isMulti) {
                            if (selected) myVotes - opt.id else myVotes + opt.id
                        } else {
                            if (selected) emptySet() else setOf(opt.id)
                        }
                        onVote(next.toList())
                    },
                    border = BorderStroke(
                        1.dp,
                        if (selected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.outline,
                    ),
                    contentPadding = PaddingValues(horizontal = 10.dp, vertical = 6.dp),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = opt.label,
                            style = MaterialTheme.typography.bodySmall,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(
                            text = "$count 票",
                            style = MaterialTheme.typography.labelSmall,
                            maxLines = 1,
                        )
                    }
                }
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    text = "共 ${card.votesByUser.size} 人参与" + if (isMulti) " · 多选" else " · 单选",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.weight(1f),
                )
                if (isHost && !card.closed) {
                    OutlinedButton(
                        enabled = !busy,
                        onClick = onClosePoll,
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                        modifier = Modifier.height(30.dp),
                    ) {
                        Text("截止投票", style = MaterialTheme.typography.labelSmall, maxLines = 1)
                    }
                }
            }
        }
        if (card.closed) {
            Text("已截止", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
private fun RaffleCardContent(
    msgId: String,
    card: CollabCard.Raffle,
    isHost: Boolean,
    selfUid: String,
    peersById: Map<String, FfiPeerInfo>,
    busy: Boolean,
    onAction: () -> Unit,
    onHostDraw: () -> Unit,
) {
    val isBlindBox = card.mode == "blind_box"
    val alreadyActed = if (isBlindBox) {
        selfUid in card.drawnUserIds
    } else {
        selfUid in card.joinedUserIds
    }
    val modeLabel = if (isBlindBox) {
        if (card.revealMode == "immediate") "盲盒签筒 · 即抽即看" else "盲盒签筒 · 抽完揭晓"
    } else {
        when (card.subMode) {
            "order" -> "报名抽签 · 随机排序"
            "group" -> "报名抽签 · 分 ${card.groupCount} 组"
            else -> "报名抽签 · 抽 ${card.drawCount} 人"
        }
    }
    val canHostFinalizeSignup = !isBlindBox && isHost && !card.finalized &&
        card.participantCount >= if (card.subMode == "group") 2 else 1
    val canHostRevealBlindBox = isBlindBox && isHost && !card.finalized && card.hasHostSeedLocal

    Column(verticalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.widthIn(min = 210.dp)) {
        Text(text = "抓阄 · ${card.title}", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
        Text(text = modeLabel, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.reteColors.brandText)
        if (card.description.isNotBlank()) {
            Text(card.description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Text(
            text = if (isBlindBox) {
                "已抽 ${card.drawnUserIds.size}/${card.poolSize}"
            } else {
                val cap = card.maxParticipants?.let { "/$it" }.orEmpty()
                "已报名 ${card.participantCount}$cap 人"
            },
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        card.myLotText?.let { lot ->
            Surface(shape = RoundedCornerShape(8.dp), color = MaterialTheme.colorScheme.primaryContainer) {
                Text(
                    text = "我的签位：$lot",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.reteColors.brandText,
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                )
            }
        }
        if (card.finalized) {
            if (isBlindBox && card.drawsByUser.isNotEmpty()) {
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    card.drawsByUser.entries.take(8).forEach { (uid, entry) ->
                        val who = if (uid == selfUid) "我" else peersById[uid]?.let { it.remark.ifBlank { it.displayName } } ?: uid.take(6)
                        val lot = entry.lotText ?: "已抽签"
                        Text(
                            text = "$who：$lot",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurface,
                        )
                    }
                }
            } else if (!isBlindBox && card.computedOutcome != null) {
                val outcome = card.computedOutcome
                val colors = MaterialTheme.reteColors
                var showAllOrder by remember(msgId) { mutableStateOf(false) }
                fun displayUser(uid: String): String =
                    if (uid == selfUid) "我" else peersById[uid]?.let { it.remark.ifBlank { it.displayName } } ?: uid.take(6)

                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    when (card.subMode) {
                        "order" -> {
                            val orderList = outcome.shuffledUids.ifEmpty { outcome.winners }
                            val visible = if (showAllOrder) orderList else orderList.take(12)
                            Surface(
                                shape = RoundedCornerShape(8.dp),
                                color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.55f),
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Column(
                                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
                                    verticalArrangement = Arrangement.spacedBy(3.dp),
                                ) {
                                    Text(
                                        text = "随机排序结果",
                                        style = MaterialTheme.typography.labelSmall,
                                        fontWeight = FontWeight.SemiBold,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                    visible.forEachIndexed { idx, uid ->
                                        Text(
                                            text = "${idx + 1}. ${displayUser(uid)}",
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onSurface,
                                        )
                                    }
                                    if (orderList.size > 12) {
                                        Text(
                                            text = if (showAllOrder) "收起" else "展开其余 ${orderList.size - 12} 人",
                                            style = MaterialTheme.typography.labelSmall,
                                            color = MaterialTheme.colorScheme.primary,
                                            modifier = Modifier.clickable { showAllOrder = !showAllOrder },
                                        )
                                    }
                                }
                            }
                        }

                        "group" -> {
                            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                outcome.groups.forEachIndexed { idx, team ->
                                    val memberText = team.joinToString("、") { displayUser(it) }
                                    Surface(
                                        shape = RoundedCornerShape(8.dp),
                                        color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.55f),
                                        modifier = Modifier.fillMaxWidth(),
                                    ) {
                                        Text(
                                            text = "第 ${idx + 1} 组：$memberText",
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onSurface,
                                            modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                                        )
                                    }
                                }
                            }
                        }

                        else -> {
                            val winnersText = outcome.winners.joinToString("、") { displayUser(it) }
                            Surface(
                                shape = RoundedCornerShape(8.dp),
                                color = MaterialTheme.colorScheme.primaryContainer,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Column(
                                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
                                    verticalArrangement = Arrangement.spacedBy(2.dp),
                                ) {
                                    Text(
                                        text = "中签结果",
                                        style = MaterialTheme.typography.labelSmall,
                                        fontWeight = FontWeight.SemiBold,
                                        color = colors.brandText,
                                    )
                                    Text(
                                        text = winnersText.ifBlank { "无中签记录" },
                                        style = MaterialTheme.typography.bodySmall,
                                        fontWeight = FontWeight.Medium,
                                        color = MaterialTheme.colorScheme.onSurface,
                                    )
                                }
                            }
                        }
                    }

                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        val badgeColor = if (outcome.verified) colors.statusOnlineText else colors.statusBusyText
                        Icon(
                            imageVector = if (outcome.verified) Icons.Rounded.Verified else Icons.Rounded.ErrorOutline,
                            contentDescription = null,
                            tint = badgeColor,
                            modifier = Modifier.size(13.dp),
                        )
                        val seedSuffix = if (outcome.seedShort.isNotBlank()) " · #${outcome.seedShort}" else ""
                        Text(
                            text = "${if (outcome.verified) "已验真" else "待核验"}$seedSuffix",
                            style = MaterialTheme.typography.labelSmall,
                            color = badgeColor,
                        )
                    }
                }
            } else if (!isBlindBox && card.finalizedParticipants.isNotEmpty()) {
                val names = card.finalizedParticipants.map { uid ->
                    if (uid == selfUid) "我" else peersById[uid]?.let { it.remark.ifBlank { it.displayName } } ?: uid.take(6)
                }
                Text(
                    text = "已开奖（${names.size} 人参与：${names.take(6).joinToString("、")}${if (names.size > 6) " 等" else ""}）",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.reteColors.statusOnlineText,
                )
            } else if (card.myLotText == null) {
                Text(
                    text = "已开奖",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        } else {
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (!alreadyActed) {
                    val canDrawSelf = !isBlindBox || !isHost || card.hasHostSeedLocal
                    if (canDrawSelf) {
                        Button(
                            enabled = !busy,
                            onClick = onAction,
                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                            modifier = Modifier.height(32.dp),
                        ) {
                            Text(
                                text = when {
                                    busy -> "提交中…"
                                    isBlindBox -> "抽取一签"
                                    else -> "参与抽签"
                                },
                                style = MaterialTheme.typography.labelSmall,
                                maxLines = 1,
                            )
                        }
                    }
                } else if (!isBlindBox) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.CheckCircle,
                            contentDescription = null,
                            tint = MaterialTheme.reteColors.statusOnlineText,
                            modifier = Modifier.size(14.dp),
                        )
                        Text(
                            text = "已报名",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.reteColors.statusOnlineText,
                        )
                    }
                }

                if (canHostFinalizeSignup || canHostRevealBlindBox) {
                    OutlinedButton(
                        enabled = !busy,
                        onClick = onHostDraw,
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                        modifier = Modifier.height(32.dp),
                    ) {
                        Text(
                            text = if (isBlindBox) "公布盲盒" else "立即开奖",
                            style = MaterialTheme.typography.labelSmall,
                            maxLines = 1,
                        )
                    }
                }
            }
            if (isBlindBox && isHost && !card.hasHostSeedLocal) {
                Text(
                    text = "请在发起设备揭晓盲盒",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}
