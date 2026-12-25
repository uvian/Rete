package com.limes.android.ui.screens.chat

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.DeleteForever
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material.icons.rounded.LocalFireDepartment
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.Verified
import androidx.compose.material.icons.rounded.Whatshot
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.core.BurnMeta
import com.limes.android.core.CollabCard
import com.limes.android.ffi.FfiMessage
import com.limes.android.ffi.FfiMessageType
import com.limes.android.ffi.FfiPeerInfo
import com.limes.android.ui.theme.reteColors

@Composable
internal fun BurnBubbleContent(
    msg: FfiMessage,
    burnMeta: BurnMeta,
    isMine: Boolean,
    nowMs: Long,
    busy: Boolean,
    bubbleFg: Color,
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
internal fun AckNoticeCardContent(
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
internal fun PollOrJielongCardContent(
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
internal fun RaffleCardContent(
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
