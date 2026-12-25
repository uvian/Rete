package com.limes.android

import android.Manifest
import android.app.KeyguardManager
import android.app.NotificationManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color as AndroidColor
import android.os.Build
import android.os.Bundle
import android.view.WindowManager
import android.widget.Toast
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ChatBubbleOutline
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ContentPaste
import androidx.compose.material.icons.rounded.PeopleOutline
import androidx.compose.material.icons.rounded.PersonOutline
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.SwapVert
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation.NavType
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import androidx.navigation.navArgument
import com.limes.android.core.AppearancePrefs
import com.limes.android.core.EnginePhase
import com.limes.android.core.IncomingClipboardItem
import com.limes.android.core.IncomingSharePayload
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.core.ShareIntentParser
import com.limes.android.ffi.FfiTransferState
import com.limes.android.service.ReteForegroundService
import com.limes.android.ui.components.AppLockOverlay
import com.limes.android.ui.components.RecoveryCodeSavedCard
import com.limes.android.ui.components.ShareTargetSheet
import com.limes.android.ui.screens.ChatScreen
import com.limes.android.ui.screens.ContactsTabScreen
import com.limes.android.ui.screens.MessagesTabScreen
import com.limes.android.ui.screens.ProfileTabScreen
import com.limes.android.ui.screens.QrScannerScreen
import com.limes.android.ui.screens.SharedCabinetScreen
import com.limes.android.ui.screens.TransfersTabScreen
import com.limes.android.ui.screens.buildChatRoute
import com.limes.android.ui.theme.ReteTheme
import com.limes.android.ui.theme.StatusAway
import com.limes.android.ui.theme.StatusBusy
import com.limes.android.ui.theme.StatusMuted
import com.limes.android.ui.theme.StatusOnline
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow

private data class PendingChatNavigation(
    val convId: String,
    val title: String,
    val nonce: Long = System.nanoTime(),
)

/**
 * Extends [FragmentActivity] as required by [androidx.biometric.BiometricPrompt].
 */
class MainActivity : FragmentActivity() {

    private val pendingShare = MutableStateFlow<IncomingSharePayload?>(null)
    private val pendingChatNav = MutableStateFlow<PendingChatNavigation?>(null)
    private val pendingClipboardCopyId = MutableStateFlow<Long?>(null)

