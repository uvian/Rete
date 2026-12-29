package com.limes.android.ui.screens.chat

import android.widget.Toast
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Forward
import androidx.compose.material.icons.automirrored.rounded.InsertDriveFile
import androidx.compose.material.icons.automirrored.rounded.Reply
import androidx.compose.material.icons.automirrored.rounded.Undo
import androidx.compose.material.icons.rounded.Casino
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.HowToVote
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material.icons.rounded.LocalFireDepartment
import androidx.compose.material.icons.rounded.SaveAlt
import androidx.compose.material.icons.rounded.TaskAlt
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.core.BurnMeta
import com.limes.android.core.ReteEngineHolder
import com.limes.android.ffi.FfiBlindBoxRevealMode
import com.limes.android.ffi.FfiGroupReadStatus
import com.limes.android.ffi.FfiMessage
import com.limes.android.ffi.FfiMessageStatus
import com.limes.android.ffi.FfiMessageType
import com.limes.android.ffi.FfiPeerInfo
import com.limes.android.ffi.FfiPollMode
import com.limes.android.ffi.FfiRaffleSubMode
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.formatClockTime
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.launch

private val QUICK_REACTIONS = listOf("👍", "❤️", "👌", "🎉", "😄")

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MessageActionSheet(
    target: FfiMessage,
    selfUid: String,
    nowMs: Long = System.currentTimeMillis(),
    canSaveLocal: Boolean = false,
    isSavingLocal: Boolean = false,
    onDismiss: () -> Unit,
    onToggleReaction: (String) -> Unit,
    onRetryEdit: () -> Unit,
    onReply: () -> Unit,
    onForward: () -> Unit,
    onSaveToDownloads: () -> Unit = {},
    onSaveAs: () -> Unit = {},
    onCopy: () -> Unit,
    onRecall: () -> Unit,
    onBurnNow: () -> Unit = {},
    onRequestDelete: () -> Unit,
) {
    val isMine = target.senderUid == selfUid
    val isRecalled = target.status == FfiMessageStatus.RECALLED
    val isFailed = target.status == FfiMessageStatus.FAILED
    val burnMeta = remember(target.extraJson) { BurnMeta.parse(target.extraJson) }
    val isBurnMessage = burnMeta != null || BurnMeta.hasBurnMarker(target.extraJson)

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp)
                .padding(bottom = 20.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (!isRecalled && isBurnMessage) {
                if (burnMeta != null && !burnMeta.isEffectivelyBurnedAt(nowMs)) {
                    SheetActionRow(
                        icon = Icons.Rounded.LocalFireDepartment,
                        label = "立即销毁",
                        isDestructive = true,
                        onClick = onBurnNow,
                    )
                }
                if (isMine && !isFailed && BurnMeta.canRecallAt(target.createdAtMs, nowMs)) {
                    SheetActionRow(Icons.AutoMirrored.Rounded.Undo, "撤回消息", onClick = onRecall)
                }
            } else if (!isRecalled) {
                // Quick emoji reactions bar
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(vertical = 4.dp),
                    horizontalArrangement = Arrangement.SpaceEvenly,
                ) {
                    QUICK_REACTIONS.forEach { emoji ->
                        Surface(
                            shape = CircleShape,
                            color = MaterialTheme.colorScheme.surfaceVariant,
                            modifier = Modifier
                                .size(44.dp)
                                .clickable { onToggleReaction(emoji) },
                        ) {
                            Box(contentAlignment = Alignment.Center) {
                                Text(text = emoji, style = MaterialTheme.typography.titleMedium)
                            }
                        }
                    }
                }
                HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)

                if (isMine && isFailed && target.msgType == FfiMessageType.TEXT && target.content.isNotBlank()) {
                    SheetActionRow(Icons.Rounded.Edit, "重新编辑并发送", onClick = onRetryEdit)
                }
                SheetActionRow(Icons.AutoMirrored.Rounded.Reply, "引用回复", onClick = onReply)
                SheetActionRow(Icons.AutoMirrored.Rounded.Forward, "转发", onClick = onForward)
                if (canSaveLocal && !isBurnMessage) {
                    SheetActionRow(
                        icon = Icons.Rounded.SaveAlt,
                        label = if (isSavingLocal) "正在保存…" else "保存到本地（Download/Rete）",
                        onClick = { if (!isSavingLocal) onSaveToDownloads() },
                    )
                    SheetActionRow(
                        icon = Icons.Rounded.FolderOpen,
                        label = "另存为…",
                        onClick = { if (!isSavingLocal) onSaveAs() },
                    )
                }
                if (target.content.isNotBlank()) {
                    SheetActionRow(Icons.Rounded.ContentCopy, "复制", onClick = onCopy)
                }
                if (isMine && !isFailed) {
                    SheetActionRow(Icons.AutoMirrored.Rounded.Undo, "撤回消息", onClick = onRecall)
                }
            }
            SheetActionRow(
                icon = Icons.Rounded.DeleteOutline,
                label = if (isBurnMessage) "删除本地记录" else "删除",
                isDestructive = true,
                onClick = onRequestDelete,
            )
        }
    }
}

