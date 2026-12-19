package com.limes.android.ui.screens

import android.Manifest
import android.content.ClipboardManager
import android.content.Context
import android.content.pm.PackageManager
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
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
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.ContentPasteGo
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Devices
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Fingerprint
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Lan
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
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
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import com.limes.android.BuildConfig
import com.limes.android.core.AppLockPrefs
import com.limes.android.core.BiometricAvailability
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.ffi.FfiOwnDevice
import com.limes.android.ffi.FfiPairingQrInfo
import com.limes.android.ffi.FfiPresenceStatus
import com.limes.android.ui.components.AvatarBadge
import com.limes.android.ui.components.DeviceTypeBadge
import com.limes.android.ui.components.RecoveryCodeSavedCard
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.presenceLabel
import com.limes.android.ui.components.shortHexId
import com.limes.android.ui.theme.StatusBusy
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.launch

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ProfileTabScreen(
    uiState: ReteUiState,
    onOpenQrScanner: () -> Unit,
    openPastePairingSignal: Int = 0,
    refreshDevicesSignal: Int = 0,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val profile = uiState.profile
    val net = uiState.networkStatus

    var showEditProfile by remember { mutableStateOf(false) }
    var showPairingSheet by remember { mutableStateOf(false) }
    var showDevicesSheet by remember { mutableStateOf(false) }
    var showClipboardSheet by remember { mutableStateOf(false) }
    var showAppLockSheet by remember { mutableStateOf(false) }
    var showAboutDialog by remember { mutableStateOf(false) }
    var ownDevices by remember { mutableStateOf<List<FfiOwnDevice>>(emptyList()) }

    val cameraPermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            onOpenQrScanner()
        } else {
            Toast.makeText(context, "未授予相机权限，可粘贴电脑端配对码完成绑定", Toast.LENGTH_LONG).show()
            showPairingSheet = true
        }
    }

    LaunchedEffect(openPastePairingSignal) {
        if (openPastePairingSignal > 0) {
            showPairingSheet = true
        }
    }

    LaunchedEffect(refreshDevicesSignal) {
        if (refreshDevicesSignal > 0) {
            ReteEngineHolder.listOwnDevices().onSuccess { ownDevices = it }
            showDevicesSheet = true
        }
    }

    val activeNic = net?.nics?.firstOrNull()
    val activeIp = activeNic?.ip ?: uiState.wifiHintIp ?: "等待连接局域网"
    val nicLabel = activeNic?.name ?: uiState.wifiHintInterface ?: "未检测到无线/有线网口"

    val appLockSubtitle = when {
        !uiState.appLockEnabled -> "设置本地 PIN 与生物识别，保护聊天隐私"
        uiState.appLockBiometricEnabled -> "已开启 · 指纹/人脸与 PIN（${AppLockPrefs.timeoutLabel(uiState.appLockTimeoutSeconds)}后锁定）"
        else -> "已开启 · ${AppLockPrefs.timeoutLabel(uiState.appLockTimeoutSeconds)}后自动锁定"
    }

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

        // Cross-device entry group
        item {
            SectionCard {
                Column {
                    ProfileMenuRow(
                        icon = Icons.Rounded.QrCodeScanner,
                        title = "扫码绑定电脑",
                        subtitle = "纯离线扫描桌面端二维码，绑定同账号设备",
                        onClick = {
                            val granted = ContextCompat.checkSelfPermission(
                                context,
                                Manifest.permission.CAMERA,
                            ) == PackageManager.PERMISSION_GRANTED
                            if (granted) {
                                onOpenQrScanner()
                            } else {
                                cameraPermissionLauncher.launch(Manifest.permission.CAMERA)
                            }
                        },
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
                        subtitle = appLockSubtitle,
                        onClick = { showAppLockSheet = true },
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
        var previewInfo by remember { mutableStateOf<FfiPairingQrInfo?>(null) }
        var isConfirming by remember { mutableStateOf(false) }

        ModalBottomSheet(
            onDismissRequest = { if (!isConfirming) showPairingSheet = false },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            containerColor = MaterialTheme.colorScheme.surface,
        ) {
            val info = previewInfo
            if (info != null) {
                PairingConfirmSheetContent(
                    info = info,
                    isConfirming = isConfirming,
                    rescanLabel = "返回修改",
                    onRescan = { if (!isConfirming) previewInfo = null },
                    onConfirm = {
                        if (isConfirming) return@PairingConfirmSheetContent
                        isConfirming = true
                        scope.launch {
                            ReteEngineHolder.confirmPairingPayload(rawPayload.trim())
                                .onSuccess { msg ->
                                    isConfirming = false
                                    showPairingSheet = false
                                    Toast.makeText(context, msg, Toast.LENGTH_LONG).show()
                                    ReteEngineHolder.listOwnDevices().onSuccess { ownDevices = it }
                                    showDevicesSheet = true
                                }
                                .onFailure { err ->
                                    isConfirming = false
                                    Toast.makeText(context, err.message ?: "绑定失败", Toast.LENGTH_LONG).show()
                                }
                        }
                    },
                )
            } else {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 20.dp)
                        .padding(bottom = 28.dp),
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
                                    ReteEngineHolder.parsePairingQr(rawPayload.trim())
                                        .onSuccess { parsed -> previewInfo = parsed }
                                        .onFailure { err ->
                                            Toast.makeText(context, err.message ?: "配对码格式无效", Toast.LENGTH_LONG).show()
                                        }
                                }
                            },
                        ) { Text("解析并核对") }
                    }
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

    if (showAppLockSheet) {
        AppLockSettingsSheet(
            uiState = uiState,
            onDismiss = { showAppLockSheet = false },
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

private enum class AppLockSheetMode {
    SetupNew,
    Manage,
    ChangePin,
    DisablePin,
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
private fun AppLockSettingsSheet(
    uiState: ReteUiState,
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val biometricAvailability = remember(context) {
        AppLockPrefs.checkBiometricAvailability(context)
    }

    var mode by remember {
        mutableStateOf(if (uiState.appLockEnabled) AppLockSheetMode.Manage else AppLockSheetMode.SetupNew)
    }
    var currentPin by remember { mutableStateOf("") }
    var newPin by remember { mutableStateOf("") }
    var confirmPin by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var errorMsg by remember { mutableStateOf<String?>(null) }

    var generatedRecoveryCode by remember { mutableStateOf<String?>(null) }
    var recoveryAck by remember { mutableStateOf(false) }

    fun resetFields() {
        currentPin = ""
        newPin = ""
        confirmPin = ""
        errorMsg = null
    }

    ModalBottomSheet(
        onDismissRequest = {
            if (generatedRecoveryCode == null && !busy) {
                onDismiss()
            }
        },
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
            val recovery = generatedRecoveryCode
            if (recovery != null) {
                RecoveryCodeSavedCard(
                    code = recovery,
                    acknowledged = recoveryAck,
                    onAckChange = { recoveryAck = it },
                    onDone = {
                        generatedRecoveryCode = null
                        recoveryAck = false
                        mode = AppLockSheetMode.Manage
                        resetFields()
                    },
                )
            } else when (mode) {
                AppLockSheetMode.SetupNew -> {
                    Text("启用应用锁", style = MaterialTheme.typography.titleLarge)
                    Text(
                        text = "锁定后仅遮蔽界面并隐藏通知预览，后台消息接收与文件传输不受影响。启用时将生成一次性 24 位恢复码。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    OutlinedTextField(
                        value = newPin,
                        onValueChange = { newPin = it; errorMsg = null },
                        label = { Text("设置 PIN 或密码（至少 4 位）") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = confirmPin,
                        onValueChange = { confirmPin = it; errorMsg = null },
                        label = { Text("再次确认 PIN 或密码") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (errorMsg != null) {
                        Text(errorMsg.orEmpty(), style = MaterialTheme.typography.bodySmall, color = StatusBusy)
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        OutlinedButton(
                            onClick = onDismiss,
                            enabled = !busy,
                            modifier = Modifier.weight(1f),
                        ) { Text("取消") }
                        Button(
                            enabled = !busy,
                            onClick = {
                                if (newPin.length < 4) {
                                    errorMsg = "PIN 或密码至少需要 4 位"
                                    return@Button
                                }
                                if (newPin != confirmPin) {
                                    errorMsg = "两次输入的密码不一致"
                                    return@Button
                                }
                                busy = true
                                scope.launch {
                                    ReteEngineHolder.setAppLockPin(newPin)
                                        .onSuccess { code ->
                                            busy = false
                                            recoveryAck = false
                                            generatedRecoveryCode = code
                                        }
                                        .onFailure { err ->
                                            busy = false
                                            errorMsg = err.message ?: "启用失败"
                                        }
                                }
                            },
                            modifier = Modifier.weight(1f),
                        ) {
                            if (busy) {
                                CircularProgressIndicator(
                                    modifier = Modifier.size(16.dp),
                                    strokeWidth = 2.dp,
                                    color = MaterialTheme.colorScheme.onPrimary,
                                )
                            } else {
                                Text("启用应用锁")
                            }
                        }
                    }
                }

                AppLockSheetMode.Manage -> {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = "应用锁设置",
                            style = MaterialTheme.typography.titleLarge,
                            modifier = Modifier.weight(1f),
                        )
                        OutlinedButton(
                            onClick = {
                                scope.launch {
                                    ReteEngineHolder.lockApp()
                                        .onSuccess { onDismiss() }
                                        .onFailure { err ->
                                            Toast.makeText(context, err.message ?: "锁屏失败", Toast.LENGTH_SHORT).show()
                                        }
                                }
                            },
                        ) {
                            Icon(Icons.Rounded.Lock, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(modifier = Modifier.width(4.dp))
                            Text("立即锁屏")
                        }
                    }

                    // Biometric quick unlock switch (local preference, backed by lm-core PIN lock)
                    SectionCard {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 14.dp, vertical = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(
                                modifier = Modifier.weight(1f),
                                verticalArrangement = Arrangement.spacedBy(2.dp),
                            ) {
                                Text("指纹 / 人脸快捷解锁", style = MaterialTheme.typography.titleSmall)
                                Text(
                                    text = when (biometricAvailability) {
                                        BiometricAvailability.Available -> "仅本机偏好，底层仍由 PIN 锁保护"
                                        BiometricAvailability.NoneEnrolled -> "设备未录入指纹或人脸，当前仅支持 PIN"
                                        BiometricAvailability.Unavailable -> "此设备暂不支持生物识别，自动使用 PIN"
                                    },
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                            Spacer(modifier = Modifier.width(12.dp))
                            Switch(
                                checked = uiState.appLockBiometricEnabled && biometricAvailability == BiometricAvailability.Available,
                                enabled = biometricAvailability == BiometricAvailability.Available,
                                onCheckedChange = { enabled ->
                                    ReteEngineHolder.setBiometricEnabled(context, enabled)
                                    Toast.makeText(
                                        context,
                                        if (enabled) "已开启生物识别快捷解锁" else "已关闭生物识别快捷解锁",
                                        Toast.LENGTH_SHORT,
                                    ).show()
                                },
                            )
                        }
                    }

                    // Auto-lock background timeout chips
                    Text(
                        text = "退到后台自动锁定时间",
                        style = MaterialTheme.typography.titleSmall,
                    )
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        AppLockPrefs.TIMEOUT_OPTIONS.forEach { (secs, label) ->
                            FilterChip(
                                selected = uiState.appLockTimeoutSeconds == secs,
                                onClick = { ReteEngineHolder.setLockTimeoutSeconds(context, secs) },
                                label = { Text(label) },
                                colors = FilterChipDefaults.filterChipColors(
                                    selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                                    selectedLabelColor = MaterialTheme.colorScheme.primary,
                                ),
                            )
                        }
                    }

                    HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        OutlinedButton(
                            onClick = { resetFields(); mode = AppLockSheetMode.ChangePin },
                            modifier = Modifier.weight(1f),
                        ) { Text("修改 PIN 密码") }
                        TextButton(
                            onClick = { resetFields(); mode = AppLockSheetMode.DisablePin },
                            modifier = Modifier.weight(1f),
                        ) { Text("关闭应用锁", color = StatusBusy) }
                    }
                }

                AppLockSheetMode.ChangePin -> {
                    Text("修改 PIN 密码", style = MaterialTheme.typography.titleLarge)
                    Text(
                        text = "验证当前密码后可设置新密码，并自动轮换生成新的 24 位一次性恢复码。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    OutlinedTextField(
                        value = currentPin,
                        onValueChange = { currentPin = it; errorMsg = null },
                        label = { Text("当前 PIN 或密码") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = newPin,
                        onValueChange = { newPin = it; errorMsg = null },
                        label = { Text("新 PIN 或密码（至少 4 位）") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = confirmPin,
                        onValueChange = { confirmPin = it; errorMsg = null },
                        label = { Text("确认新 PIN 或密码") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (errorMsg != null) {
                        Text(errorMsg.orEmpty(), style = MaterialTheme.typography.bodySmall, color = StatusBusy)
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        OutlinedButton(
                            onClick = { resetFields(); mode = AppLockSheetMode.Manage },
                            enabled = !busy,
                            modifier = Modifier.weight(1f),
                        ) { Text("返回") }
                        Button(
                            enabled = !busy,
                            onClick = {
                                if (currentPin.isEmpty()) {
                                    errorMsg = "请输入当前密码"
                                    return@Button
                                }
                                if (newPin.length < 4) {
                                    errorMsg = "新 PIN 或密码至少需要 4 位"
                                    return@Button
                                }
                                if (newPin != confirmPin) {
                                    errorMsg = "两次输入的新密码不一致"
                                    return@Button
                                }
                                busy = true
                                scope.launch {
                                    val verify = ReteEngineHolder.verifyAppLockPin(currentPin)
                                    val validOld = verify.getOrNull()
                                    if (validOld != true) {
                                        busy = false
                                        errorMsg = verify.exceptionOrNull()?.message ?: "当前密码不正确"
                                        return@launch
                                    }
                                    ReteEngineHolder.setAppLockPin(newPin)
                                        .onSuccess { code ->
                                            busy = false
                                            recoveryAck = false
                                            generatedRecoveryCode = code
                                        }
                                        .onFailure { err ->
                                            busy = false
                                            errorMsg = err.message ?: "修改失败"
                                        }
                                }
                            },
                            modifier = Modifier.weight(1f),
                        ) { Text(if (busy) "保存中…" else "确认修改") }
                    }
                }

                AppLockSheetMode.DisablePin -> {
                    Text("关闭应用锁", style = MaterialTheme.typography.titleLarge)
                    Text(
                        text = "请输入当前 PIN 或密码以关闭应用锁保护。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    OutlinedTextField(
                        value = currentPin,
                        onValueChange = { currentPin = it; errorMsg = null },
                        label = { Text("当前 PIN 或密码") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (errorMsg != null) {
                        Text(errorMsg.orEmpty(), style = MaterialTheme.typography.bodySmall, color = StatusBusy)
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        OutlinedButton(
                            onClick = { resetFields(); mode = AppLockSheetMode.Manage },
                            enabled = !busy,
                            modifier = Modifier.weight(1f),
                        ) { Text("返回") }
                        Button(
                            enabled = !busy && currentPin.isNotEmpty(),
                            onClick = {
                                busy = true
                                scope.launch {
                                    ReteEngineHolder.disableAppLockPin(currentPin)
                                        .onSuccess { ok ->
                                            busy = false
                                            if (ok) {
                                                Toast.makeText(context, "应用锁已关闭", Toast.LENGTH_SHORT).show()
                                                onDismiss()
                                            } else {
                                                errorMsg = "当前密码不正确"
                                            }
                                        }
                                        .onFailure { err ->
                                            busy = false
                                            errorMsg = err.message ?: "关闭失败"
                                        }
                                }
                            },
                            modifier = Modifier.weight(1f),
                        ) { Text(if (busy) "验证中…" else "确认关闭") }
                    }
                }
            }
        }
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