    private val requestNotificationPermission = registerForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) {
        // Notification denial still allows full LAN engine functionality.
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        maybeRequestNotificationPermission()
        ReteEngineHolder.ensureStarted(this)
        if (ReteEngineHolder.uiState.value.appLockEnabled) {
            window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        }
        ReteForegroundService.start(this)
        consumeIncomingIntent(intent)

        setContent {
            val uiState by ReteEngineHolder.uiState.collectAsStateWithLifecycle()
            val isDarkTheme = AppearancePrefs.resolveIsDark(
                mode = uiState.themeMode,
                systemDark = isSystemInDarkTheme(),
            )
            DisposableEffect(isDarkTheme) {
                enableEdgeToEdge(
                    statusBarStyle = if (isDarkTheme) {
                        SystemBarStyle.dark(AndroidColor.TRANSPARENT)
                    } else {
                        SystemBarStyle.light(AndroidColor.TRANSPARENT, AndroidColor.TRANSPARENT)
                    },
                    navigationBarStyle = if (isDarkTheme) {
                        SystemBarStyle.dark(AndroidColor.TRANSPARENT)
                    } else {
                        SystemBarStyle.light(
                            AndroidColor.TRANSPARENT,
                            AndroidColor.argb(0x80, 0x1b, 0x1b, 0x1b),
                        )
                    },
                )
                onDispose {}
            }
            ReteTheme(darkTheme = isDarkTheme, accentHex = uiState.accentHex) {
                ReteAppRoot(
                    pendingShareFlow = pendingShare,
                    onConsumeShare = { pendingShare.value = null },
                    pendingChatNavFlow = pendingChatNav,
                    onConsumeChatNav = { pendingChatNav.value = null },
                    pendingClipboardCopyIdFlow = pendingClipboardCopyId,
                    onConsumeClipboardCopy = { pendingClipboardCopyId.value = null },
                    onSecureFlagChanged = ::applySecureFlag,
                )
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        // Re-evaluate lock timeout before consuming incoming Share Sheet or deep-link intents.
        ReteEngineHolder.onAppReturnedToForeground(this)
        consumeIncomingIntent(intent)
    }

    override fun onStart() {
        super.onStart()
        ReteEngineHolder.onAppReturnedToForeground(this)
        // Restart keep-alive service & MulticastLock if stopped by Android 15 dataSync timeout or OS kill.
        ReteForegroundService.ensureRunning(this)
    }

    override fun onStop() {
        super.onStop()
        if (!isChangingConfigurations) {
            ReteEngineHolder.onAppEnteredBackground(this)
        }
    }

    private fun applySecureFlag(enabled: Boolean) {
        if (enabled) {
            window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        } else {
            window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
        }
    }

    companion object {
        internal fun shouldEnableWindowSecureFlag(
            appLockEnabled: Boolean,
            burnSecureActive: Boolean,
        ): Boolean = appLockEnabled || burnSecureActive
    }

    private fun consumeIncomingIntent(incoming: Intent?) {
        if (incoming == null) return

        // 1. Android system Share Sheet (ACTION_SEND / ACTION_SEND_MULTIPLE)
        val privateDirs = listOfNotNull(
            runCatching { filesDir.absolutePath }.getOrNull(),
            runCatching { cacheDir.absolutePath }.getOrNull(),
            applicationInfo?.dataDir,
        )
        val sharePayload = ShareIntentParser.parse(incoming, privateDataDirs = privateDirs)
        if (sharePayload != null) {
            pendingShare.value = sharePayload
            ShareIntentParser.clearShareExtras(incoming)
            return
        }

        // 2. Notification click action: copy clipboard content safely after gaining focus
        if (incoming.action == ReteForegroundService.ACTION_COPY_CLIPBOARD) {
            val clipId = incoming.getLongExtra(ReteForegroundService.EXTRA_CLIPBOARD_ID, -1L)
            if (clipId > 0L) {
                pendingClipboardCopyId.value = clipId
            }
            incoming.action = Intent.ACTION_MAIN
            runCatching { incoming.setDataAndType(null, null) }
            runCatching { incoming.removeExtra(ReteForegroundService.EXTRA_CLIPBOARD_ID) }
            return
        }

        // 3. Notification click deep-link to a specific conversation
        val convId = runCatching { incoming.getStringExtra(ReteForegroundService.EXTRA_CONV_ID) }.getOrNull()
        if (!convId.isNullOrBlank()) {
            val title = runCatching {
                incoming.getStringExtra(ReteForegroundService.EXTRA_CONV_TITLE)
            }.getOrNull().orEmpty()
            pendingChatNav.value = PendingChatNavigation(convId = convId, title = title)
            incoming.action = Intent.ACTION_MAIN
            runCatching { incoming.setDataAndType(null, null) }
            runCatching { incoming.removeExtra(ReteForegroundService.EXTRA_CONV_ID) }
            runCatching { incoming.removeExtra(ReteForegroundService.EXTRA_CONV_TITLE) }
        }
    }

    private fun maybeRequestNotificationPermission() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            val granted = ContextCompat.checkSelfPermission(
                this,
                Manifest.permission.POST_NOTIFICATIONS,
            ) == PackageManager.PERMISSION_GRANTED
            if (!granted) {
                requestNotificationPermission.launch(Manifest.permission.POST_NOTIFICATIONS)
            }
        }
    }
}

