package com.limes.android.ui.screens

import android.Manifest
import android.content.ClipboardManager
import android.content.Context
import android.content.pm.PackageManager
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.BrightnessAuto
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Computer
import androidx.compose.material.icons.rounded.ContentPasteGo
import androidx.compose.material.icons.rounded.DarkMode
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Devices
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Fingerprint
import androidx.compose.material.icons.rounded.FolderCopy
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Lan
import androidx.compose.material.icons.rounded.LightMode
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.Palette
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Restore
import androidx.compose.material.icons.rounded.Smartphone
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
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import com.limes.android.BuildConfig
import com.limes.android.core.AppLockPrefs
import com.limes.android.core.AppearancePrefs
import com.limes.android.core.BiometricAvailability
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.core.ThemeMode
import com.limes.android.ffi.FfiDeviceAutoReceiveRule
import com.limes.android.ffi.FfiDeviceType
import com.limes.android.ffi.FfiMultiDeviceFileMode
import com.limes.android.ffi.FfiMultiDeviceFilePolicy
import com.limes.android.ffi.FfiOwnDevice
import com.limes.android.ffi.FfiPairingQrInfo
import com.limes.android.ffi.FfiPresenceStatus
import com.limes.android.ui.components.AvatarBadge
import com.limes.android.ui.components.DeviceTypeBadge
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.PresenceBadge
import com.limes.android.ui.components.RecoveryCodeSavedCard
import com.limes.android.ui.components.SafeBitmapLoader
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.presenceLabel
import com.limes.android.ui.components.reteSwitchColors
import com.limes.android.ui.components.shortHexId
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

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
    var showAvatarSheet by remember { mutableStateOf(false) }
    var showThemeSheet by remember { mutableStateOf(false) }
    var showAccentSheet by remember { mutableStateOf(false) }
    var showPairingSheet by remember { mutableStateOf(false) }
    var showDevicesSheet by remember { mutableStateOf(false) }
    var showMultiDevicePolicySheet by remember { mutableStateOf(false) }
    var showClipboardSheet by remember { mutableStateOf(false) }
    var showAppLockSheet by remember { mutableStateOf(false) }
    var showAboutDialog by remember { mutableStateOf(false) }

    var updatingPresence by remember { mutableStateOf(false) }
    var updatingAvatar by remember { mutableStateOf(false) }
    var ownDevices by remember { mutableStateOf<List<FfiOwnDevice>>(emptyList()) }
    var loadingDevices by remember { mutableStateOf(false) }
    var multiDevicePolicy by remember { mutableStateOf<FfiMultiDeviceFilePolicy?>(null) }
    var loadingPolicy by remember { mutableStateOf(false) }
    var savingPolicy by remember { mutableStateOf(false) }
    var revokeConfirmDevice by remember { mutableStateOf<FfiOwnDevice?>(null) }
    var revokingIds by remember { mutableStateOf<Set<String>>(emptySet()) }

    LaunchedEffect(uiState.ownDevices) {
        if (uiState.ownDevices.isNotEmpty()) {
            ownDevices = uiState.ownDevices
        }
    }

    LaunchedEffect(uiState.multiDevicePolicy) {
        if (uiState.multiDevicePolicy != null) {
            multiDevicePolicy = uiState.multiDevicePolicy
        }
    }

    val avatarPicker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.PickVisualMedia(),
    ) { uri ->
        if (uri == null || updatingAvatar) return@rememberLauncherForActivityResult
        updatingAvatar = true
        scope.launch {
            val encoded = withContext(Dispatchers.IO) {
                SafeBitmapLoader.encodeAvatarBytes(context, uri)
            }
            encoded.onSuccess { bytes ->
                ReteEngineHolder.updateAvatar(bytes)
                    .onSuccess {
                        Toast.makeText(context, "头像已更新并同步至电脑", Toast.LENGTH_SHORT).show()
                    }
                    .onFailure { err ->
                        Toast.makeText(
                            context,
                            ErrorHumanizer.humanize(err, "头像更新失败，请重试"),
                            Toast.LENGTH_SHORT,
                        ).show()
                    }
            }.onFailure { err ->
                Toast.makeText(
                    context,
                    ErrorHumanizer.humanize(err, "读取头像图片失败"),
                    Toast.LENGTH_SHORT,
                ).show()
            }
            updatingAvatar = false
        }
    }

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

    fun reloadOwnDevices() {
        loadingDevices = true
        scope.launch {
            ReteEngineHolder.listOwnDevices()
                .onSuccess { ownDevices = it }
                .onFailure { err ->
                    Toast.makeText(
                        context,
                        ErrorHumanizer.humanize(err, "读取设备列表失败"),
                        Toast.LENGTH_SHORT,
                    ).show()
                }
            loadingDevices = false
        }
    }

    fun reloadMultiDevicePolicy() {
        loadingPolicy = true
        scope.launch {
            ReteEngineHolder.listOwnDevices()
                .onSuccess { ownDevices = it }
            ReteEngineHolder.getMultiDeviceFilePolicy()
                .onSuccess { multiDevicePolicy = it }
                .onFailure { err ->
                    Toast.makeText(
                        context,
                        ErrorHumanizer.humanize(err, "读取多设备文件策略失败"),
                        Toast.LENGTH_SHORT,
                    ).show()
                }
            loadingPolicy = false
        }
    }

    LaunchedEffect(openPastePairingSignal) {
        if (openPastePairingSignal > 0) {
            showPairingSheet = true
        }
    }

    LaunchedEffect(refreshDevicesSignal) {
        if (refreshDevicesSignal > 0) {
            showDevicesSheet = true
            reloadOwnDevices()
        }
    }

    val activeNic = net?.nics?.firstOrNull()
    val activeIp = activeNic?.ip ?: uiState.wifiHintIp ?: "等待连接局域网"
    val nicLabel = activeNic?.name ?: uiState.wifiHintInterface ?: "未检测到无线/有线网口"

    val activeDeviceCount = remember(ownDevices, uiState.ownDevices) {
        val list = if (ownDevices.isNotEmpty()) ownDevices else uiState.ownDevices
        list.count { !it.isRevoked }
    }
    val policySummarySubtitle = remember(activeDeviceCount, multiDevicePolicy, uiState.multiDevicePolicy) {
        val policy = multiDevicePolicy ?: uiState.multiDevicePolicy
        when {
            activeDeviceCount in 1..2 -> "已绑定 $activeDeviceCount 台设备 · 默认点对点直发"
            activeDeviceCount >= 3 && policy?.mode == FfiMultiDeviceFileMode.ASK_ALL -> "所有设备均询问接收"
            activeDeviceCount >= 3 -> "默认主设备接收"
            else -> "配置 3 台及以上设备的文件接收方式"
        }
    }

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
        // Profile Card + crisp 5-state presence segmented selector (aligned with Desktop)
        item {
            SectionCard {
                Column(
                    modifier = Modifier.padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Box(
                            modifier = Modifier.clickable(
                                enabled = !updatingAvatar,
                                interactionSource = remember { MutableInteractionSource() },
                                indication = ripple(bounded = false, radius = 30.dp),
                            ) { showAvatarSheet = true },
                            contentAlignment = Alignment.Center,
                        ) {
                            AvatarBadge(
                                name = profile?.displayName ?: "我",
                                seed = profile?.userId ?: "self",
                                size = 56.dp,
                                avatarHash = profile?.avatarHash,
                                showPresenceDot = true,
                                isOnline = true,
                                presence = profile?.presence ?: FfiPresenceStatus.ONLINE,
                                badgeBorderColor = MaterialTheme.colorScheme.surface,
                            )
                            if (updatingAvatar) {
                                Box(
                                    modifier = Modifier
                                        .size(56.dp)
                                        .clip(CircleShape)
                                        .background(Color.Black.copy(alpha = 0.35f)),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    CircularProgressIndicator(
                                        modifier = Modifier.size(20.dp),
                                        strokeWidth = 2.dp,
                                        color = Color.White,
                                    )
                                }
                            }
                        }
                        Spacer(modifier = Modifier.width(14.dp))
                        Row(
                            modifier = Modifier
                                .weight(1f)
                                .clickable { showEditProfile = true },
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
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
                                    text = profile?.statusText?.takeIf { it.isNotBlank() } ?: "点击编辑个人资料，轻触头像更换",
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
                            Spacer(modifier = Modifier.width(8.dp))
                            Icon(
                                imageVector = Icons.Rounded.Edit,
                                contentDescription = "编辑资料",
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.size(20.dp),
                            )
                        }
                    }

                    HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        listOf(
                            FfiPresenceStatus.ONLINE,
                            FfiPresenceStatus.BUSY,
                            FfiPresenceStatus.AWAY,
                            FfiPresenceStatus.DO_NOT_DISTURB,
                            FfiPresenceStatus.INVISIBLE,
                        ).forEach { st ->
                            val selected = profile?.presence == st
                            Surface(
                                shape = RoundedCornerShape(8.dp),
                                color = if (selected) {
                                    MaterialTheme.colorScheme.primaryContainer
                                } else {
                                    MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.55f)
                                },
                                border = if (selected) {
                                    BorderStroke(1.dp, MaterialTheme.colorScheme.primary.copy(alpha = 0.55f))
                                } else {
                                    null
                                },
                                modifier = Modifier
                                    .weight(1f)
                                    .height(36.dp)
                                    .clickable(enabled = !updatingPresence && !selected) {
                                        updatingPresence = true
                                        scope.launch {
                                            ReteEngineHolder.setPresence(st)
                                                .onFailure { err ->
                                                    Toast.makeText(
                                                        context,
                                                        ErrorHumanizer.humanize(err, "状态切换失败，请重试"),
                                                        Toast.LENGTH_SHORT,
                                                    ).show()
                                                }
                                            updatingPresence = false
                                        }
                                    },
                            ) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxSize()
                                        .padding(horizontal = 2.dp),
                                    horizontalArrangement = Arrangement.Center,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    PresenceBadge(presence = st, size = 10.dp)
                                    Spacer(modifier = Modifier.width(3.dp))
                                    Text(
                                        text = presenceLabel(true, st),
                                        style = MaterialTheme.typography.labelSmall,
                                        color = if (selected) {
                                            MaterialTheme.reteColors.brandText
                                        } else {
                                            MaterialTheme.colorScheme.onSurface
                                        },
                                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                                        maxLines = 1,
                                        softWrap = false,
                                        overflow = TextOverflow.Clip,
                                    )
                                }
                            }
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
                            reloadOwnDevices()
                        },
                    )
                    HorizontalDivider(
                        color = MaterialTheme.reteColors.subtleDivider,
                        thickness = 0.5.dp,
                        modifier = Modifier.padding(start = 56.dp),
                    )
                    ProfileMenuRow(
                        icon = Icons.Rounded.FolderCopy,
                        title = "多设备文件接收",
                        subtitle = policySummarySubtitle,
                        onClick = {
                            showMultiDevicePolicySheet = true
                            reloadMultiDevicePolicy()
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

        // Appearance, Security & About group
        item {
            val accentLabel = AppearancePrefs.presetLabelFor(uiState.accentHex) ?: "自定义 ${uiState.accentHex}"
            val accentColor = remember(uiState.accentHex) {
                val rgb = AppearancePrefs.parseHexRgb(uiState.accentHex)
                Color(rgb.r, rgb.g, rgb.b)
            }
            SectionCard {
                Column {
                    ProfileMenuRow(
                        icon = themeModeIcon(uiState.themeMode),
                        title = "外观主题",
                        subtitle = uiState.themeMode.label,
                        onClick = { showThemeSheet = true },
                    )
                    HorizontalDivider(
                        color = MaterialTheme.reteColors.subtleDivider,
                        thickness = 0.5.dp,
                        modifier = Modifier.padding(start = 56.dp),
                    )
                    ProfileMenuRow(
                        icon = Icons.Rounded.Palette,
                        title = "主题强调色",
                        subtitle = accentLabel,
                        trailing = {
                            Box(
                                modifier = Modifier
                                    .size(18.dp)
                                    .clip(CircleShape)
                                    .background(accentColor)
                                    .border(1.dp, MaterialTheme.colorScheme.outlineVariant, CircleShape),
                            )
                        },
                        onClick = { showAccentSheet = true },
                    )
                    HorizontalDivider(
                        color = MaterialTheme.reteColors.subtleDivider,
                        thickness = 0.5.dp,
                        modifier = Modifier.padding(start = 56.dp),
                    )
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

    if (showAvatarSheet) {
        ModalBottomSheet(
            onDismissRequest = { if (!updatingAvatar) showAvatarSheet = false },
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
                    onClick = {
                        showAvatarSheet = false
                        avatarPicker.launch(
                            PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                        )
                    },
                )
                if (!profile?.avatarHash.isNullOrBlank()) {
                    HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
                    ProfileMenuRow(
                        icon = Icons.Rounded.Restore,
                        title = "恢复默认头像",
                        subtitle = "清除自定义头像并同步至其他设备",
                        onClick = {
                            showAvatarSheet = false
                            updatingAvatar = true
                            scope.launch {
                                ReteEngineHolder.clearAvatar()
                                    .onSuccess {
                                        Toast.makeText(context, "已恢复默认头像", Toast.LENGTH_SHORT).show()
                                    }
                                    .onFailure { err ->
                                        Toast.makeText(
                                            context,
                                            ErrorHumanizer.humanize(err, "清除头像失败，请重试"),
                                            Toast.LENGTH_SHORT,
                                        ).show()
                                    }
                                updatingAvatar = false
                            }
                        },
                    )
                }
            }
        }
    }

    if (showThemeSheet) {
        ThemeModeBottomSheet(
            currentMode = uiState.themeMode,
            onDismiss = { showThemeSheet = false },
            onSelectMode = { mode ->
                ReteEngineHolder.setThemeMode(context, mode)
            },
        )
    }

    if (showAccentSheet) {
        AccentColorBottomSheet(
            currentHex = uiState.accentHex,
            onDismiss = { showAccentSheet = false },
            onSelectHex = { hex ->
                ReteEngineHolder.setAccentHex(context, hex)
            },
            onResetDefault = {
                ReteEngineHolder.resetAccentHex(context)
                Toast.makeText(context, "已恢复默认主题色（瑞特朱红）", Toast.LENGTH_SHORT).show()
            },
        )
    }

    if (showEditProfile) {
        EditProfileDialog(
            initialName = profile?.displayName.orEmpty(),
            initialDepartment = profile?.department.orEmpty(),
            initialStatus = profile?.statusText.orEmpty(),
            initialOfflineNotice = profile?.offlineNotice.orEmpty(),
            onDismiss = { showEditProfile = false },
            onSaved = {
                showEditProfile = false
                Toast.makeText(context, "资料已保存", Toast.LENGTH_SHORT).show()
            },
        )
    }

    if (showPairingSheet) {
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
                showPairingSheet = false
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
                                        showPairingSheet = false
                                        Toast.makeText(context, msg, Toast.LENGTH_LONG).show()
                                        showDevicesSheet = true
                                        reloadOwnDevices()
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

    if (showMultiDevicePolicySheet) {
        val activeDevices = remember(ownDevices) {
            ownDevices
                .filter { !it.isRevoked }
                .sortedWith(
                    compareBy<FfiOwnDevice> { if (it.deviceType == FfiDeviceType.DESKTOP) 0 else 1 }
                        .thenBy { it.deviceId.lowercase() },
                )
        }
        val currentPolicy = multiDevicePolicy ?: uiState.multiDevicePolicy
        val effectivePrimaryId = remember(activeDevices, currentPolicy) {
            val fromCore = currentPolicy?.effectivePrimaryDeviceId
            if (!fromCore.isNullOrBlank() && activeDevices.any { it.deviceId.equals(fromCore, ignoreCase = true) }) {
                fromCore
            } else {
                activeDevices.firstOrNull()?.deviceId
            }
        }

        fun persistPolicy(
            mode: FfiMultiDeviceFileMode,
            primaryDeviceId: String?,
            overrides: List<FfiDeviceAutoReceiveRule>,
        ) {
            if (savingPolicy) return
            savingPolicy = true
            scope.launch {
                ReteEngineHolder.updateMultiDeviceFilePolicy(
                    mode = mode,
                    primaryDeviceId = primaryDeviceId,
                    perDeviceAutoReceive = overrides,
                ).onSuccess { updated ->
                    multiDevicePolicy = updated
                    Toast.makeText(context, "已更新多设备文件接收策略", Toast.LENGTH_SHORT).show()
                }.onFailure { err ->
                    Toast.makeText(
                        context,
                        ErrorHumanizer.humanize(err, "保存多设备文件接收策略失败"),
                        Toast.LENGTH_SHORT,
                    ).show()
                }
                savingPolicy = false
            }
        }

        ModalBottomSheet(
            onDismissRequest = { if (!savingPolicy) showMultiDevicePolicySheet = false },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            containerColor = MaterialTheme.colorScheme.surface,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = 560.dp)
                    .navigationBarsPadding()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "多设备文件接收",
                        style = MaterialTheme.typography.titleLarge,
                        modifier = Modifier.weight(1f),
                    )
                    if (activeDevices.size >= 3) {
                        IconButton(
                            enabled = !loadingPolicy && !savingPolicy,
                            onClick = { reloadMultiDevicePolicy() },
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Refresh,
                                contentDescription = "刷新设备列表",
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }

                when {
                    loadingPolicy && activeDevices.isEmpty() -> {
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 28.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            CircularProgressIndicator(modifier = Modifier.size(24.dp), strokeWidth = 2.dp)
                        }
                    }

                    activeDevices.size <= 2 -> {
                        SectionCard {
                            Column(
                                modifier = Modifier.padding(14.dp),
                                verticalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                Row(
                                    verticalAlignment = Alignment.Top,
                                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.Info,
                                        contentDescription = null,
                                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier
                                            .padding(top = 2.dp)
                                            .size(18.dp),
                                    )
                                    Text(
                                        text = "当前仅绑定 ${activeDevices.size} 台设备，文件默认点对点直发；绑定 3 台及以上设备后可配置主设备与接收方式",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                                OutlinedButton(
                                    onClick = {
                                        showMultiDevicePolicySheet = false
                                        showDevicesSheet = true
                                        reloadOwnDevices()
                                    },
                                    modifier = Modifier.align(Alignment.End),
                                ) {
                                    Text("管理设备")
                                }
                            }
                        }
                    }

                    else -> {
                        val currentMode = currentPolicy?.mode ?: FfiMultiDeviceFileMode.PRIMARY_DEVICE
                        val currentOverrides = currentPolicy?.perDeviceAutoReceive.orEmpty()

                        Surface(
                            shape = RoundedCornerShape(10.dp),
                            color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.65f),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(4.dp),
                                horizontalArrangement = Arrangement.spacedBy(4.dp),
                            ) {
                                listOf(
                                    FfiMultiDeviceFileMode.PRIMARY_DEVICE to "默认主设备接收",
                                    FfiMultiDeviceFileMode.ASK_ALL to "所有设备均询问接收",
                                ).forEach { (mode, label) ->
                                    val selected = currentMode == mode
                                    Surface(
                                        shape = RoundedCornerShape(8.dp),
                                        color = if (selected) MaterialTheme.colorScheme.surface else Color.Transparent,
                                        shadowElevation = if (selected) 1.dp else 0.dp,
                                        modifier = Modifier
                                            .weight(1f)
                                            .height(36.dp)
                                            .clickable(enabled = !savingPolicy && !selected) {
                                                persistPolicy(
                                                    mode = mode,
                                                    primaryDeviceId = currentPolicy?.primaryDeviceId,
                                                    overrides = currentOverrides,
                                                )
                                            },
                                    ) {
                                        Box(contentAlignment = Alignment.Center) {
                                            Text(
                                                text = label,
                                                style = MaterialTheme.typography.labelMedium,
                                                color = if (selected) {
                                                    MaterialTheme.colorScheme.onSurface
                                                } else {
                                                    MaterialTheme.colorScheme.onSurfaceVariant
                                                },
                                                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                    }
                                }
                            }
                        }

                        if (currentMode == FfiMultiDeviceFileMode.ASK_ALL) {
                            SectionCard {
                                Row(
                                    modifier = Modifier.padding(14.dp),
                                    verticalAlignment = Alignment.Top,
                                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.Info,
                                        contentDescription = null,
                                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier
                                            .padding(top = 2.dp)
                                            .size(18.dp),
                                    )
                                    Text(
                                        text = "新文件到达时，所有在线设备都会收到确认提醒；任意一台设备点击接收或下载后，其余设备将自动关闭提醒。",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                            }
                        } else {
                            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(
                                        text = "主设备",
                                        style = MaterialTheme.typography.titleSmall,
                                    )
                                    Text(
                                        text = "默认首个加入的桌面端",
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }

                                activeDevices.forEach { dev ->
                                    val isPrimary = effectivePrimaryId != null &&
                                        dev.deviceId.equals(effectivePrimaryId, ignoreCase = true)
                                    Surface(
                                        shape = RoundedCornerShape(10.dp),
                                        color = if (isPrimary) {
                                            MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.45f)
                                        } else {
                                            MaterialTheme.colorScheme.surface
                                        },
                                        border = BorderStroke(
                                            width = 1.dp,
                                            color = if (isPrimary) {
                                                MaterialTheme.colorScheme.primary.copy(alpha = 0.5f)
                                            } else {
                                                MaterialTheme.reteColors.subtleDivider
                                            },
                                        ),
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .clickable(enabled = !savingPolicy && !isPrimary) {
                                                val nextOverrides = currentOverrides.filterNot { rule ->
                                                    rule.deviceId.equals(dev.deviceId, ignoreCase = true) ||
                                                        (effectivePrimaryId != null &&
                                                            rule.deviceId.equals(effectivePrimaryId, ignoreCase = true))
                                                }
                                                persistPolicy(
                                                    mode = FfiMultiDeviceFileMode.PRIMARY_DEVICE,
                                                    primaryDeviceId = dev.deviceId,
                                                    overrides = nextOverrides,
                                                )
                                            },
                                    ) {
                                        Row(
                                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        ) {
                                            RadioButton(
                                                selected = isPrimary,
                                                enabled = !savingPolicy,
                                                onClick = {
                                                    if (!isPrimary) {
                                                        val nextOverrides = currentOverrides.filterNot { rule ->
                                                            rule.deviceId.equals(dev.deviceId, ignoreCase = true) ||
                                                                (effectivePrimaryId != null &&
                                                                    rule.deviceId.equals(effectivePrimaryId, ignoreCase = true))
                                                        }
                                                        persistPolicy(
                                                            mode = FfiMultiDeviceFileMode.PRIMARY_DEVICE,
                                                            primaryDeviceId = dev.deviceId,
                                                            overrides = nextOverrides,
                                                        )
                                                    }
                                                },
                                                modifier = Modifier.size(20.dp),
                                            )
                                            Icon(
                                                imageVector = if (dev.deviceType == FfiDeviceType.ANDROID) {
                                                    Icons.Rounded.Smartphone
                                                } else {
                                                    Icons.Rounded.Computer
                                                },
                                                contentDescription = null,
                                                tint = if (isPrimary) {
                                                    MaterialTheme.colorScheme.primary
                                                } else {
                                                    MaterialTheme.colorScheme.onSurfaceVariant
                                                },
                                                modifier = Modifier.size(18.dp),
                                            )
                                            Column(
                                                modifier = Modifier.weight(1f),
                                                verticalArrangement = Arrangement.spacedBy(2.dp),
                                            ) {
                                                Row(
                                                    verticalAlignment = Alignment.CenterVertically,
                                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                                ) {
                                                    Text(
                                                        text = dev.deviceName,
                                                        style = MaterialTheme.typography.titleSmall,
                                                        maxLines = 1,
                                                        overflow = TextOverflow.Ellipsis,
                                                        modifier = Modifier.weight(1f, fill = false),
                                                    )
                                                    if (dev.isCurrent) {
                                                        Surface(
                                                            shape = RoundedCornerShape(4.dp),
                                                            color = MaterialTheme.colorScheme.surfaceVariant,
                                                        ) {
                                                            Text(
                                                                text = "本机",
                                                                style = MaterialTheme.typography.labelSmall,
                                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                                modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                                                            )
                                                        }
                                                    }
                                                }
                                                Row(
                                                    verticalAlignment = Alignment.CenterVertically,
                                                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                                                ) {
                                                    Box(
                                                        modifier = Modifier
                                                            .size(6.dp)
                                                            .clip(CircleShape)
                                                            .background(
                                                                if (dev.isOnline) {
                                                                    MaterialTheme.reteColors.statusOnlineText
                                                                } else {
                                                                    MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.5f)
                                                                },
                                                            ),
                                                    )
                                                    Text(
                                                        text = if (dev.isOnline) "在线" else "离线",
                                                        style = MaterialTheme.typography.labelSmall,
                                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                    )
                                                }
                                            }
                                            if (isPrimary) {
                                                Surface(
                                                    shape = RoundedCornerShape(6.dp),
                                                    color = MaterialTheme.colorScheme.primaryContainer,
                                                ) {
                                                    Text(
                                                        text = "主设备",
                                                        style = MaterialTheme.typography.labelSmall,
                                                        color = MaterialTheme.reteColors.brandText,
                                                        fontWeight = FontWeight.Medium,
                                                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                                                    )
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            HorizontalDivider(
                                color = MaterialTheme.reteColors.subtleDivider,
                                thickness = 0.5.dp,
                            )

                            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                    Text(
                                        text = "副设备主动接收",
                                        style = MaterialTheme.typography.titleSmall,
                                    )
                                    Text(
                                        text = "开启后小于阈值自动下载、超过阈值询问；关闭后仅同步记录并按需点击下载",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }

                                val secondaryDevices = activeDevices.filter {
                                    effectivePrimaryId == null || !it.deviceId.equals(effectivePrimaryId, ignoreCase = true)
                                }
                                SectionCard {
                                    Column {
                                        secondaryDevices.forEachIndexed { idx, dev ->
                                            val enabled = currentOverrides.firstOrNull {
                                                it.deviceId.equals(dev.deviceId, ignoreCase = true)
                                            }?.enabled ?: false
                                            Row(
                                                modifier = Modifier
                                                    .fillMaxWidth()
                                                    .padding(horizontal = 12.dp, vertical = 10.dp),
                                                verticalAlignment = Alignment.CenterVertically,
                                                horizontalArrangement = Arrangement.spacedBy(10.dp),
                                            ) {
                                                Icon(
                                                    imageVector = if (dev.deviceType == FfiDeviceType.ANDROID) {
                                                        Icons.Rounded.Smartphone
                                                    } else {
                                                        Icons.Rounded.Computer
                                                    },
                                                    contentDescription = null,
                                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                                    modifier = Modifier.size(18.dp),
                                                )
                                                Column(
                                                    modifier = Modifier.weight(1f),
                                                    verticalArrangement = Arrangement.spacedBy(2.dp),
                                                ) {
                                                    Row(
                                                        verticalAlignment = Alignment.CenterVertically,
                                                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                                                    ) {
                                                        Text(
                                                            text = dev.deviceName,
                                                            style = MaterialTheme.typography.titleSmall,
                                                            maxLines = 1,
                                                            overflow = TextOverflow.Ellipsis,
                                                            modifier = Modifier.weight(1f, fill = false),
                                                        )
                                                        if (dev.isCurrent) {
                                                            Surface(
                                                                shape = RoundedCornerShape(4.dp),
                                                                color = MaterialTheme.colorScheme.surfaceVariant,
                                                            ) {
                                                                Text(
                                                                    text = "本机",
                                                                    style = MaterialTheme.typography.labelSmall,
                                                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                                    modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                                                                )
                                                            }
                                                        }
                                                    }
                                                    Text(
                                                        text = if (enabled) {
                                                            "允许主动接收 · 小于阈值自动下载"
                                                        } else {
                                                            "仅同步记录 · 按需点击下载"
                                                        },
                                                        style = MaterialTheme.typography.labelSmall,
                                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                        maxLines = 1,
                                                        overflow = TextOverflow.Ellipsis,
                                                    )
                                                }
                                                Switch(
                                                    checked = enabled,
                                                    enabled = !savingPolicy,
                                                    colors = reteSwitchColors(),
                                                    onCheckedChange = { next ->
                                                        val nextOverrides = currentOverrides
                                                            .filterNot { it.deviceId.equals(dev.deviceId, ignoreCase = true) } +
                                                            FfiDeviceAutoReceiveRule(
                                                                deviceId = dev.deviceId,
                                                                enabled = next,
                                                            )
                                                        persistPolicy(
                                                            mode = currentMode,
                                                            primaryDeviceId = currentPolicy?.primaryDeviceId,
                                                            overrides = nextOverrides,
                                                        )
                                                    },
                                                )
                                            }
                                            if (idx < secondaryDevices.lastIndex) {
                                                HorizontalDivider(
                                                    color = MaterialTheme.reteColors.subtleDivider,
                                                    thickness = 0.5.dp,
                                                    modifier = Modifier.padding(start = 40.dp),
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
    }

    if (showDevicesSheet) {
        val busyTextColor = MaterialTheme.reteColors.statusBusyText
        ModalBottomSheet(
            onDismissRequest = { showDevicesSheet = false },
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
                                            onClick = { revokeConfirmDevice = dev },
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

    revokeConfirmDevice?.let { dev ->
        val busyTextColor = MaterialTheme.reteColors.statusBusyText
        AlertDialog(
            onDismissRequest = { revokeConfirmDevice = null },
            title = { Text("确认吊销设备") },
            text = {
                Text("吊销「${dev.deviceName}」后，该设备将无法继续同步消息或接收剪贴板，如需恢复需重新扫码绑定。")
            },
            confirmButton = {
                TextButton(onClick = {
                    revokeConfirmDevice = null
                    revokingIds = revokingIds + dev.deviceId
                    scope.launch {
                        ReteEngineHolder.revokeDevice(dev.deviceId)
                            .onSuccess {
                                Toast.makeText(context, "已吊销该设备", Toast.LENGTH_SHORT).show()
                                reloadOwnDevices()
                            }
                            .onFailure { err ->
                                Toast.makeText(
                                    context,
                                    ErrorHumanizer.humanize(err, "吊销失败，请重试"),
                                    Toast.LENGTH_SHORT,
                                ).show()
                            }
                        revokingIds = revokingIds - dev.deviceId
                    }
                }) {
                    Text("确认吊销", color = busyTextColor)
                }
            },
            dismissButton = {
                TextButton(onClick = { revokeConfirmDevice = null }) { Text("取消") }
            },
        )
    }

    if (showClipboardSheet) {
        var clipText by remember { mutableStateOf(readClipboardText(context)) }
        var isPushing by remember { mutableStateOf(false) }

        ModalBottomSheet(
            onDismissRequest = { if (!isPushing) showClipboardSheet = false },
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
                                    showClipboardSheet = false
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

    if (showAppLockSheet) {
        AppLockSettingsSheet(
            uiState = uiState,
            onDismiss = { showAppLockSheet = false },
        )
    }

    if (showAboutDialog) {
        var versionTapCount by remember { mutableIntStateOf(0) }
        val showLoEasterEgg = versionTapCount >= 5
        AlertDialog(
            onDismissRequest = { showAboutDialog = false },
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
                TextButton(onClick = { showAboutDialog = false }) { Text("关闭") }
            },
        )
    }
}

private fun readClipboardText(context: Context): String = runCatching {
    val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
    val clip = cm?.primaryClip ?: return@runCatching ""
    if (clip.itemCount <= 0) return@runCatching ""
    clip.getItemAt(0)?.coerceToText(context)?.toString().orEmpty()
}.getOrDefault("")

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
    val busyTextColor = MaterialTheme.reteColors.statusBusyText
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
                .navigationBarsPadding()
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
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
                        enabled = !busy,
                        label = { Text("设置 PIN 或密码（至少 4 位）") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = confirmPin,
                        onValueChange = { confirmPin = it; errorMsg = null },
                        enabled = !busy,
                        label = { Text("再次确认 PIN 或密码") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (errorMsg != null) {
                        Text(errorMsg.orEmpty(), style = MaterialTheme.typography.bodySmall, color = busyTextColor)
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
                                            errorMsg = ErrorHumanizer.humanize(err, "启用失败，请重试")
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
                                            Toast.makeText(
                                                context,
                                                ErrorHumanizer.humanize(err, "锁屏失败，请重试"),
                                                Toast.LENGTH_SHORT,
                                            ).show()
                                        }
                                }
                            },
                        ) {
                            Icon(Icons.Rounded.Lock, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(modifier = Modifier.width(4.dp))
                            Text("立即锁屏", maxLines = 1)
                        }
                    }

                    // Biometric quick unlock switch (local preference, backed by PIN lock)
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
                                        BiometricAvailability.Available -> "快捷解锁仅对本机生效，仍受 PIN 密码保护"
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
                                colors = reteSwitchColors(),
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
                        verticalArrangement = Arrangement.spacedBy(4.dp),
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
                        ) { Text("修改 PIN 密码", maxLines = 1, overflow = TextOverflow.Ellipsis) }
                        TextButton(
                            onClick = { resetFields(); mode = AppLockSheetMode.DisablePin },
                            modifier = Modifier.weight(1f),
                        ) { Text("关闭应用锁", color = busyTextColor, maxLines = 1) }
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
                        enabled = !busy,
                        label = { Text("当前 PIN 或密码") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = newPin,
                        onValueChange = { newPin = it; errorMsg = null },
                        enabled = !busy,
                        label = { Text("新 PIN 或密码（至少 4 位）") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = confirmPin,
                        onValueChange = { confirmPin = it; errorMsg = null },
                        enabled = !busy,
                        label = { Text("确认新 PIN 或密码") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (errorMsg != null) {
                        Text(errorMsg.orEmpty(), style = MaterialTheme.typography.bodySmall, color = busyTextColor)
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
                                        errorMsg = verify.exceptionOrNull()?.let {
                                            ErrorHumanizer.humanize(it, "当前密码不正确")
                                        } ?: "当前密码不正确"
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
                                            errorMsg = ErrorHumanizer.humanize(err, "修改失败，请重试")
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
                        enabled = !busy,
                        label = { Text("当前 PIN 或密码") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (errorMsg != null) {
                        Text(errorMsg.orEmpty(), style = MaterialTheme.typography.bodySmall, color = busyTextColor)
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
                                            errorMsg = ErrorHumanizer.humanize(err, "关闭失败，请重试")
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
            textAlign = TextAlign.End,
            modifier = Modifier.weight(1f, fill = false),
        )
    }
}

@Composable
private fun ProfileMenuRow(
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

private fun themeModeIcon(mode: ThemeMode): ImageVector = when (mode) {
    ThemeMode.SYSTEM -> Icons.Rounded.BrightnessAuto
    ThemeMode.LIGHT -> Icons.Rounded.LightMode
    ThemeMode.DARK -> Icons.Rounded.DarkMode
}

private fun themeModeDescription(mode: ThemeMode): String = when (mode) {
    ThemeMode.SYSTEM -> "自动同步手机系统深浅色"
    ThemeMode.LIGHT -> "始终使用明亮浅色办公界面"
    ThemeMode.DARK -> "始终使用柔和深炭色界面"
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ThemeModeBottomSheet(
    currentMode: ThemeMode,
    onDismiss: () -> Unit,
    onSelectMode: (ThemeMode) -> Unit,
) {
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = "外观主题",
                style = MaterialTheme.typography.titleLarge,
            )

            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                ThemeMode.entries.forEach { mode ->
                    val selected = currentMode == mode
                    Surface(
                        shape = RoundedCornerShape(10.dp),
                        color = if (selected) {
                            MaterialTheme.colorScheme.primaryContainer
                        } else {
                            MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.5f)
                        },
                        border = BorderStroke(
                            width = if (selected) 1.5.dp else 0.5.dp,
                            color = if (selected) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.outlineVariant
                            },
                        ),
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(10.dp))
                            .clickable { onSelectMode(mode) },
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 14.dp, vertical = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            Surface(
                                shape = RoundedCornerShape(9.dp),
                                color = if (selected) {
                                    MaterialTheme.colorScheme.primary.copy(alpha = 0.14f)
                                } else {
                                    MaterialTheme.colorScheme.surface
                                },
                                modifier = Modifier.size(36.dp),
                            ) {
                                Icon(
                                    imageVector = themeModeIcon(mode),
                                    contentDescription = null,
                                    tint = if (selected) {
                                        MaterialTheme.reteColors.brandText
                                    } else {
                                        MaterialTheme.colorScheme.onSurfaceVariant
                                    },
                                    modifier = Modifier.padding(8.dp),
                                )
                            }
                            Column(
                                modifier = Modifier.weight(1f),
                                verticalArrangement = Arrangement.spacedBy(2.dp),
                            ) {
                                Text(
                                    text = mode.label,
                                    style = MaterialTheme.typography.titleSmall,
                                    color = if (selected) {
                                        MaterialTheme.reteColors.brandText
                                    } else {
                                        MaterialTheme.colorScheme.onSurface
                                    },
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    text = themeModeDescription(mode),
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            if (selected) {
                                Icon(
                                    imageVector = Icons.Rounded.Check,
                                    contentDescription = "已选中",
                                    tint = MaterialTheme.colorScheme.primary,
                                    modifier = Modifier.size(20.dp),
                                )
                            }
                        }
                    }
                }
            }

            Text(
                text = "切换后立即生效，状态栏与导航栏图标将自动适配明暗对比度。",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
private fun AccentColorBottomSheet(
    currentHex: String,
    onDismiss: () -> Unit,
    onSelectHex: (String) -> Unit,
    onResetDefault: () -> Unit,
) {
    var hexInput by remember(currentHex) { mutableStateOf(currentHex) }
    var hexError by remember { mutableStateOf<String?>(null) }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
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
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "主题强调色",
                    style = MaterialTheme.typography.titleLarge,
                    modifier = Modifier.weight(1f),
                )
                TextButton(
                    onClick = {
                        onResetDefault()
                        hexInput = AppearancePrefs.DEFAULT_ACCENT_HEX
                        hexError = null
                    },
                ) {
                    Text("恢复默认")
                }
            }

            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                AppearancePrefs.ACCENT_PRESETS.forEach { preset ->
                    val selected = currentHex.equals(preset.hex, ignoreCase = true)
                    val rgb = remember(preset.hex) { AppearancePrefs.parseHexRgb(preset.hex) }
                    val swatchColor = Color(rgb.r, rgb.g, rgb.b)
                    Surface(
                        shape = RoundedCornerShape(10.dp),
                        color = if (selected) {
                            MaterialTheme.colorScheme.primaryContainer
                        } else {
                            MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.5f)
                        },
                        border = BorderStroke(
                            width = if (selected) 1.5.dp else 0.5.dp,
                            color = if (selected) swatchColor else MaterialTheme.colorScheme.outlineVariant,
                        ),
                        modifier = Modifier.clickable {
                            hexInput = preset.hex
                            hexError = null
                            onSelectHex(preset.hex)
                        },
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Box(
                                modifier = Modifier
                                    .size(20.dp)
                                    .clip(CircleShape)
                                    .background(swatchColor),
                                contentAlignment = Alignment.Center,
                            ) {
                                if (selected) {
                                    Icon(
                                        imageVector = Icons.Rounded.Check,
                                        contentDescription = null,
                                        tint = Color.White,
                                        modifier = Modifier.size(13.dp),
                                    )
                                }
                            }
                            Text(
                                text = preset.label,
                                style = MaterialTheme.typography.labelLarge,
                                color = if (selected) MaterialTheme.reteColors.brandText else MaterialTheme.colorScheme.onSurface,
                                maxLines = 1,
                            )
                        }
                    }
                }
            }

            HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)

            Text(
                text = "自定义 Hex 色值",
                style = MaterialTheme.typography.titleSmall,
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalAlignment = Alignment.Top,
            ) {
                val previewNormalized = AppearancePrefs.normalizeHexColor(hexInput)
                val previewColor = remember(previewNormalized, currentHex) {
                    val rgb = AppearancePrefs.parseHexRgb(previewNormalized ?: currentHex)
                    Color(rgb.r, rgb.g, rgb.b)
                }
                Box(
                    modifier = Modifier
                        .padding(top = 12.dp)
                        .size(32.dp)
                        .clip(CircleShape)
                        .background(previewColor)
                        .border(1.dp, MaterialTheme.colorScheme.outlineVariant, CircleShape),
                )
                OutlinedTextField(
                    value = hexInput,
                    onValueChange = {
                        hexInput = it.take(7)
                        hexError = null
                    },
                    label = { Text("例如 #D94826") },
                    isError = hexError != null,
                    supportingText = hexError?.let { msg -> { Text(msg) } },
                    singleLine = true,
                    modifier = Modifier.weight(1f),
                )
                Button(
                    modifier = Modifier.padding(top = 8.dp),
                    onClick = {
                        val normalized = AppearancePrefs.normalizeHexColor(hexInput)
                        if (normalized == null) {
                            hexError = "请输入 6 位 Hex 色值"
                        } else {
                            hexError = null
                            hexInput = normalized
                            onSelectHex(normalized)
                        }
                    },
                ) {
                    Text("应用")
                }
            }
            Text(
                text = "自动适配明暗双色主题，并校验文字对比度满足 WCAG AA（≥ 4.5:1）。",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun EditProfileDialog(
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
