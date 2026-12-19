package com.limes.android.ui.screens

import android.content.ClipboardManager
import android.content.Context
import android.widget.Toast
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.ContentPasteGo
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Devices
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Fingerprint
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Lan
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Refresh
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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.BuildConfig
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.ffi.FfiOwnDevice
import com.limes.android.ffi.FfiPresenceStatus
import com.limes.android.ui.components.AvatarBadge
import com.limes.android.ui.components.DeviceTypeBadge
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.presenceLabel
import com.limes.android.ui.components.shortHexId
import com.limes.android.ui.theme.StatusBusy
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.launch

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ProfileTabScreen(uiState: ReteUiState) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val profile = uiState.profile
    val net = uiState.networkStatus

    var showEditProfile by remember { mutableStateOf(false) }
    var showPairingSheet by remember { mutableStateOf(false) }
    var showDevicesSheet by remember { mutableStateOf(false) }
    var showClipboardSheet by remember { mutableStateOf(false) }
    var showAppLockDialog by remember { mutableStateOf(false) }
    var showAboutDialog by remember { mutableStateOf(false) }
    var ownDevices by remember { mutableStateOf<List<FfiOwnDevice>>(emptyList()) }

    val activeNic = net?.nics?.firstOrNull()
    val activeIp = activeNic?.ip ?: uiState.wifiHintIp ?: "等待连接局域网"
    val nicLabel = activeNic?.name ?: uiState.wifiHintInterface ?: "未检测到无线/有线网口"

    LazyColumn(
        modifier = Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background),
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        // Profile Card + 4-state presence selector
        item {
            SectionCard {
                Column(
                    modifier = Modifier.padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable { showEditProfile = true },
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        AvatarBadge(
                            name = profile?.displayName ?: "我",
                            seed = profile?.userId ?: "self",
                            size = 56.dp,
                            showPresenceDot = true,
                            isOnline = true,
                            presence = profile?.presence ?: FfiPresenceStatus.ONLINE,
                        )
                        Spacer(modifier = Modifier.width(14.dp))
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(3.dp),
                        ) {
                            Text(
                                text = profile?.displayName?.ifBlank { "未命名用户" } ?: "加载中…",
                                style = MaterialTheme.typography.titleLarge,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = listOfNotNull(
                                    profile?.department?.takeIf { it.isNotBlank() },
                                    profile?.deviceName?.takeIf { it.isNotBlank() },
                                ).joinToString(" · ").ifBlank { "本机设备" },
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = profile?.statusText?.takeIf { it.isNotBlank() } ?: "点击编辑个人资料与个性签名",
                                style = MaterialTheme.typography.bodySmall,
                                color = if (profile?.statusText.isNullOrBlank()) {
                                    MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.72f)
                                } else {
                                    MaterialTheme.colorScheme.onSurface
                                },
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        Icon(
                            imageVector = Icons.Rounded.Edit,
                            contentDescription = "编辑资料",
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(20.dp),
                        )
                    }

                    HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        listOf(
                            FfiPresenceStatus.ONLINE,
                            FfiPresenceStatus.BUSY,
                            FfiPresenceStatus.AWAY,
                            FfiPresenceStatus.DO_NOT_DISTURB,
                        ).forEach { st ->
                            val selected = profile?.presence == st
                            FilterChip(
                                selected = selected,
                                onClick = {
                                    scope.launch {
                                        ReteEngineHolder.setPresence(st)
                                            .onFailure { err ->
                                                Toast.makeText(context, err.message ?: "切换失败", Toast.LENGTH_SHORT).show()
                                            }
                                    }
                                },
                                label = {
                                    Text(
                                        text = presenceLabel(true, st),
                                        style = MaterialTheme.typography.labelMedium,
                                        maxLines = 1,
                                    )
                                },
                                colors = FilterChipDefaults.filterChipColors(
                                    selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                                    selectedLabelColor = MaterialTheme.colorScheme.primary,
                                ),
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }
                }
            }
        }

        // Network status capsule
        item {
            SectionCard {
                Column(
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 14.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Lan,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.size(20.dp),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(
                            text = "局域网状态",
                            style = MaterialTheme.typography.titleSmall,
                            modifier = Modifier.weight(1f),
                        )
                        TextButton(onClick = {
                            ReteEngineHolder.triggerNetworkRefresh()
                            Toast.makeText(context, "正在刷新局域网发现…", Toast.LENGTH_SHORT).show()
                        }) {
                            Icon(Icons.Rounded.Refresh, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(modifier = Modifier.width(4.dp))
                            Text("刷新发现")
                        }
                    }
                    StatusKeyValueRow("本机 IP", activeIp, monospace = true)
                    StatusKeyValueRow("活跃网口", nicLabel, monospace = true)
                    StatusKeyValueRow("在线同事", "${net?.onlinePeerCount ?: 0u} 位（${net?.onlineDeviceCount ?: 0u} 台设备）")
                    StatusKeyValueRow("账号标识", shortHexId(profile?.userId), monospace = true)
                }
            }
        }

        // Cross-device & Session 8C entry group
        item {
            SectionCard {
                Column {
                    ProfileMenuRow(
                        icon = Icons.Rounded.QrCodeScanner,
                        title = "扫码绑定电脑",
                        subtitle = "相机扫码即将上线，可先粘贴配对码",
                        onClick = { showPairingSheet = true },
                    )
                    HorizontalDivider(
                        color = MaterialTheme.reteColors.subtleDivider,
                        thickness = 0.5.dp,
                        modifier = Modifier.padding(start = 56.dp),
                    )
                    ProfileMenuRow(
                        icon = Icons.Rounded.Devices,
                        title = "我的设备",
                        subtitle = "查看同账号已绑定设备并管理吊销",
                        onClick = {
                            showDevicesSheet = true
                            scope.launch {
                                ReteEngineHolder.listOwnDevices()
                                    .onSuccess { ownDevices = it }
                                    .onFailure { err ->
                                        Toast.makeText(context, err.message ?: "读取失败", Toast.LENGTH_SHORT).show()
                                    }
                            }
                        },
                    )
                    HorizontalDivider(
                        color = MaterialTheme.reteColors.subtleDivider,
                        thickness = 0.5.dp,
                        modifier = Modifier.padding(start = 56.dp),
                    )
                    ProfileMenuRow(
                        icon = Icons.Rounded.ContentPasteGo,
                        title = "剪贴板推给电脑",
                        subtitle = "将文字内容一键推送至同账号电脑",
                        onClick = { showClipboardSheet = true },
                    )
                }
            }
        }

        // Security & About group
        item {
            SectionCard {
                Column {
                    ProfileMenuRow(
                        icon = Icons.Rounded.Fingerprint,
                        title = "应用锁",
                        subtitle = "指纹/面容与 PIN 锁屏保护即将上线",
                        onClick = { showAppLockDialog = true },
                    )
                    HorizontalDivider(
                        color = MaterialTheme.reteColors.subtleDivider,
                        thickness = 0.5.dp,
                        modifier = Modifier.padding(start = 56.dp),
                    )
                    ProfileMenuRow(
                        icon = Icons.Rounded.Info,
                        title = "关于 Rete",
                        subtitle = "版本 ${BuildConfig.VERSION_NAME}",
                        onClick = { showAboutDialog = true },
                    )
                }
            }
        }
    }

    if (showEditProfile) {
        EditProfileDialog(
            initialName = profile?.displayName.orEmpty(),
            initialDepartment = profile?.department.orEmpty(),
            initialStatus = profile?.statusText.orEmpty(),
            initialOfflineNotice = profile?.offlineNotice.orEmpty(),
            onDismiss = { showEditProfile = false },
            onSave = { name, dept, status, offline ->
                scope.launch {
                    ReteEngineHolder.updateProfile(
                        displayName = name,
                        department = dept,
                        statusText = status,
                        offlineNotice = offline,
                    ).onSuccess {
                        showEditProfile = false
                        Toast.makeText(context, "资料已保存", Toast.LENGTH_SHORT).show()
                    }.onFailure { err ->
                        Toast.makeText(context, err.message ?: "保存失败", Toast.LENGTH_SHORT).show()
                    }
                }
            },
        )
    }

    if (showPairingSheet) {
        var rawPayload by remember { mutableStateOf("") }
        ModalBottomSheet(
            onDismissRequest = { showPairingSheet = false },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            containerColor = MaterialTheme.colorScheme.surface,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 28.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text("绑定我的电脑", style = MaterialTheme.typography.titleLarge)
                Text(
                    text = "相机扫码功能将在下个更新接入。当前你可以先复制电脑端生成的配对内容并粘贴到下方完成绑定。",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                OutlinedTextField(
                    value = rawPayload,
                    onValueChange = { rawPayload = it },
                    label = { Text("配对码内容") },
                    maxLines = 5,
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    TextButton(onClick = {
                        val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                        val clip = cm?.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString().orEmpty()
                        if (clip.isNotBlank()) rawPayload = clip
                    }) {
                        Text("从剪贴板粘贴")
                    }
                    Spacer(modifier = Modifier.weight(1f))
                    Button(
                        enabled = rawPayload.isNotBlank(),
                        onClick = {
                            scope.launch {
                                ReteEngineHolder.confirmPairingPayload(rawPayload.trim())
                                    .onSuccess { msg ->
                                        showPairingSheet = false
                                        Toast.makeText(context, msg, Toast.LENGTH_LONG).show()
                                    }
                                    .onFailure { err ->
                                        Toast.makeText(context, err.message ?: "绑定失败", Toast.LENGTH_LONG).show()
                                    }
                            }
                        },
                    ) { Text("确认绑定") }
                }
            }
        }
    }

    if (showDevicesSheet) {
        ModalBottomSheet(
            onDismissRequest = { showDevicesSheet = false },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            containerColor = MaterialTheme.colorScheme.surface,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 28.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text("我的设备", style = MaterialTheme.typography.titleLarge)
                if (ownDevices.isEmpty()) {
                    Text(
                        text = "暂无其他已绑定设备。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                } else {
                    ownDevices.forEach { dev ->
                        SectionCard {
                            Row(
                                modifier = Modifier.padding(12.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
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
                                        )
                                    }
                                    Text(
                                        text = when {
                                            dev.isRevoked -> "已吊销"
                                            else -> dev.routeLabel
                                        },
                                        style = MaterialTheme.typography.bodySmall,
                                        color = if (dev.isRevoked) StatusBusy else MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                                if (!dev.isCurrent && !dev.isRevoked) {
                                    IconButton(onClick = {
                                        scope.launch {
                                            ReteEngineHolder.revokeDevice(dev.deviceId)
                                                .onSuccess {
                                                    Toast.makeText(context, "已吊销该设备", Toast.LENGTH_SHORT).show()
                                                    ReteEngineHolder.listOwnDevices().onSuccess { ownDevices = it }
                                                }
                                                .onFailure { err ->
                                                    Toast.makeText(context, err.message ?: "吊销失败", Toast.LENGTH_SHORT).show()
                                                }
                                        }
                                    }) {
                                        Icon(Icons.Rounded.DeleteOutline, contentDescription = "吊销设备", tint = StatusBusy)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if (showClipboardSheet) {
        var clipText by remember {
            val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
            mutableStateOf(cm?.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString().orEmpty())
        }
        ModalBottomSheet(
            onDismissRequest = { showClipboardSheet = false },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            containerColor = MaterialTheme.colorScheme.surface,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 28.dp),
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
                    label = { Text("要推送的文字") },
                    maxLines = 5,
                    modifier = Modifier.fillMaxWidth(),
                )
                Button(
                    enabled = clipText.isNotBlank(),
                    onClick = {
                        scope.launch {
                            ReteEngineHolder.pushClipboardText(clipText)
                                .onSuccess { count ->
                                    showClipboardSheet = false
                                    val tip = if (count > 0u) "已推送至 $count 台自有设备" else "当前没有其他同账号在线设备"
                                    Toast.makeText(context, tip, Toast.LENGTH_SHORT).show()
                                }
                                .onFailure { err ->
                                    Toast.makeText(context, err.message ?: "推送失败", Toast.LENGTH_SHORT).show()
                                }
                        }
                    },
                    modifier = Modifier.align(Alignment.End),
                ) { Text("立即推送") }
            }
        }
    }

    if (showAppLockDialog) {
        AlertDialog(
            onDismissRequest = { showAppLockDialog = false },
            title = { Text("应用锁") },
            text = {
                Text(
                    text = "指纹/面容解锁与本地 PIN 锁屏界面将在下一版本开放。锁屏时仅隐藏聊天界面与通知预览，后台收发文件不受影响。",
                    style = MaterialTheme.typography.bodyMedium,
                )
            },
            confirmButton = {
                TextButton(onClick = { showAppLockDialog = false }) { Text("知道了") }
            },
        )
    }

    if (showAboutDialog) {
        AlertDialog(
            onDismissRequest = { showAboutDialog = false },
            title = { Text("关于 Rete") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        text = "Rete v${BuildConfig.VERSION_NAME}",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Text(
                        text = "致敬 1969 年 10 月 29 日 ARPANET 第一条跨机消息（LO）——在没有公网与云端的办公室里，依然可靠地直连彼此。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Text(
                        text = "纯离线局域网通信 · 端到端加密 · 零落盘中继",
                        style = MaterialTheme.typography.labelMedium,
                        color = MaterialTheme.colorScheme.primary,
                    )
                }
            },
            confirmButton = {
                TextButton(onClick = { showAboutDialog = false }) { Text("关闭") }
            },
        )
    }
}

@Composable
private fun StatusKeyValueRow(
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
        )
    }
}

@Composable
private fun ProfileMenuRow(
    icon: ImageVector,
    title: String,
    subtitle: String,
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
        Icon(
            imageVector = Icons.Rounded.ChevronRight,
            contentDescription = null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f),
            modifier = Modifier.size(20.dp),
        )
    }
}

@Composable
private fun EditProfileDialog(
    initialName: String,
    initialDepartment: String,
    initialStatus: String,
    initialOfflineNotice: String,
    onDismiss: () -> Unit,
    onSave: (name: String?, dept: String?, status: String?, offline: String?) -> Unit,
) {
    var name by remember { mutableStateOf(initialName) }
    var dept by remember { mutableStateOf(initialDepartment) }
    var status by remember { mutableStateOf(initialStatus) }
    var offline by remember { mutableStateOf(initialOfflineNotice) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("编辑个人资料") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it.take(32) },
                    label = { Text("昵称 / 姓名") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = dept,
                    onValueChange = { dept = it.take(32) },
                    label = { Text("部门") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = status,
                    onValueChange = { status = it.take(64) },
                    label = { Text("个性签名") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = offline,
                    onValueChange = { offline = it.take(120) },
                    label = { Text("离线留言（同事离线发消息时展示）") },
                    maxLines = 2,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            TextButton(onClick = {
                onSave(
                    name.trim().ifBlank { null },
                    dept.trim(),
                    status.trim(),
                    offline.trim(),
                )
            }) { Text("保存") }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("取消") }
        },
    )
}
