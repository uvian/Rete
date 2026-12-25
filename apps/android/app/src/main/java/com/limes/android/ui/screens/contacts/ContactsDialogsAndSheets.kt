package com.limes.android.ui.screens.contacts

import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.InsertDriveFile
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.core.FileUriHelper
import com.limes.android.core.ReteEngineHolder
import com.limes.android.ffi.FfiBroadcastStatus
import com.limes.android.ffi.FfiPeerInfo
import com.limes.android.ui.components.ColleagueMultiPickerList
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.screens.DEFAULT_PEER_PORT
import com.limes.android.ui.screens.parseManualPeerEndpoint
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@Composable
internal fun ManualConnectDialog(
    onDismiss: () -> Unit,
    onConnectSuccess: (String) -> Unit,
) {
    val scope = rememberCoroutineScope()
    var input by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var connecting by remember { mutableStateOf(false) }

    AlertDialog(
        onDismissRequest = { if (!connecting) onDismiss() },
        title = { Text("手动连接同事") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = "适用于跨网段或受限办公网络，输入对方 IP 与端口（默认 $DEFAULT_PEER_PORT）。",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                OutlinedTextField(
                    value = input,
                    onValueChange = {
                        input = it
                        error = null
                    },
                    enabled = !connecting,
                    placeholder = { Text("例如 192.168.1.50:$DEFAULT_PEER_PORT", fontFamily = FontFamily.Monospace) },
                    isError = error != null,
                    supportingText = error?.let { msg -> { Text(msg) } },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            Button(
                enabled = !connecting,
                onClick = {
                    val parsed = parseManualPeerEndpoint(input)
                    parsed.onFailure { err ->
                        error = err.message ?: "请输入有效的 IP 地址和端口"
                    }.onSuccess { (ip, port) ->
                        connecting = true
                        error = null
                        scope.launch {
                            ReteEngineHolder.addManualPeer(ip, port)
                                .onSuccess { rt ->
                                    connecting = false
                                    onConnectSuccess("已连接 ${rt.displayName}（${rt.routeLabel}）")
                                }
                                .onFailure { err ->
                                    connecting = false
                                    error = ErrorHumanizer.humanize(err, "连接失败，请确认对方设备在线")
                                }
                        }
                    }
                },
            ) {
                if (connecting) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(15.dp),
                        strokeWidth = 2.dp,
                        color = MaterialTheme.colorScheme.onPrimary,
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text("连接中…")
                } else {
                    Text("连接")
                }
            }
        },
        dismissButton = {
            TextButton(enabled = !connecting, onClick = onDismiss) { Text("取消") }
        },
    )
}

