package com.limes.android.ui.screens.profile

import android.content.ClipboardManager
import android.content.Context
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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.material.icons.rounded.Restore
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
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
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.limes.android.BuildConfig
import com.limes.android.core.ReteEngineHolder
import com.limes.android.ffi.FfiOwnDevice
import com.limes.android.ffi.FfiPairingQrInfo
import com.limes.android.ui.components.DeviceTypeBadge
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.shortHexId
import com.limes.android.ui.screens.PairingConfirmSheetContent
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

internal fun readClipboardText(context: Context): String = runCatching {
    val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
    val clip = cm?.primaryClip ?: return@runCatching ""
    if (clip.itemCount <= 0) return@runCatching ""
    clip.getItemAt(0)?.coerceToText(context)?.toString().orEmpty()
}.getOrDefault("")

@Composable
internal fun StatusKeyValueRow(
    label: String,
    value: String,
    monospace: Boolean = false,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(modifier = Modifier.width(12.dp))
        Text(
            text = value,
            style = MaterialTheme.typography.bodySmall,
            fontFamily = if (monospace) FontFamily.Monospace else FontFamily.Default,
            fontWeight = FontWeight.Medium,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            textAlign = TextAlign.End,
            modifier = Modifier.weight(1f, fill = false),
        )
    }
}

