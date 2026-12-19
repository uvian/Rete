package com.limes.android

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.view.WindowManager
import android.widget.Toast
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ChatBubbleOutline
import androidx.compose.material.icons.rounded.PeopleOutline
import androidx.compose.material.icons.rounded.PersonOutline
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.SwapVert
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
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
import com.limes.android.core.EnginePhase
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
import com.limes.android.ui.theme.ReteTheme
import com.limes.android.ui.theme.StatusAway
import com.limes.android.ui.theme.StatusBusy
import com.limes.android.ui.theme.StatusMuted
import com.limes.android.ui.theme.StatusOnline
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.flow.MutableStateFlow
import java.net.URLDecoder
import java.net.URLEncoder
import java.nio.charset.StandardCharsets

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
            ReteTheme {
                ReteAppRoot(
                    pendingShareFlow = pendingShare,
                    onConsumeShare = { pendingShare.value = null },
                    pendingChatNavFlow = pendingChatNav,
                    onConsumeChatNav = { pendingChatNav.value = null },
                    onAppLockEnabledChanged = ::applySecureFlag,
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

        // 2. Notification click deep-link to a specific conversation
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
private const val ROUTE_CHAT = "chat/{convId}?title={title}"

@Composable
private fun ReteAppRoot(
    pendingShareFlow: MutableStateFlow<IncomingSharePayload?>,
    onConsumeShare: () -> Unit,
    pendingChatNavFlow: MutableStateFlow<PendingChatNavigation?>,
    onConsumeChatNav: () -> Unit,
    onAppLockEnabledChanged: (Boolean) -> Unit,
) {
    val context = LocalContext.current
    val navController = rememberNavController()
    val uiState by ReteEngineHolder.uiState.collectAsStateWithLifecycle()
    val pendingShare by pendingShareFlow.collectAsStateWithLifecycle()
    val pendingChatNav by pendingChatNavFlow.collectAsStateWithLifecycle()

    var openPastePairingSignal by remember { mutableIntStateOf(0) }
    var refreshDevicesSignal by remember { mutableIntStateOf(0) }
    var rotatedRecoveryCode by remember { mutableStateOf<String?>(null) }
    var rotatedRecoveryAck by remember { mutableStateOf(false) }
    // Do not compose chat/contact UI on cold start until App Lock has been unlocked at least once.
    var hasUnlockedThisSession by remember { mutableStateOf(!uiState.isAppLocked) }

    LaunchedEffect(uiState.isAppLocked) {
        if (!uiState.isAppLocked) {
            hasUnlockedThisSession = true
        }
    }

    LaunchedEffect(uiState.appLockEnabled) {
        onAppLockEnabledChanged(uiState.appLockEnabled)
    }

    LaunchedEffect(Unit) {
        ReteEngineHolder.userNotices.collect { msg ->
            Toast.makeText(context, msg, Toast.LENGTH_SHORT).show()
        }
    }

    fun openChat(convId: String, title: String) {
        val encId = URLEncoder.encode(convId, StandardCharsets.UTF_8.name())
        val encTitle = URLEncoder.encode(title, StandardCharsets.UTF_8.name())
        navController.navigate("chat/$encId?title=$encTitle") {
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
                        onOpenChat = ::openChat,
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
                    ),
                ) { entry ->
                    val rawId = entry.arguments?.getString("convId").orEmpty()
                    val rawTitle = entry.arguments?.getString("title").orEmpty()
                    val convId = runCatching {
                        URLDecoder.decode(rawId, StandardCharsets.UTF_8.name())
                    }.getOrDefault(rawId)
                    val title = runCatching {
                        URLDecoder.decode(rawTitle, StandardCharsets.UTF_8.name())
                    }.getOrDefault(rawTitle)
                    ChatScreen(
                        convId = convId,
                        initialTitle = title,
                        uiState = uiState,
                        onBack = { navController.popBackStack() },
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
    onOpenChat: (convId: String, title: String) -> Unit,
    onOpenSharedCabinets: () -> Unit,
    onOpenQrScanner: () -> Unit,
    openPastePairingSignal: Int,
    refreshDevicesSignal: Int,
) {
    val tabNav = rememberNavController()
    val backStack by tabNav.currentBackStackEntryAsState()
    val currentRoute = backStack?.destination?.route ?: ReteTab.Messages.route
    val currentTab = ReteTab.entries.firstOrNull { it.route == currentRoute } ?: ReteTab.Messages

    val unreadTotal = uiState.conversations.sumOf { it.unreadCount.coerceAtLeast(0L) }
    val activeTransfers = uiState.transfers.count {
        it.state == FfiTransferState.PENDING_MANUAL ||
            it.state == FfiTransferState.QUEUED ||
            it.state == FfiTransferState.TRANSFERRING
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
                MessagesTabScreen(uiState = uiState, onOpenChat = onOpenChat)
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