@Composable
internal fun DeleteMessageConfirmDialog(
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("删除消息") },
        text = { Text("仅在本机删除此条消息记录，不会影响对方设备。") },
        confirmButton = {
            TextButton(onClick = onConfirm) {
                Text("确认删除", color = MaterialTheme.reteColors.statusBusyText)
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("取消") }
        },
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ChatAttachmentSheet(
    burnModeOnly: Boolean = false,
    onDismiss: () -> Unit,
    onPickPhoto: () -> Unit,
    onPickFile: () -> Unit,
    onOpenAckNotice: () -> Unit,
    onOpenPoll: () -> Unit,
    onOpenRaffle: () -> Unit,
) {
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 24.dp, vertical = 16.dp),
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            if (burnModeOnly) {
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        text = "阅后即焚模式",
                        style = MaterialTheme.typography.titleSmall,
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                    Text(
                        text = "当前模式仅支持发送阅后即焚图片，查看后自动销毁且不保存至相册或公共缓存。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Spacer(modifier = Modifier.height(4.dp))
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        AttachmentOption(
                            icon = Icons.Rounded.LocalFireDepartment,
                            label = "阅后即焚图片",
                            modifier = Modifier.weight(1f),
                            onClick = onPickPhoto,
                        )
                        Spacer(modifier = Modifier.weight(2f))
                    }
                }
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    AttachmentOption(
                        icon = Icons.Rounded.Image,
                        label = "相册选图",
                        modifier = Modifier.weight(1f),
                        onClick = onPickPhoto,
                    )
                    AttachmentOption(
                        icon = Icons.AutoMirrored.Rounded.InsertDriveFile,
                        label = "选择文件",
                        modifier = Modifier.weight(1f),
                        onClick = onPickFile,
                    )
                    AttachmentOption(
                        icon = Icons.Rounded.TaskAlt,
                        label = "收到通知",
                        modifier = Modifier.weight(1f),
                        onClick = onOpenAckNotice,
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    AttachmentOption(
                        icon = Icons.Rounded.HowToVote,
                        label = "投票 / 接龙",
                        modifier = Modifier.weight(1f),
                        onClick = onOpenPoll,
                    )
                    AttachmentOption(
                        icon = Icons.Rounded.Casino,
                        label = "互动抓阄",
                        modifier = Modifier.weight(1f),
                        onClick = onOpenRaffle,
                    )
                    Spacer(modifier = Modifier.weight(1f))
                }
            }
            Spacer(modifier = Modifier.height(4.dp))
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun GroupReadStatusSheet(
    status: FfiGroupReadStatus,
    peersById: Map<String, FfiPeerInfo>,
    onDismiss: () -> Unit,
) {
    val onlineTextColor = MaterialTheme.reteColors.statusOnlineText
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(max = 460.dp)
                .navigationBarsPadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = "消息已读情况（${status.readCount}/${status.totalTargetCount}）",
                style = MaterialTheme.typography.titleMedium,
            )
            Text(
                text = "已读 · ${status.readMembers.size}",
                style = MaterialTheme.typography.labelMedium,
                color = onlineTextColor,
            )
            if (status.readMembers.isEmpty()) {
                Text(
                    text = "暂无已读成员",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            } else {
                status.readMembers.forEach { rm ->
                    val p = peersById[rm.userId]
                    val label = p?.let { it.remark.ifBlank { it.displayName } } ?: "成员 (${rm.userId.take(6)})"
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = label,
                            style = MaterialTheme.typography.bodyMedium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(
                            text = formatClockTime(rm.readAtMs),
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
            HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
            Text(
                text = "未读 · ${status.unreadUserIds.size}",
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (status.unreadUserIds.isEmpty()) {
                Text(
                    text = "全部成员已读",
                    style = MaterialTheme.typography.bodySmall,
                    color = onlineTextColor,
                )
            } else {
                status.unreadUserIds.forEach { uid ->
                    val p = peersById[uid]
                    val label = p?.let { it.remark.ifBlank { it.displayName } } ?: "成员 (${uid.take(6)})"
                    Text(label, style = MaterialTheme.typography.bodyMedium)
                }
            }
        }
    }
}

@Composable
private fun SheetActionRow(
    icon: ImageVector,
    label: String,
    isDestructive: Boolean = false,
    onClick: () -> Unit,
) {
    val tint = if (isDestructive) MaterialTheme.reteColors.statusBusyText else MaterialTheme.colorScheme.onSurface
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Icon(imageVector = icon, contentDescription = null, tint = tint, modifier = Modifier.size(22.dp))
        Text(text = label, style = MaterialTheme.typography.bodyLarge, color = tint)
    }
}

@Composable
private fun AttachmentOption(
    icon: ImageVector,
    label: String,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    Column(
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
        modifier = modifier.clickable(onClick = onClick),
    ) {
        Surface(
            shape = RoundedCornerShape(14.dp),
            color = MaterialTheme.colorScheme.primaryContainer,
            modifier = Modifier.size(54.dp),
        ) {
            Icon(
                imageVector = icon,
                contentDescription = label,
                tint = MaterialTheme.colorScheme.primary,
                modifier = Modifier.padding(14.dp),
            )
        }
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AckNoticeCreateSheet(
    convId: String,
    onDismiss: () -> Unit,
    onSent: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var title by remember { mutableStateOf("") }
    var body by remember { mutableStateOf("") }
    var sending by remember { mutableStateOf(false) }

    ModalBottomSheet(
        onDismissRequest = { if (!sending) onDismiss() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text("发起收到通知", style = MaterialTheme.typography.titleLarge)
            OutlinedTextField(
                value = title,
                onValueChange = { title = it.take(80) },
                enabled = !sending,
                label = { Text("通知标题（可选）") },
                placeholder = { Text("例如：周例会时间变更") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            OutlinedTextField(
                value = body,
                onValueChange = { body = it },
                enabled = !sending,
                label = { Text("通知正文") },
                placeholder = { Text("成员点击「我已收到」即可自动统计确认人数") },
                maxLines = 5,
                modifier = Modifier.fillMaxWidth(),
            )
            Button(
                enabled = !sending && body.isNotBlank(),
                onClick = {
                    sending = true
                    scope.launch {
                        ReteEngineHolder.sendAckNotice(
                            convId = convId,
                            title = title.trim().ifBlank { "重要通知" },
                            body = body.trim(),
                        ).onSuccess {
                            onSent()
                        }.onFailure { err ->
                            Toast.makeText(
                                context,
                                ErrorHumanizer.humanize(err, "发送通知失败，请重试"),
                                Toast.LENGTH_SHORT,
                            ).show()
                        }
                        sending = false
                    }
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(if (sending) "发送中…" else "发送通知")
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun PollCreateSheet(
    convId: String,
    onDismiss: () -> Unit,
    onSent: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var mode by remember { mutableStateOf(FfiPollMode.SINGLE) }
    var title by remember { mutableStateOf("") }
    var description by remember { mutableStateOf("") }
    var options by remember { mutableStateOf(listOf("", "")) }
    var sending by remember { mutableStateOf(false) }

    ModalBottomSheet(
        onDismissRequest = { if (!sending) onDismiss() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text("发起投票 / 接龙", style = MaterialTheme.typography.titleLarge)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                listOf(
                    FfiPollMode.SINGLE to "单选投票",
                    FfiPollMode.MULTI to "多选投票",
                    FfiPollMode.JIELONG to "自由接龙",
                ).forEach { (m, label) ->
                    FilterChip(
                        selected = mode == m,
                        onClick = { mode = m },
                        label = { Text(label) },
                        colors = FilterChipDefaults.filterChipColors(
                            selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                            selectedLabelColor = MaterialTheme.reteColors.brandText,
                        ),
                    )
                }
            }
            OutlinedTextField(
                value = title,
                onValueChange = { title = it.take(120) },
                enabled = !sending,
                label = { Text("主题") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            OutlinedTextField(
                value = description,
                onValueChange = { description = it.take(300) },
                enabled = !sending,
                label = { Text("补充说明（可选）") },
                maxLines = 2,
                modifier = Modifier.fillMaxWidth(),
            )
            if (mode != FfiPollMode.JIELONG) {
                options.forEachIndexed { idx, value ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        OutlinedTextField(
                            value = value,
                            onValueChange = { updated ->
                                options = options.toMutableList().also { it[idx] = updated.take(80) }
                            },
                            enabled = !sending,
                            label = { Text("选项 ${idx + 1}") },
                            singleLine = true,
                            modifier = Modifier.weight(1f),
                        )
                        if (options.size > 2) {
                            IconButton(
                                enabled = !sending,
                                onClick = {
                                    options = options.toMutableList().also { it.removeAt(idx) }
                                },
                            ) {
                                Icon(Icons.Rounded.Close, contentDescription = "删除选项", modifier = Modifier.size(18.dp))
                            }
                        }
                    }
                }
                if (options.size < 12) {
                    TextButton(
                        enabled = !sending,
                        onClick = { options = options + "" },
                    ) {
                        Text("+ 添加选项")
                    }
                }
            }
            val cleanedOpts = options.map { it.trim() }.filter { it.isNotEmpty() }
            val canSubmit = !sending && title.isNotBlank() && (
                mode == FfiPollMode.JIELONG || cleanedOpts.size >= 2
                )
            Button(
                enabled = canSubmit,
                onClick = {
                    sending = true
                    scope.launch {
                        ReteEngineHolder.sendPollCard(
                            convId = convId,
                            mode = mode,
                            title = title.trim(),
                            description = description.trim(),
                            options = if (mode == FfiPollMode.JIELONG) emptyList() else cleanedOpts,
                        ).onSuccess {
                            onSent()
                        }.onFailure { err ->
                            Toast.makeText(
                                context,
                                ErrorHumanizer.humanize(err, "发起失败，请重试"),
                                Toast.LENGTH_SHORT,
                            ).show()
                        }
                        sending = false
                    }
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(if (sending) "发起中…" else if (mode == FfiPollMode.JIELONG) "发起接龙" else "发起投票")
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun RaffleCreateSheet(
    convId: String,
    onDismiss: () -> Unit,
    onSent: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var mode by remember { mutableStateOf("signup") } // "signup" | "blind_box"
    var subMode by remember { mutableStateOf(FfiRaffleSubMode.DRAW) }
    var revealMode by remember { mutableStateOf(FfiBlindBoxRevealMode.AFTER_ALL_DRAWN) }
    var title by remember { mutableStateOf("") }
    var description by remember { mutableStateOf("") }
    var drawCountText by remember { mutableStateOf("1") }
    var groupCountText by remember { mutableStateOf("2") }
    var maxParticipantsText by remember { mutableStateOf("") }
    var poolText by remember { mutableStateOf("") }
    var sending by remember { mutableStateOf(false) }

    ModalBottomSheet(
        onDismissRequest = { if (!sending) onDismiss() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text("发起互动抓阄", style = MaterialTheme.typography.titleLarge)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(
                    selected = mode == "signup",
                    onClick = { mode = "signup" },
                    label = { Text("报名抽签") },
                    colors = FilterChipDefaults.filterChipColors(
                        selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                        selectedLabelColor = MaterialTheme.reteColors.brandText,
                    ),
                )
                FilterChip(
                    selected = mode == "blind_box",
                    onClick = { mode = "blind_box" },
                    label = { Text("盲盒签筒") },
                    colors = FilterChipDefaults.filterChipColors(
                        selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                        selectedLabelColor = MaterialTheme.reteColors.brandText,
                    ),
                )
            }
            OutlinedTextField(
                value = title,
                onValueChange = { title = it.take(120) },
                enabled = !sending,
                label = { Text("抓阄主题") },
                placeholder = { Text(if (mode == "signup") "例如：本周值班抽签" else "例如：年终分组盲盒") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            OutlinedTextField(
                value = description,
                onValueChange = { description = it.take(300) },
                enabled = !sending,
                label = { Text("规则说明（可选）") },
                maxLines = 2,
                modifier = Modifier.fillMaxWidth(),
            )

            if (mode == "signup") {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf(
                        FfiRaffleSubMode.DRAW to "抽人",
                        FfiRaffleSubMode.ORDER to "随机排序",
                        FfiRaffleSubMode.GROUP to "平均分组",
                    ).forEach { (sm, label) ->
                        FilterChip(
                            selected = subMode == sm,
                            onClick = { subMode = sm },
                            label = { Text(label) },
                            colors = FilterChipDefaults.filterChipColors(
                                selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                                selectedLabelColor = MaterialTheme.reteColors.brandText,
                            ),
                        )
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    if (subMode == FfiRaffleSubMode.DRAW) {
                        OutlinedTextField(
                            value = drawCountText,
                            onValueChange = { drawCountText = it.filter(Char::isDigit).take(2) },
                            enabled = !sending,
                            label = { Text("抽取人数") },
                            singleLine = true,
                            modifier = Modifier.weight(1f),
                        )
                    } else if (subMode == FfiRaffleSubMode.GROUP) {
                        OutlinedTextField(
                            value = groupCountText,
                            onValueChange = { groupCountText = it.filter(Char::isDigit).take(2) },
                            enabled = !sending,
                            label = { Text("分组数量") },
                            singleLine = true,
                            modifier = Modifier.weight(1f),
                        )
                    }
                    OutlinedTextField(
                        value = maxParticipantsText,
                        onValueChange = { maxParticipantsText = it.filter(Char::isDigit).take(3) },
                        enabled = !sending,
                        label = { Text("人数上限（可选）") },
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                    )
                }
            } else {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilterChip(
                        selected = revealMode == FfiBlindBoxRevealMode.AFTER_ALL_DRAWN,
                        onClick = { revealMode = FfiBlindBoxRevealMode.AFTER_ALL_DRAWN },
                        label = { Text("抽完统一揭晓") },
                        colors = FilterChipDefaults.filterChipColors(
                            selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                            selectedLabelColor = MaterialTheme.reteColors.brandText,
                        ),
                    )
                    FilterChip(
                        selected = revealMode == FfiBlindBoxRevealMode.IMMEDIATE,
                        onClick = { revealMode = FfiBlindBoxRevealMode.IMMEDIATE },
                        label = { Text("即抽即看") },
                        colors = FilterChipDefaults.filterChipColors(
                            selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                            selectedLabelColor = MaterialTheme.reteColors.brandText,
                        ),
                    )
                }
                OutlinedTextField(
                    value = poolText,
                    onValueChange = { poolText = it },
                    enabled = !sending,
                    label = { Text("签面池（每行一签，至少 2 签）") },
                    placeholder = { Text("一等奖\n二等奖\n三等奖") },
                    minLines = 3,
                    maxLines = 6,
                    modifier = Modifier.fillMaxWidth(),
                )
            }

            val poolItems = poolText.lines().map { it.trim() }.filter { it.isNotEmpty() }
            val canSubmit = !sending && title.isNotBlank() && (
                mode == "signup" || poolItems.size >= 2
                )
            Button(
                enabled = canSubmit,
                onClick = {
                    sending = true
                    scope.launch {
                        val res = if (mode == "signup") {
                            val drawCount = drawCountText.toUShortOrNull()?.coerceIn(1u, 64u) ?: 1u
                            val groupCount = groupCountText.toUShortOrNull()?.coerceIn(2u, 32u) ?: 2u
                            val maxParts = maxParticipantsText.toUShortOrNull()?.takeIf { it >= 2u }
                            ReteEngineHolder.sendSignupRaffleCard(
                                convId = convId,
                                title = title.trim(),
                                description = description.trim(),
                                subMode = subMode,
                                drawCount = drawCount,
                                groupCount = groupCount,
                                maxParticipants = maxParts,
                            )
                        } else {
                            ReteEngineHolder.sendBlindBoxRaffleCard(
                                convId = convId,
                                title = title.trim(),
                                description = description.trim(),
                                pool = poolItems,
                                revealMode = revealMode,
                            )
                        }
                        res.onSuccess {
                            onSent()
                        }.onFailure { err ->
                            Toast.makeText(
                                context,
                                ErrorHumanizer.humanize(err, "发起抓阄失败，请重试"),
                                Toast.LENGTH_SHORT,
                            ).show()
                        }
                        sending = false
                    }
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(if (sending) "发起中…" else "发起抓阄")
            }
        }
    }
}
