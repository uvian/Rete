package com.limes.android.ui.screens

import android.Manifest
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ContentPasteGo
import androidx.compose.material.icons.rounded.Devices
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Fingerprint
import androidx.compose.material.icons.rounded.FolderCopy
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Lan
import androidx.compose.material.icons.rounded.Palette
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import com.limes.android.BuildConfig
import com.limes.android.core.AppLockPrefs
import com.limes.android.core.AppearancePrefs
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.ffi.FfiDeviceAutoReceiveRule
import com.limes.android.ffi.FfiMultiDeviceFileMode
import com.limes.android.ffi.FfiMultiDeviceFilePolicy
import com.limes.android.ffi.FfiOwnDevice
import com.limes.android.ffi.FfiPresenceStatus
import com.limes.android.ui.components.AvatarBadge
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.PresenceBadge
import com.limes.android.ui.components.SafeBitmapLoader
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.presenceLabel
import com.limes.android.ui.components.shortHexId
import com.limes.android.ui.screens.profile.AboutReteDialog
import com.limes.android.ui.screens.profile.AccentColorBottomSheet
import com.limes.android.ui.screens.profile.AppLockSettingsSheet
import com.limes.android.ui.screens.profile.AvatarPickerSheet
import com.limes.android.ui.screens.profile.ClipboardPushSheet
import com.limes.android.ui.screens.profile.EditProfileDialog
import com.limes.android.ui.screens.profile.MultiDeviceFilePolicySheet
import com.limes.android.ui.screens.profile.OwnDevicesSheet
import com.limes.android.ui.screens.profile.PairingPasteSheet
import com.limes.android.ui.screens.profile.ProfileMenuRow
import com.limes.android.ui.screens.profile.RevokeDeviceConfirmDialog
import com.limes.android.ui.screens.profile.StatusKeyValueRow
import com.limes.android.ui.screens.profile.ThemeModeBottomSheet
import com.limes.android.ui.screens.profile.themeModeIcon
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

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
        AvatarPickerSheet(
            hasCustomAvatar = !profile?.avatarHash.isNullOrBlank(),
            updatingAvatar = updatingAvatar,
            onDismiss = { showAvatarSheet = false },
            onPickFromGallery = {
                showAvatarSheet = false
                avatarPicker.launch(
                    PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                )
            },
            onClearAvatar = {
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
        PairingPasteSheet(
            onDismiss = { showPairingSheet = false },
            onPaired = { msg ->
                showPairingSheet = false
                Toast.makeText(context, msg, Toast.LENGTH_LONG).show()
                showDevicesSheet = true
                reloadOwnDevices()
            },
        )
    }

    if (showMultiDevicePolicySheet) {
        MultiDeviceFilePolicySheet(
            ownDevices = ownDevices,
            currentPolicy = multiDevicePolicy ?: uiState.multiDevicePolicy,
            loadingPolicy = loadingPolicy,
            savingPolicy = savingPolicy,
            onDismiss = { showMultiDevicePolicySheet = false },
            onRefresh = { reloadMultiDevicePolicy() },
            onManageDevices = {
                showMultiDevicePolicySheet = false
                showDevicesSheet = true
                reloadOwnDevices()
            },
            onUpdatePolicy = ::persistPolicy,
        )
    }

    if (showDevicesSheet) {
        OwnDevicesSheet(
            ownDevices = ownDevices,
            loadingDevices = loadingDevices,
            revokingIds = revokingIds,
            onDismiss = { showDevicesSheet = false },
            onRequestRevoke = { dev -> revokeConfirmDevice = dev },
        )
    }

    revokeConfirmDevice?.let { dev ->
        RevokeDeviceConfirmDialog(
            device = dev,
            onDismiss = { revokeConfirmDevice = null },
            onConfirm = {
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
            },
        )
    }

    if (showClipboardSheet) {
        ClipboardPushSheet(
            onDismiss = { showClipboardSheet = false },
        )
    }

    if (showAppLockSheet) {
        AppLockSettingsSheet(
            uiState = uiState,
            onDismiss = { showAppLockSheet = false },
        )
    }

    if (showAboutDialog) {
        AboutReteDialog(
            onDismiss = { showAboutDialog = false },
        )
    }
}