@Composable
internal fun TeamPasscodeDialog(
    current: String,
    onDismiss: () -> Unit,
    onSaved: (String) -> Unit,
) {
    val scope = rememberCoroutineScope()
    var passcode by remember(current) { mutableStateOf(current) }
    var saving by remember { mutableStateOf(false) }
    var errorMsg by remember { mutableStateOf<String?>(null) }

    AlertDialog(
        onDismissRequest = { if (!saving) onDismiss() },
        title = { Text("团队暗号") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = "留空表示同局域网默认互通；填写相同暗号的设备才会彼此发现与通信。",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                OutlinedTextField(
                    value = passcode,
                    onValueChange = {
                        passcode = it.take(64)
                        errorMsg = null
                    },
                    enabled = !saving,
                    label = { Text("团队暗号（可留空）") },
                    isError = errorMsg != null,
                    supportingText = errorMsg?.let { msg -> { Text(msg) } },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            Button(
                enabled = !saving,
                onClick = {
                    val trimmed = passcode.trim()
                    saving = true
                    errorMsg = null
                    scope.launch {
                        ReteEngineHolder.setNetworkId(trimmed)
                            .onSuccess {
                                saving = false
                                onSaved(trimmed)
                            }
                            .onFailure { err ->
                                saving = false
                                errorMsg = ErrorHumanizer.humanize(err, "保存失败，请重试")
                            }
                    }
                },
            ) { Text(if (saving) "保存中…" else "保存") }
        },
        dismissButton = {
            TextButton(enabled = !saving, onClick = onDismiss) { Text("取消") }
        },
    )
}

@Composable
internal fun RemarkEditDialog(
    peer: FfiPeerInfo,
    onDismiss: () -> Unit,
    onSaved: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    var text by remember(peer.userId) { mutableStateOf(peer.remark) }
    var saving by remember { mutableStateOf(false) }
    var errorMsg by remember { mutableStateOf<String?>(null) }

    AlertDialog(
        onDismissRequest = { if (!saving) onDismiss() },
        title = { Text("修改备注") },
        text = {
            OutlinedTextField(
                value = text,
                onValueChange = {
                    text = it.take(32)
                    errorMsg = null
                },
                enabled = !saving,
                label = { Text("备注名（仅本地可见）") },
                isError = errorMsg != null,
                supportingText = errorMsg?.let { msg -> { Text(msg) } },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
        },
        confirmButton = {
            Button(
                enabled = !saving,
                onClick = {
                    saving = true
                    errorMsg = null
                    scope.launch {
                        ReteEngineHolder.setPeerRemark(peer.userId, text.trim())
                            .onSuccess {
                                saving = false
                                onSaved()
                            }
                            .onFailure { err ->
                                saving = false
                                errorMsg = ErrorHumanizer.humanize(err, "更新备注失败，请重试")
                            }
                    }
                },
            ) { Text(if (saving) "保存中…" else "保存") }
        },
        dismissButton = {
            TextButton(enabled = !saving, onClick = onDismiss) { Text("取消") }
        },
    )
}

@Composable
fun NudgeSendDialog(
    targetName: String,
    onDismiss: () -> Unit,
    onSend: (String) -> Unit,
) {
    var message by remember { mutableStateOf("请看下消息，有急事找你。") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("震动呼唤 · $targetName", maxLines = 1, overflow = TextOverflow.Ellipsis) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = "对方电脑会弹出置顶提醒，手机会震动提示（15 秒内最多 1 次）。",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                OutlinedTextField(
                    value = message,
                    onValueChange = { message = it.take(200) },
                    label = { Text("呼唤内容") },
                    supportingText = { Text("${message.length}/200") },
                    maxLines = 4,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            Button(onClick = { onSend(message.trim().ifBlank { "呼唤了你" }) }) {
                Text("发送呼唤")
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("取消") }
        },
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun BroadcastBottomSheet(
    colleagues: List<FfiPeerInfo>,
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var searchQuery by remember { mutableStateOf("") }
    var selectedUserIds by remember { mutableStateOf<Set<String>>(emptySet()) }
    var mode by remember { mutableStateOf("text") } // "text" | "file"
    var messageText by remember { mutableStateOf("") }
    var pickedFileUri by remember { mutableStateOf<android.net.Uri?>(null) }
    var pickedFileName by remember { mutableStateOf<String?>(null) }
    var sending by remember { mutableStateOf(false) }
    var resultSummary by remember { mutableStateOf<String?>(null) }

    val filePicker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocument(),
    ) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        pickedFileUri = uri
        scope.launch {
            pickedFileName = withContext(Dispatchers.IO) {
                FileUriHelper.peekDisplayName(context, uri)
            }
        }
    }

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
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text("批量群发（免建群）", style = MaterialTheme.typography.titleLarge)

            val summary = resultSummary
            if (summary != null) {
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = MaterialTheme.colorScheme.primaryContainer,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        text = summary,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.reteColors.brandText,
                        modifier = Modifier.padding(14.dp),
                    )
                }
                Button(
                    onClick = onDismiss,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text("完成")
                }
                return@Column
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                FilterChip(
                    selected = mode == "text",
                    onClick = { mode = "text" },
                    label = { Text("群发文字") },
                    colors = FilterChipDefaults.filterChipColors(
                        selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                        selectedLabelColor = MaterialTheme.reteColors.brandText,
                    ),
                )
                FilterChip(
                    selected = mode == "file",
                    onClick = { mode = "file" },
                    label = { Text("群发文件") },
                    colors = FilterChipDefaults.filterChipColors(
                        selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                        selectedLabelColor = MaterialTheme.reteColors.brandText,
                    ),
                )
                Spacer(modifier = Modifier.weight(1f))
                Text(
                    text = "已选 ${selectedUserIds.size} 人",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            if (mode == "text") {
                OutlinedTextField(
                    value = messageText,
                    onValueChange = { messageText = it },
                    enabled = !sending,
                    label = { Text("群发内容（独立发送至每位同事单聊）") },
                    maxLines = 4,
                    modifier = Modifier.fillMaxWidth(),
                )
            } else {
                OutlinedButton(
                    enabled = !sending,
                    onClick = { filePicker.launch(arrayOf("*/*")) },
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Rounded.InsertDriveFile,
                        contentDescription = null,
                        modifier = Modifier.size(18.dp),
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(
                        text = pickedFileName ?: "选择要群发的本地文件",
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }

            ColleagueMultiPickerList(
                colleagues = colleagues,
                selectedUserIds = selectedUserIds,
                onSelectionChange = { selectedUserIds = it },
                searchQuery = searchQuery,
                onSearchQueryChange = { searchQuery = it },
                searchPlaceholder = "搜索同事姓名或部门",
                emptyText = "暂无可选同事",
                noMatchText = "暂无可选同事",
                enabled = !sending,
                showSelectAllOnline = true,
                showClearButton = true,
                showDepartmentInSubtitle = true,
                maxListHeight = 260.dp,
            )

            val canSend = !sending && selectedUserIds.isNotEmpty() && (
                (mode == "text" && messageText.isNotBlank()) ||
                    (mode == "file" && pickedFileUri != null)
                )
            Button(
                enabled = canSend,
                onClick = {
                    val targets = selectedUserIds.toList()
                    sending = true
                    scope.launch {
                        val res = if (mode == "text") {
                            ReteEngineHolder.broadcastTextMessage(targets, messageText.trim())
                        } else {
                            val uri = pickedFileUri ?: return@launch
                            val copyRes = withContext(Dispatchers.IO) {
                                FileUriHelper.copyUriToCache(context, uri)
                            }
                            val cachedFile = copyRes.getOrElse { err ->
                                sending = false
                                Toast.makeText(
                                    context,
                                    ErrorHumanizer.humanize(err, "读取所选文件失败"),
                                    Toast.LENGTH_SHORT,
                                ).show()
                                return@launch
                            }
                            ReteEngineHolder.broadcastFile(targets, cachedFile.absolutePath)
                        }
                        res.onSuccess { report ->
                            var delivered = 0
                            var offline = 0
                            var queued = 0
                            var failed = 0
                            report.outcomes.forEach { o ->
                                when (o.status) {
                                    is FfiBroadcastStatus.Delivered -> delivered++
                                    is FfiBroadcastStatus.QueuedOffline -> offline++
                                    is FfiBroadcastStatus.QueuedTransfer -> queued++
                                    is FfiBroadcastStatus.Failed -> failed++
                                }
                            }
                            val parts = buildList {
                                if (delivered > 0) add("实时送达 $delivered")
                                if (offline > 0) add("离线暂存 $offline")
                                if (queued > 0) add("传输队列 $queued")
                                if (failed > 0) add("失败 $failed")
                            }
                            resultSummary = "已向 ${report.outcomes.size} 位同事发起群发\n${parts.joinToString(" · ").ifEmpty { "已完成" }}"
                        }.onFailure { err ->
                            Toast.makeText(
                                context,
                                ErrorHumanizer.humanize(err, "群发失败，请重试"),
                                Toast.LENGTH_SHORT,
                            ).show()
                        }
                        sending = false
                    }
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                if (sending) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(16.dp),
                        strokeWidth = 2.dp,
                        color = MaterialTheme.colorScheme.onPrimary,
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text("发送中…")
                } else {
                    Text(if (mode == "text") "发送给 ${selectedUserIds.size} 位同事" else "群发文件给 ${selectedUserIds.size} 位同事")
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun CreateGroupBottomSheet(
    colleagues: List<FfiPeerInfo>,
    onDismiss: () -> Unit,
    onCreatedOpenChat: (convId: String, title: String) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var groupName by remember { mutableStateOf("") }
    var searchQuery by remember { mutableStateOf("") }
    var selectedUserIds by remember { mutableStateOf<Set<String>>(emptySet()) }
    var creating by remember { mutableStateOf(false) }
    var errorMsg by remember { mutableStateOf<String?>(null) }

    ModalBottomSheet(
        onDismissRequest = { if (!creating) onDismiss() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .imePadding()
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("发起群聊", style = MaterialTheme.typography.titleLarge)
                Text(
                    text = "已选 ${selectedUserIds.size} 人（不含自己）",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            OutlinedTextField(
                value = groupName,
                onValueChange = {
                    groupName = it.take(48)
                    errorMsg = null
                },
                enabled = !creating,
                label = { Text("群聊名称") },
                placeholder = { Text("例如：设计评审小组") },
                isError = errorMsg != null,
                supportingText = errorMsg?.let { msg -> { Text(msg) } },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )

            ColleagueMultiPickerList(
                colleagues = colleagues,
                selectedUserIds = selectedUserIds,
                onSelectionChange = { selectedUserIds = it },
                searchQuery = searchQuery,
                onSearchQueryChange = { searchQuery = it },
                searchPlaceholder = "搜索要邀请的同事",
                emptyText = "暂无可邀请的同事，可先创建群聊后随时拉人。",
                noMatchText = "未找到匹配同事",
                enabled = !creating,
                showSelectAllOnline = false,
                showClearButton = false,
                showDepartmentInSubtitle = true,
                maxListHeight = 260.dp,
            )

            Button(
                enabled = !creating && groupName.isNotBlank(),
                onClick = {
                    val cleanName = groupName.trim()
                    if (cleanName.isEmpty()) {
                        errorMsg = "请输入群聊名称"
                        return@Button
                    }
                    creating = true
                    errorMsg = null
                    scope.launch {
                        ReteEngineHolder.createGroup(cleanName, selectedUserIds.toList())
                            .onSuccess { detail ->
                                Toast.makeText(context, "已创建群聊「${detail.title}」", Toast.LENGTH_SHORT).show()
                                onCreatedOpenChat(detail.convId, detail.title)
                            }
                            .onFailure { err ->
                                errorMsg = ErrorHumanizer.humanize(err, "创建群聊失败，请重试")
                            }
                        creating = false
                    }
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                if (creating) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(16.dp),
                        strokeWidth = 2.dp,
                        color = MaterialTheme.colorScheme.onPrimary,
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text("创建中…")
                } else {
                    Text("创建群聊（${selectedUserIds.size + 1} 人）")
                }
            }
        }
    }
}