@Composable
internal fun ProfileMenuRow(
    icon: ImageVector,
    title: String,
    subtitle: String,
    trailing: (@Composable () -> Unit)? = null,
    onClick: () -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(horizontal = 16.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Surface(
            shape = RoundedCornerShape(9.dp),
            color = MaterialTheme.colorScheme.surfaceVariant,
            modifier = Modifier.size(34.dp),
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(7.dp),
            )
        }
        Spacer(modifier = Modifier.width(12.dp))
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(text = title, style = MaterialTheme.typography.bodyLarge)
            Text(
                text = subtitle,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (trailing != null) {
            Spacer(modifier = Modifier.width(8.dp))
            trailing()
            Spacer(modifier = Modifier.width(4.dp))
        }
        Icon(
            imageVector = Icons.Rounded.ChevronRight,
            contentDescription = null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f),
            modifier = Modifier.size(20.dp),
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AvatarPickerSheet(
    hasCustomAvatar: Boolean,
    updatingAvatar: Boolean,
    onDismiss: () -> Unit,
    onPickFromGallery: () -> Unit,
    onClearAvatar: () -> Unit,
) {
    ModalBottomSheet(
        onDismissRequest = { if (!updatingAvatar) onDismiss() },
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Text(
                text = "更换个人头像",
                style = MaterialTheme.typography.titleMedium,
                modifier = Modifier.padding(bottom = 8.dp),
            )
            ProfileMenuRow(
                icon = Icons.Rounded.PhotoLibrary,
                title = "从相册选择图片",
                subtitle = "自动缩放至 512×512 并压缩至 512 KB 以内",
                onClick = onPickFromGallery,
            )
            if (hasCustomAvatar) {
                HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
                ProfileMenuRow(
                    icon = Icons.Rounded.Restore,
                    title = "恢复默认头像",
                    subtitle = "清除自定义头像并同步至其他设备",
                    onClick = onClearAvatar,
                )
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun PairingPasteSheet(
    onDismiss: () -> Unit,
    onPaired: (String) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var rawPayload by remember { mutableStateOf("") }
    var previewInfo by remember { mutableStateOf<FfiPairingQrInfo?>(null) }
    var isParsing by remember { mutableStateOf(false) }
    var isConfirming by remember { mutableStateOf(false) }
    var confirmJob by remember { mutableStateOf<Job?>(null) }
    var pairingError by remember { mutableStateOf<String?>(null) }

    fun cancelConfirm() {
        val job = confirmJob
        confirmJob = null
        job?.cancel()
        isConfirming = false
    }

    DisposableEffect(Unit) {
        onDispose {
            val job = confirmJob
            confirmJob = null
            job?.cancel()
        }
    }

    ModalBottomSheet(
        onDismissRequest = {
            cancelConfirm()
            onDismiss()
        },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        val info = previewInfo
        if (info != null) {
            PairingConfirmSheetContent(
                info = info,
                isConfirming = isConfirming,
                rescanLabel = "返回修改",
                onRescan = {
                    if (isConfirming) {
                        cancelConfirm()
                    } else {
                        previewInfo = null
                    }
                },
                onConfirm = {
                    if (isConfirming) return@PairingConfirmSheetContent
                    isConfirming = true
                    val payloadToConfirm = rawPayload.trim()
                    confirmJob = scope.launch {
                        val activeJob = currentCoroutineContext()[Job]
                        try {
                            val result = withTimeoutOrNull(18_000L) {
                                ReteEngineHolder.confirmPairingPayload(payloadToConfirm)
                            }
                            if (confirmJob !== activeJob) return@launch
                            if (result == null) {
                                isConfirming = false
                                Toast.makeText(
                                    context,
                                    "连接超时，请确认两台设备在同一局域网",
                                    Toast.LENGTH_LONG,
                                ).show()
                                return@launch
                            }
                            result
                                .onSuccess { msg ->
                                    isConfirming = false
                                    onPaired(msg)
                                }
                                .onFailure { err ->
                                    if (err is CancellationException) throw err
                                    isConfirming = false
                                    Toast.makeText(
                                        context,
                                        ErrorHumanizer.humanize(err, "绑定失败，请确认两台设备在同一局域网"),
                                        Toast.LENGTH_LONG,
                                    ).show()
                                }
                        } catch (ce: CancellationException) {
                            isConfirming = false
                            throw ce
                        } finally {
                            if (confirmJob === activeJob) {
                                confirmJob = null
                            }
                        }
                    }
                },
            )
        } else {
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
                Text("绑定我的电脑", style = MaterialTheme.typography.titleLarge)
                Text(
                    text = "你也可以复制电脑端「我的设备 → 扫码绑定」生成的配对码内容并粘贴到下方，解析核对后完成绑定。",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                OutlinedTextField(
                    value = rawPayload,
                    onValueChange = {
                        rawPayload = it
                        pairingError = null
                    },
                    enabled = !isParsing,
                    label = { Text("配对码内容") },
                    isError = pairingError != null,
                    supportingText = pairingError?.let { msg -> { Text(msg) } },
                    maxLines = 5,
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    TextButton(
                        enabled = !isParsing,
                        onClick = {
                            val clip = readClipboardText(context)
                            if (clip.isNotBlank()) {
                                rawPayload = clip
                                pairingError = null
                            } else {
                                Toast.makeText(context, "剪贴板为空", Toast.LENGTH_SHORT).show()
                            }
                        },
                    ) {
                        Text("从剪贴板粘贴")
                    }
                    Spacer(modifier = Modifier.weight(1f))
                    Button(
                        enabled = !isParsing && rawPayload.isNotBlank(),
                        onClick = {
                            isParsing = true
                            pairingError = null
                            scope.launch {
                                ReteEngineHolder.parsePairingQr(rawPayload.trim())
                                    .onSuccess { parsed -> previewInfo = parsed }
                                    .onFailure { err ->
                                        pairingError = ErrorHumanizer.humanize(err, "配对码格式无效，请在电脑端重新生成")
                                    }
                                isParsing = false
                            }
                        },
                    ) {
                        if (isParsing) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(15.dp),
                                strokeWidth = 2.dp,
                                color = MaterialTheme.colorScheme.onPrimary,
                            )
                            Spacer(modifier = Modifier.width(6.dp))
                            Text("解析中…")
                        } else {
                            Text("解析并核对")
                        }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun OwnDevicesSheet(
    ownDevices: List<FfiOwnDevice>,
    loadingDevices: Boolean,
    revokingIds: Set<String>,
    onDismiss: () -> Unit,
    onRequestRevoke: (FfiOwnDevice) -> Unit,
) {
    val busyTextColor = MaterialTheme.reteColors.statusBusyText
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
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text("我的设备", style = MaterialTheme.typography.titleLarge)
            when {
                loadingDevices && ownDevices.isEmpty() -> {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(vertical = 28.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        CircularProgressIndicator(modifier = Modifier.size(24.dp), strokeWidth = 2.dp)
                    }
                }
                ownDevices.isEmpty() -> {
                    Text(
                        text = "暂无其他已绑定设备。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                else -> {
                    ownDevices.forEach { dev ->
                        val revoking = dev.deviceId in revokingIds
                        SectionCard {
                            Row(
                                modifier = Modifier.padding(12.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Column(
                                    modifier = Modifier.weight(1f),
                                    verticalArrangement = Arrangement.spacedBy(3.dp),
                                ) {
                                    Row(
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    ) {
                                        DeviceTypeBadge(dev.deviceType)
                                        Text(
                                            text = dev.deviceName + if (dev.isCurrent) "（本机）" else "",
                                            style = MaterialTheme.typography.titleSmall,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                            modifier = Modifier.weight(1f, fill = false),
                                        )
                                    }
                                    Text(
                                        text = when {
                                            dev.isRevoked -> "已吊销"
                                            else -> "${dev.routeLabel} · ${shortHexId(dev.deviceId)}"
                                        },
                                        style = MaterialTheme.typography.bodySmall,
                                        color = if (dev.isRevoked) busyTextColor else MaterialTheme.colorScheme.onSurfaceVariant,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                                if (!dev.isCurrent && !dev.isRevoked) {
                                    IconButton(
                                        enabled = !revoking,
                                        onClick = { onRequestRevoke(dev) },
                                    ) {
                                        Icon(
                                            imageVector = Icons.Rounded.DeleteOutline,
                                            contentDescription = "吊销设备",
                                            tint = busyTextColor,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
internal fun RevokeDeviceConfirmDialog(
    device: FfiOwnDevice,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    val busyTextColor = MaterialTheme.reteColors.statusBusyText
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("确认吊销设备") },
        text = {
            Text("吊销「${device.deviceName}」后，该设备将无法继续同步消息或接收剪贴板，如需恢复需重新扫码绑定。")
        },
        confirmButton = {
            TextButton(onClick = onConfirm) {
                Text("确认吊销", color = busyTextColor)
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("取消") }
        },
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ClipboardPushSheet(
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var clipText by remember { mutableStateOf(readClipboardText(context)) }
    var isPushing by remember { mutableStateOf(false) }

    ModalBottomSheet(
        onDismissRequest = { if (!isPushing) onDismiss() },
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
            Text("推送剪贴板至电脑", style = MaterialTheme.typography.titleLarge)
            Text(
                text = "仅会发送给已绑定的同账号在线设备，其他同事无法查看。",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            OutlinedTextField(
                value = clipText,
                onValueChange = { clipText = it },
                enabled = !isPushing,
                label = { Text("要推送的文字") },
                maxLines = 5,
                modifier = Modifier.fillMaxWidth(),
            )
            Button(
                enabled = !isPushing && clipText.isNotBlank(),
                onClick = {
                    isPushing = true
                    scope.launch {
                        ReteEngineHolder.pushClipboardText(clipText)
                            .onSuccess { count ->
                                onDismiss()
                                val tip = if (count > 0u) "已推送至 $count 台自有设备" else "当前没有其他同账号在线设备"
                                Toast.makeText(context, tip, Toast.LENGTH_SHORT).show()
                            }
                            .onFailure { err ->
                                Toast.makeText(
                                    context,
                                    ErrorHumanizer.humanize(err, "推送失败，请重试"),
                                    Toast.LENGTH_SHORT,
                                ).show()
                            }
                        isPushing = false
                    }
                },
                modifier = Modifier.align(Alignment.End),
            ) {
                if (isPushing) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(15.dp),
                        strokeWidth = 2.dp,
                        color = MaterialTheme.colorScheme.onPrimary,
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text("推送中…")
                } else {
                    Text("立即推送")
                }
            }
        }
    }
}

@Composable
internal fun AboutReteDialog(
    onDismiss: () -> Unit,
) {
    var versionTapCount by remember { mutableIntStateOf(0) }
    val showLoEasterEgg = versionTapCount >= 5
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("关于 Rete") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(
                    text = "Rete v${BuildConfig.VERSION_NAME}",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.clickable { versionTapCount++ },
                )
                Text(
                    text = "局域网通信 端到端加密 跃点传输",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.reteColors.brandText,
                )
                HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text(
                        text = "“1969 年，加州大学洛杉矶分校与斯坦福研究院通过电话专线实现了第一次计算机通讯。这是现代互联网的开端。”",
                        style = MaterialTheme.typography.bodySmall.copy(
                            fontFamily = FontFamily.Serif,
                            fontStyle = FontStyle.Italic,
                            lineHeight = 20.sp,
                        ),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Text(
                        text = "Rete · by Z",
                        style = MaterialTheme.typography.labelSmall.copy(
                            fontFamily = FontFamily.Serif,
                            fontStyle = FontStyle.Italic,
                            letterSpacing = 0.5.sp,
                        ),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.End,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (showLoEasterEgg) {
                        Spacer(modifier = Modifier.height(2.dp))
                        Text(
                            text = "1969.10.29 · “LO” — 致敬每一次纯粹的连接",
                            style = MaterialTheme.typography.labelSmall.copy(
                                fontFamily = FontFamily.Serif,
                                fontStyle = FontStyle.Italic,
                            ),
                            color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.85f),
                            textAlign = TextAlign.Center,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = onDismiss) { Text("关闭") }
        },
    )
}

@Composable
internal fun EditProfileDialog(
    initialName: String,
    initialDepartment: String,
    initialStatus: String,
    initialOfflineNotice: String,
    onDismiss: () -> Unit,
    onSaved: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    var name by remember { mutableStateOf(initialName) }
    var dept by remember { mutableStateOf(initialDepartment) }
    var status by remember { mutableStateOf(initialStatus) }
    var offline by remember { mutableStateOf(initialOfflineNotice) }
    var saving by remember { mutableStateOf(false) }
    var nameError by remember { mutableStateOf<String?>(null) }
    var saveError by remember { mutableStateOf<String?>(null) }

    AlertDialog(
        onDismissRequest = { if (!saving) onDismiss() },
        title = { Text("编辑个人资料") },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedTextField(
                    value = name,
                    onValueChange = {
                        name = it.take(32)
                        nameError = null
                        saveError = null
                    },
                    enabled = !saving,
                    label = { Text("昵称 / 姓名") },
                    isError = nameError != null,
                    supportingText = nameError?.let { msg -> { Text(msg) } },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = dept,
                    onValueChange = { dept = it.take(32); saveError = null },
                    enabled = !saving,
                    label = { Text("部门") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = status,
                    onValueChange = { status = it.take(64); saveError = null },
                    enabled = !saving,
                    label = { Text("个性签名") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = offline,
                    onValueChange = { offline = it.take(120); saveError = null },
                    enabled = !saving,
                    label = { Text("离线留言（同事离线发消息时展示）") },
                    maxLines = 2,
                    modifier = Modifier.fillMaxWidth(),
                )
                if (saveError != null) {
                    Text(
                        text = saveError.orEmpty(),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.reteColors.statusBusyText,
                    )
                }
            }
        },
        confirmButton = {
            Button(
                enabled = !saving,
                onClick = {
                    val trimmedName = name.trim()
                    if (trimmedName.isEmpty()) {
                        nameError = "昵称不能为空"
                        return@Button
                    }
                    saving = true
                    saveError = null
                    scope.launch {
                        ReteEngineHolder.updateProfile(
                            displayName = trimmedName,
                            department = dept.trim(),
                            statusText = status.trim(),
                            offlineNotice = offline.trim(),
                        ).onSuccess {
                            saving = false
                            onSaved()
                        }.onFailure { err ->
                            saving = false
                            saveError = ErrorHumanizer.humanize(err, "保存失败，请重试")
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