private enum class ReteTab(
    val route: String,
    val label: String,
    val icon: ImageVector,
) {
    Messages("messages", "消息", Icons.Rounded.ChatBubbleOutline),
    Contacts("contacts", "通讯录", Icons.Rounded.PeopleOutline),
    Transfers("transfers", "传输", Icons.Rounded.SwapVert),
    Profile("profile", "我的", Icons.Rounded.PersonOutline),
}

private const val ROUTE_SHARED_CABINETS = "shared_cabinets"
private const val ROUTE_QR_SCANNER = "qr_scanner"
private const val ROUTE_CHAT = "chat/{convId}?title={title}&anchorMsgId={anchorMsgId}&anchorTsMs={anchorTsMs}"

@Composable
private fun ReteAppRoot(
    pendingShareFlow: MutableStateFlow<IncomingSharePayload?>,
    onConsumeShare: () -> Unit,
    pendingChatNavFlow: MutableStateFlow<PendingChatNavigation?>,
    onConsumeChatNav: () -> Unit,
    pendingClipboardCopyIdFlow: MutableStateFlow<Long?>,
    onConsumeClipboardCopy: () -> Unit,
    onSecureFlagChanged: (Boolean) -> Unit,
) {
    val context = LocalContext.current
    val navController = rememberNavController()
    val uiState by ReteEngineHolder.uiState.collectAsStateWithLifecycle()
    val pendingShare by pendingShareFlow.collectAsStateWithLifecycle()
    val pendingChatNav by pendingChatNavFlow.collectAsStateWithLifecycle()
    val pendingClipId by pendingClipboardCopyIdFlow.collectAsStateWithLifecycle()
    val clipboardBanner by ReteEngineHolder.incomingClipboardBanner.collectAsStateWithLifecycle()

    var openPastePairingSignal by remember { mutableIntStateOf(0) }
    var refreshDevicesSignal by remember { mutableIntStateOf(0) }
    var seenPendingTransferIds by remember { mutableStateOf(emptySet<String>()) }
    var rotatedRecoveryCode by remember { mutableStateOf<String?>(null) }
    var rotatedRecoveryAck by remember { mutableStateOf(false) }
    var burnSecureActive by remember { mutableStateOf(false) }
    // Do not compose chat/contact UI on cold start until App Lock has been unlocked at least once.
    var hasUnlockedThisSession by remember { mutableStateOf(!uiState.isAppLocked) }

    LaunchedEffect(uiState.isAppLocked) {
        if (!uiState.isAppLocked) {
            hasUnlockedThisSession = true
        }
    }

    LaunchedEffect(uiState.appLockEnabled, burnSecureActive) {
        onSecureFlagChanged(
            MainActivity.shouldEnableWindowSecureFlag(
                appLockEnabled = uiState.appLockEnabled,
                burnSecureActive = burnSecureActive,
            ),
        )
    }

    LaunchedEffect(Unit) {
        ReteEngineHolder.userNotices.collect { msg ->
            Toast.makeText(context, msg, Toast.LENGTH_SHORT).show()
        }
    }

    // Auto-dismiss foreground clipboard banner after 10 seconds.
    LaunchedEffect(clipboardBanner?.id) {
        val currentId = clipboardBanner?.id ?: return@LaunchedEffect
        delay(10_000L)
        ReteEngineHolder.dismissClipboardBanner(currentId)
    }

    // Handle notification "复制内容" tap once app has focus and App Lock is unlocked (Android 10+ compliant).
    LaunchedEffect(pendingClipId, uiState.isAppLocked, hasUnlockedThisSession) {
        val clipId = pendingClipId ?: return@LaunchedEffect
        if (uiState.isAppLocked || !hasUnlockedThisSession) return@LaunchedEffect
        val item = ReteEngineHolder.findClipboardItem(clipId)
        if (item != null) {
            copyTextToSystemClipboard(context, item.text)
            Toast.makeText(context, "已复制到剪贴板", Toast.LENGTH_SHORT).show()
            ReteEngineHolder.dismissClipboardBanner(clipId)
            runCatching {
                context.getSystemService(NotificationManager::class.java)
                    ?.cancel(ReteForegroundService.CLIPBOARD_NOTIFICATION_TAG, ReteForegroundService.CLIPBOARD_NOTIFICATION_ID)
            }
        } else {
            Toast.makeText(context, "该剪贴板内容已过期", Toast.LENGTH_SHORT).show()
        }
        onConsumeClipboardCopy()
    }

    fun openChat(
        convId: String,
        title: String,
        anchorMsgId: String? = null,
        anchorTsMs: Long = -1L,
    ) {
        navController.navigate(
            buildChatRoute(
                convId = convId,
                title = title,
                anchorMsgId = anchorMsgId,
                anchorTsMs = anchorTsMs,
            ),
        ) {
            launchSingleTop = true
        }
    }

    // Defer notification deep-link navigation until engine is running, NavHost is mounted, and App Lock is unlocked.
    LaunchedEffect(pendingChatNav, uiState.phase, uiState.isAppLocked, hasUnlockedThisSession) {
        val target = pendingChatNav ?: return@LaunchedEffect
        if (uiState.phase != EnginePhase.Running || uiState.isAppLocked || !hasUnlockedThisSession) {
            return@LaunchedEffect
        }
        val resolvedTitle = target.title.ifBlank {
            uiState.conversations.firstOrNull { it.convId == target.convId }?.title.orEmpty()
        }
        openChat(target.convId, resolvedTitle)
        onConsumeChatNav()
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background),
    ) {
        if (hasUnlockedThisSession) {
            val contentModifier = if (uiState.isAppLocked) {
                Modifier
                    .fillMaxSize()
                    .clearAndSetSemantics { }
            } else {
                Modifier.fillMaxSize()
            }
            NavHost(
                navController = navController,
                startDestination = "tabs",
                modifier = contentModifier,
            ) {
                composable("tabs") {
                    ReteTabsHost(
                        uiState = uiState,
                        seenPendingTransferIds = seenPendingTransferIds,
                        onMarkPendingTransfersSeen = { ids ->
                            if (!seenPendingTransferIds.containsAll(ids)) {
                                seenPendingTransferIds = seenPendingTransferIds + ids
                            }
                        },
                        onOpenChat = { convId, title -> openChat(convId, title) },
                        onOpenChatAtMessage = { convId, title, anchorMsgId, anchorTsMs ->
                            openChat(
                                convId = convId,
                                title = title,
                                anchorMsgId = anchorMsgId,
                                anchorTsMs = anchorTsMs,
                            )
                        },
                        onConversationDeleted = { deletedConvId ->
                            val current = navController.currentBackStackEntry
                            if (current?.destination?.route == ROUTE_CHAT) {
                                // Navigation 2.8.x already Uri-decodes path arguments once.
                                val activeConvId = current.arguments?.getString("convId").orEmpty()
                                if (activeConvId == deletedConvId) {
                                    navController.popBackStack()
                                }
                            }
                        },
                        onOpenSharedCabinets = { navController.navigate(ROUTE_SHARED_CABINETS) },
                        onOpenQrScanner = { navController.navigate(ROUTE_QR_SCANNER) },
                        openPastePairingSignal = openPastePairingSignal,
                        refreshDevicesSignal = refreshDevicesSignal,
                    )
                }
                composable(
                    route = ROUTE_CHAT,
                    arguments = listOf(
                        navArgument("convId") { type = NavType.StringType },
                        navArgument("title") {
                            type = NavType.StringType
                            defaultValue = ""
                        },
                        navArgument("anchorMsgId") {
                            type = NavType.StringType
                            nullable = true
                            defaultValue = null
                        },
                        navArgument("anchorTsMs") {
                            type = NavType.LongType
                            defaultValue = -1L
                        },
                    ),
                ) { entry ->
                    // Navigation 2.8.x decodes path & query params once via Uri.decode / getQueryParameters.
                    val convId = entry.arguments?.getString("convId").orEmpty()
                    val title = entry.arguments?.getString("title").orEmpty()
                    val anchorMsgId = entry.arguments?.getString("anchorMsgId")?.takeIf { it.isNotBlank() }
                    val anchorTsMs = entry.arguments?.getLong("anchorTsMs") ?: -1L
                    ChatScreen(
                        convId = convId,
                        initialTitle = title,
                        uiState = uiState,
                        anchorMsgId = anchorMsgId,
                        anchorTsMs = anchorTsMs,
                        onBack = { navController.popBackStack() },
                        onOpenChat = { targetConvId, targetTitle -> openChat(targetConvId, targetTitle) },
                        onBurnSecureActiveChanged = { active -> burnSecureActive = active },
                    )
                }
                composable(ROUTE_SHARED_CABINETS) {
                    SharedCabinetScreen(
                        uiState = uiState,
                        onBack = { navController.popBackStack() },
                    )
                }
                composable(ROUTE_QR_SCANNER) {
                    QrScannerScreen(
                        onBack = { navController.popBackStack() },
                        onFallbackToPaste = {
                            navController.popBackStack()
                            openPastePairingSignal++
                        },
                        onPairedSuccess = { msg ->
                            navController.popBackStack()
                            Toast.makeText(context, msg, Toast.LENGTH_LONG).show()
                            refreshDevicesSignal++
                        },
                    )
                }
            }
        }

        // Foreground clipboard banner (PC -> Phone)
        val isDeviceLocked = remember(clipboardBanner?.id) {
            runCatching {
                context.getSystemService(KeyguardManager::class.java)?.isKeyguardLocked == true
            }.getOrDefault(false)
        }
        AnimatedVisibility(
            visible = clipboardBanner != null && !uiState.isAppLocked && hasUnlockedThisSession,
            enter = fadeIn() + slideInVertically { -it },
            exit = fadeOut() + slideOutVertically { -it },
            modifier = Modifier
                .align(Alignment.TopCenter)
                .statusBarsPadding()
                .padding(horizontal = 12.dp, vertical = 8.dp),
        ) {
            clipboardBanner?.let { item ->
                ClipboardBannerBar(
                    item = item,
                    hideContent = isDeviceLocked,
                    onCopy = {
                        copyTextToSystemClipboard(context, item.text)
                        Toast.makeText(context, "已复制到剪贴板", Toast.LENGTH_SHORT).show()
                        ReteEngineHolder.dismissClipboardBanner(item.id)
                    },
                    onDismiss = { ReteEngineHolder.dismissClipboardBanner(item.id) },
                )
            }
        }

        // System Share Sheet target selector (shown only once App Lock is unlocked).
        val share = pendingShare
        if (share != null && !uiState.isAppLocked) {
            ShareTargetSheet(
                payload = share,
                uiState = uiState,
                onDismiss = onConsumeShare,
                onSentOpenChat = { convId, title ->
                    onConsumeShare()
                    openChat(convId, title)
                },
            )
        }

        // Fullscreen privacy lock shield (background engine & transfers continue uninterrupted).
        if (uiState.isAppLocked) {
            AppLockOverlay(
                biometricEnabled = uiState.appLockBiometricEnabled,
                onRecoveryCodeRotated = { freshCode ->
                    rotatedRecoveryAck = false
                    rotatedRecoveryCode = freshCode
                },
            )
        }

        // Post-recovery rotated 24-character recovery code dialog (cannot be dismissed accidentally).
        val freshRecovery = rotatedRecoveryCode
        if (freshRecovery != null) {
            Dialog(
                onDismissRequest = {},
                properties = DialogProperties(
                    dismissOnBackPress = false,
                    dismissOnClickOutside = false,
                ),
            ) {
                RecoveryCodeSavedCard(
                    code = freshRecovery,
                    acknowledged = rotatedRecoveryAck,
                    onAckChange = { rotatedRecoveryAck = it },
                    onDone = {
                        rotatedRecoveryCode = null
                        rotatedRecoveryAck = false
                    },
                )
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ReteTabsHost(
    uiState: ReteUiState,
    seenPendingTransferIds: Set<String>,
    onMarkPendingTransfersSeen: (Set<String>) -> Unit,
    onOpenChat: (convId: String, title: String) -> Unit,
    onOpenChatAtMessage: (convId: String, title: String, anchorMsgId: String, anchorTsMs: Long) -> Unit,
    onConversationDeleted: (convId: String) -> Unit,
    onOpenSharedCabinets: () -> Unit,
    onOpenQrScanner: () -> Unit,
    openPastePairingSignal: Int,
    refreshDevicesSignal: Int,
) {
    val tabNav = rememberNavController()
    val backStack by tabNav.currentBackStackEntryAsState()
    val currentRoute = backStack?.destination?.route ?: ReteTab.Messages.route
    val currentTab = ReteTab.entries.firstOrNull { it.route == currentRoute } ?: ReteTab.Messages

    LaunchedEffect(currentTab, uiState.promptedTransferIds) {
        if (currentTab == ReteTab.Transfers && uiState.promptedTransferIds.isNotEmpty()) {
            onMarkPendingTransfersSeen(uiState.promptedTransferIds)
        }
    }

    val unreadTotal = uiState.conversations
        .filter { !it.isMuted }
        .sumOf { it.unreadCount.coerceAtLeast(0L) }
    val activeTransfers = uiState.transfers.count {
        it.state == FfiTransferState.QUEUED ||
            it.state == FfiTransferState.TRANSFERRING ||
            (it.state == FfiTransferState.PENDING_MANUAL &&
                it.transferId in uiState.promptedTransferIds &&
                it.transferId !in uiState.dismissedTransferIds &&
                it.transferId !in seenPendingTransferIds)
    }

    Scaffold(
        topBar = {
            Column(modifier = Modifier.background(MaterialTheme.colorScheme.surface)) {
                TopAppBar(
                    title = {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text(
                                text = currentTab.label,
                                style = MaterialTheme.typography.titleLarge,
                                fontWeight = FontWeight.SemiBold,
                            )
                            Spacer(modifier = Modifier.width(10.dp))
                            EngineStatusPill(uiState.phase)
                        }
                    },
                    actions = {
                        IconButton(onClick = { ReteEngineHolder.triggerNetworkRefresh() }) {
                            Icon(
                                imageVector = Icons.Rounded.Refresh,
                                contentDescription = "刷新网络发现",
                            )
                        }
                    },
                    colors = TopAppBarDefaults.topAppBarColors(
                        containerColor = MaterialTheme.colorScheme.surface,
                    ),
                )
                HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
            }
        },
        bottomBar = {
            Column {
                HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
                NavigationBar(
                    containerColor = MaterialTheme.colorScheme.surface,
                    tonalElevation = 0.dp,
                ) {
                    ReteTab.entries.forEach { tab ->
                        val selected = currentRoute == tab.route
                        val badgeCount = when (tab) {
                            ReteTab.Messages -> unreadTotal
                            ReteTab.Transfers -> activeTransfers.toLong()
                            else -> 0L
                        }
                        NavigationBarItem(
                            selected = selected,
                            onClick = {
                                if (!selected) {
                                    tabNav.navigate(tab.route) {
                                        popUpTo(ReteTab.Messages.route) { saveState = true }
                                        launchSingleTop = true
                                        restoreState = true
                                    }
                                }
                            },
                            icon = {
                                BadgedBox(
                                    badge = {
                                        if (badgeCount > 0L) {
                                            Badge(
                                                containerColor = MaterialTheme.colorScheme.primary,
                                                contentColor = MaterialTheme.colorScheme.onPrimary,
                                            ) {
                                                Text(if (badgeCount > 99L) "99+" else badgeCount.toString())
                                            }
                                        }
                                    },
                                ) {
                                    Icon(imageVector = tab.icon, contentDescription = tab.label)
                                }
                            },
                            label = {
                                Text(
                                    text = tab.label,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            },
                            colors = NavigationBarItemDefaults.colors(
                                selectedIconColor = MaterialTheme.colorScheme.primary,
                                selectedTextColor = MaterialTheme.colorScheme.primary,
                                indicatorColor = MaterialTheme.colorScheme.primaryContainer,
                            ),
                        )
                    }
                }
            }
        },
    ) { innerPadding ->
        NavHost(
            navController = tabNav,
            startDestination = ReteTab.Messages.route,
            modifier = Modifier
                .fillMaxSize()
                .background(MaterialTheme.colorScheme.background)
                .padding(innerPadding),
        ) {
            composable(ReteTab.Messages.route) {
                MessagesTabScreen(
                    uiState = uiState,
                    onOpenChat = onOpenChat,
                    onOpenChatAtMessage = onOpenChatAtMessage,
                    onConversationDeleted = onConversationDeleted,
                )
            }
            composable(ReteTab.Contacts.route) {
                ContactsTabScreen(
                    uiState = uiState,
                    onOpenChat = onOpenChat,
                    onOpenSharedCabinets = onOpenSharedCabinets,
                )
            }
            composable(ReteTab.Transfers.route) {
                TransfersTabScreen(uiState = uiState)
            }
            composable(ReteTab.Profile.route) {
                ProfileTabScreen(
                    uiState = uiState,
                    onOpenQrScanner = onOpenQrScanner,
                    openPastePairingSignal = openPastePairingSignal,
                    refreshDevicesSignal = refreshDevicesSignal,
                )
            }
        }
    }
}

@Composable
private fun EngineStatusPill(phase: EnginePhase) {
    val (label, dotColor) = when (phase) {
        EnginePhase.Running -> "已就绪" to StatusOnline
        EnginePhase.Starting -> "连接中" to StatusAway
        EnginePhase.Error -> "需检查" to StatusBusy
        EnginePhase.Stopped -> "未启动" to StatusMuted
    }
    Surface(
        shape = RoundedCornerShape(999.dp),
        color = MaterialTheme.colorScheme.surfaceVariant,
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(7.dp)
                    .clip(CircleShape)
                    .background(dotColor),
            )
            Spacer(modifier = Modifier.width(5.dp))
            Text(
                text = label,
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

private fun copyTextToSystemClipboard(context: Context, text: String) {
    runCatching {
        val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
        cm?.setPrimaryClip(ClipData.newPlainText("Rete", text))
    }
}

@Composable
private fun ClipboardBannerBar(
    item: IncomingClipboardItem,
    hideContent: Boolean,
    onCopy: () -> Unit,
    onDismiss: () -> Unit,
) {
    Surface(
        shape = RoundedCornerShape(14.dp),
        color = MaterialTheme.colorScheme.surface,
        shadowElevation = 6.dp,
        border = BorderStroke(0.5.dp, MaterialTheme.colorScheme.outlineVariant),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 12.dp, end = 6.dp, top = 10.dp, bottom = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Surface(
                shape = RoundedCornerShape(9.dp),
                color = MaterialTheme.colorScheme.primaryContainer,
                modifier = Modifier.size(34.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.ContentPaste,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.padding(7.dp),
                )
            }
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = "来自 ${item.senderDeviceName} 的剪贴板",
                    style = MaterialTheme.typography.labelMedium,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = if (hideContent) "锁屏状态下已隐藏内容" else item.text.replace('\n', ' ').trim(),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Button(
                onClick = onCopy,
                enabled = !hideContent,
                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
            ) {
                Text("复制", style = MaterialTheme.typography.labelMedium, maxLines = 1)
            }
            IconButton(onClick = onDismiss, modifier = Modifier.size(32.dp)) {
                Icon(
                    imageVector = Icons.Rounded.Close,
                    contentDescription = "关闭",
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
}
