package com.limes.android

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ChatBubbleOutline
import androidx.compose.material.icons.rounded.PeopleOutline
import androidx.compose.material.icons.rounded.PersonOutline
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.SwapVert
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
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
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import com.limes.android.core.EnginePhase
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.service.ReteForegroundService
import com.limes.android.ui.theme.ReteTheme
import com.limes.android.ui.theme.StatusAway
import com.limes.android.ui.theme.StatusBusy
import com.limes.android.ui.theme.StatusMuted
import com.limes.android.ui.theme.StatusOnline

class MainActivity : ComponentActivity() {

    private val requestNotificationPermission = registerForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) {
        // Notification denial still allows full LAN engine functionality.
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        maybeRequestNotificationPermission()
        ReteForegroundService.start(this)
        ReteEngineHolder.ensureStarted(this)

        setContent {
            ReteTheme {
                ReteRootScaffold()
            }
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

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ReteRootScaffold() {
    val navController = rememberNavController()
    val backStack by navController.currentBackStackEntryAsState()
    val currentRoute = backStack?.destination?.route ?: ReteTab.Messages.route
    val currentTab = ReteTab.entries.firstOrNull { it.route == currentRoute } ?: ReteTab.Messages
    val uiState by ReteEngineHolder.uiState.collectAsStateWithLifecycle()

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            text = currentTab.label,
                            style = MaterialTheme.typography.titleLarge,
                            fontWeight = FontWeight.SemiBold,
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        EnginePhasePill(uiState.phase)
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
        },
        bottomBar = {
            Column {
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                NavigationBar(
                    containerColor = MaterialTheme.colorScheme.surface,
                    tonalElevation = 0.dp,
                ) {
                    ReteTab.entries.forEach { tab ->
                        val selected = currentRoute == tab.route
                        NavigationBarItem(
                            selected = selected,
                            onClick = {
                                if (!selected) {
                                    navController.navigate(tab.route) {
                                        popUpTo(ReteTab.Messages.route) { saveState = true }
                                        launchSingleTop = true
                                        restoreState = true
                                    }
                                }
                            },
                            icon = {
                                Icon(
                                    imageVector = tab.icon,
                                    contentDescription = tab.label,
                                )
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
            navController = navController,
            startDestination = ReteTab.Messages.route,
            modifier = Modifier
                .fillMaxSize()
                .background(MaterialTheme.colorScheme.background)
                .padding(innerPadding),
        ) {
            composable(ReteTab.Messages.route) {
                EngineOverviewScreen(
                    sectionTitle = "消息会话（Session 8B 完善）",
                    sectionHint = "当前已完成原生 FFI 引擎底座与前台保活，会话列表数为 ${uiState.conversations.size}。",
                    uiState = uiState,
                )
            }
            composable(ReteTab.Contacts.route) {
                EngineOverviewScreen(
                    sectionTitle = "局域网通讯录（Session 8B 完善）",
                    sectionHint = "已在线联系人 ${uiState.networkStatus?.onlinePeerCount ?: 0u} 位，在线设备 ${uiState.networkStatus?.onlineDeviceCount ?: 0u} 台。",
                    uiState = uiState,
                )
            }
            composable(ReteTab.Transfers.route) {
                val threshold = uiState.networkStatus?.androidAutoAcceptMaxMb ?: 20uL
                EngineOverviewScreen(
                    sectionTitle = "传输中心（Session 8B 完善）",
                    sectionHint = "当前传输任务 ${uiState.transfers.size} 条，移动端自动接收上限 ${threshold}MB（超限仅收元数据卡片）。",
                    uiState = uiState,
                )
            }
            composable(ReteTab.Profile.route) {
                EngineOverviewScreen(
                    sectionTitle = "我的与设备配对（Session 8B 完善）",
                    sectionHint = "后续将在此接入扫码绑定电脑、指纹/人脸解锁与跨端剪贴板推送。",
                    uiState = uiState,
                )
            }
        }
    }
}

@Composable
private fun EnginePhasePill(phase: EnginePhase) {
    val (label, dotColor) = when (phase) {
        EnginePhase.Running -> "核心已就绪" to StatusOnline
        EnginePhase.Starting -> "启动中" to StatusAway
        EnginePhase.Error -> "异常" to StatusBusy
        EnginePhase.Stopped -> "已停止" to StatusMuted
    }
    Surface(
        shape = RoundedCornerShape(999.dp),
        color = MaterialTheme.colorScheme.surfaceVariant,
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(8.dp)
                    .clip(CircleShape)
                    .background(dotColor),
            )
            Spacer(modifier = Modifier.width(6.dp))
            Text(
                text = label,
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun EngineOverviewScreen(
    sectionTitle: String,
    sectionHint: String,
    uiState: ReteUiState,
) {
    val net = uiState.networkStatus
    val profile = uiState.profile
    val activeIp = net?.nics?.firstOrNull()?.ip ?: uiState.wifiHintIp ?: "未检测到活跃 IPv4"

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Card(
            modifier = Modifier.fillMaxWidth(),
            shape = RoundedCornerShape(12.dp),
            colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
            elevation = CardDefaults.cardElevation(defaultElevation = 0.dp),
        ) {
            Column(
                modifier = Modifier.padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    text = sectionTitle,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                )
                Text(
                    text = sectionHint,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                if (!uiState.errorMessage.isNullOrBlank()) {
                    Spacer(modifier = Modifier.height(4.dp))
                    Text(
                        text = "启动错误：${uiState.errorMessage}",
                        style = MaterialTheme.typography.bodySmall,
                        color = StatusBusy,
                    )
                }
            }
        }

        Card(
            modifier = Modifier.fillMaxWidth(),
            shape = RoundedCornerShape(12.dp),
            colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
            elevation = CardDefaults.cardElevation(defaultElevation = 0.dp),
        ) {
            Column(
                modifier = Modifier.padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text(
                    text = "Rete 核心引擎状态（UniFFI）",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                )
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                StatusRow("设备名称", profile?.deviceName ?: "—")
                StatusRow("账号 ID", shortId(profile?.userId), monospace = true)
                StatusRow("节点 DeviceID", shortId(profile?.deviceId), monospace = true)
                StatusRow("本机 IPv4", activeIp, monospace = true)
                StatusRow(
                    "QUIC / 发现端口",
                    if (net != null) "${net.quicPort} / ${net.discoveryPort}" else "—",
                    monospace = true,
                )
                StatusRow("在线联系人", "${net?.onlinePeerCount ?: 0u} 人")
                StatusRow(
                    "中继转发",
                    if (net?.relayEnabled == true) "已开启" else "默认关闭（移动省电）",
                )
                StatusRow(
                    "大文件自动下载",
                    "≤ ${net?.androidAutoAcceptMaxMb ?: 20uL} MB",
                )
                StatusRow("实时事件计数", "${uiState.eventCount}")
            }
        }
    }
}

@Composable
private fun StatusRow(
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
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(modifier = Modifier.width(12.dp))
        Text(
            text = value,
            style = MaterialTheme.typography.bodyMedium,
            fontFamily = if (monospace) FontFamily.Monospace else FontFamily.Default,
            fontWeight = FontWeight.Medium,
            color = MaterialTheme.colorScheme.onSurface,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

private fun shortId(id: String?): String {
    if (id.isNullOrBlank()) return "—"
    return if (id.length <= 16) id else "${id.take(8)}…${id.takeLast(6)}"
}
