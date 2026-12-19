package com.limes.android.ui.screens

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
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AddLink
import androidx.compose.material.icons.rounded.Block
import androidx.compose.material.icons.rounded.ChatBubbleOutline
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.FolderShared
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.NotificationsActive
import androidx.compose.material.icons.rounded.PeopleOutline
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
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
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.ffi.FfiPeerInfo
import com.limes.android.ffi.FfiPeerRoute
import com.limes.android.ui.components.AvatarBadge
import com.limes.android.ui.components.DeviceTypeBadge
import com.limes.android.ui.components.EmptyStateView
import com.limes.android.ui.components.RouteChip
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.presenceLabel
import com.limes.android.ui.theme.StatusBusy
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.launch

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ContactsTabScreen(
    uiState: ReteUiState,
    onOpenChat: (convId: String, title: String) -> Unit,
    onOpenSharedCabinets: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var selectedPeer by remember { mutableStateOf<FfiPeerInfo?>(null) }
    var showManualConnect by remember { mutableStateOf(false) }
    var showTeamPasscode by remember { mutableStateOf(false) }
    var showRemarkDialogFor by remember { mutableStateOf<FfiPeerInfo?>(null) }
    var showNudgeDialogFor by remember { mutableStateOf<FfiPeerInfo?>(null) }

    val colleagues = remember(uiState.peers) {
        uiState.peers
            .filter { !it.isSelf }
            .sortedWith(
                compareBy<FfiPeerInfo> { it.isBlocked }
                    .thenByDescending { it.isOnline }
                    .thenBy { (it.remark.ifBlank { it.displayName }).lowercase() },
            )
    }
    val onlinePeers = remember(colleagues) { colleagues.filter { it.isOnline && !it.isBlocked } }
    val offlinePeers = remember(colleagues) { colleagues.filter { !it.isOnline && !it.isBlocked } }
    val blockedPeers = remember(colleagues) { colleagues.filter { it.isBlocked } }

    val routesByUid = remember(uiState.peerRoutes) {
        uiState.peerRoutes.groupBy { it.userId }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background),
    ) {
        // Quick action bar: Manual IP, Team Passphrase, Shared Cabinet
        Surface(color = MaterialTheme.colorScheme.surface) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                QuickActionTile(
                    icon = Icons.Rounded.AddLink,
                    label = "手动连接",
                    onClick = { showManualConnect = true },
                    modifier = Modifier.weight(1f),
                )
                QuickActionTile(
                    icon = Icons.Rounded.Key,
                    label = "团队暗号",
                    onClick = { showTeamPasscode = true },
                    modifier = Modifier.weight(1f),
                )
                QuickActionTile(
                    icon = Icons.Rounded.FolderShared,
                    label = "共享柜",
                    onClick = onOpenSharedCabinets,
                    modifier = Modifier.weight(1f),
                )
            }
        }
        HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)

        if (colleagues.isEmpty()) {
            EmptyStateView(
                icon = Icons.Rounded.PeopleOutline,
                title = "暂未发现其他同事",
                subtitle = "请确认手机与办公电脑处于同一局域网，或点击上方「手动连接」输入 IP:端口。",
            )
        } else {
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(bottom = 24.dp),
            ) {
                if (onlinePeers.isNotEmpty()) {
                    item(key = "hdr_online") {
                        ContactSectionHeader("在线 · ${onlinePeers.size}")
                    }
                    items(onlinePeers, key = { "on_${it.userId}" }) { peer ->
                        ContactRow(
                            peer = peer,
                            routes = routesByUid[peer.userId].orEmpty(),
                            onClick = { selectedPeer = peer },
                        )
                        HorizontalDivider(
                            color = MaterialTheme.reteColors.subtleDivider,
                            thickness = 0.5.dp,
                            modifier = Modifier.padding(start = 72.dp),
                        )
                    }
                }
                if (offlinePeers.isNotEmpty()) {
                    item(key = "hdr_offline") {
                        ContactSectionHeader("离线 · ${offlinePeers.size}")
                    }
                    items(offlinePeers, key = { "off_${it.userId}" }) { peer ->
                        ContactRow(
                            peer = peer,
                            routes = emptyList(),
                            onClick = { selectedPeer = peer },
                        )
                        HorizontalDivider(
                            color = MaterialTheme.reteColors.subtleDivider,
                            thickness = 0.5.dp,
                            modifier = Modifier.padding(start = 72.dp),
                        )
                    }
                }
                if (blockedPeers.isNotEmpty()) {
                    item(key = "hdr_blocked") {
                        ContactSectionHeader("已屏蔽 · ${blockedPeers.size}")
                    }
                    items(blockedPeers, key = { "blk_${it.userId}" }) { peer ->
                        ContactRow(
                            peer = peer,
                            routes = emptyList(),
                            onClick = { selectedPeer = peer },
                        )
                        HorizontalDivider(
                            color = MaterialTheme.reteColors.subtleDivider,
                            thickness = 0.5.dp,
                            modifier = Modifier.padding(start = 72.dp),
                        )
                    }
                }
            }
        }
    }

    // Contact detail BottomSheet
    selectedPeer?.let { peer ->
        val peerRoutes = routesByUid[peer.userId].orEmpty()
        val displayName = peer.remark.ifBlank { peer.displayName }
        ModalBottomSheet(
            onDismissRequest = { selectedPeer = null },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            containerColor = MaterialTheme.colorScheme.surface,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 28.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    AvatarBadge(
                        name = displayName,
                        seed = peer.userId,
                        size = 56.dp,
                        showPresenceDot = true,
                        isOnline = peer.isOnline,
                        presence = peer.presence,
                    )
                    Spacer(modifier = Modifier.width(14.dp))
                    Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
                        Text(displayName, style = MaterialTheme.typography.titleLarge)
                        Text(
                            text = listOfNotNull(
                                presenceLabel(peer.isOnline, peer.presence),
                                peer.department.takeIf { it.isNotBlank() },
                            ).joinToString(" · "),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        if (peer.statusText.isNotBlank()) {
                            Text(
                                text = peer.statusText,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }

                if (peer.offlineNotice.isNotBlank() && !peer.isOnline) {
                    Surface(
                        shape = RoundedCornerShape(10.dp),
                        color = MaterialTheme.reteColors.bannerBg,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text(
                            text = "离线留言：${peer.offlineNotice}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.reteColors.bannerFg,
                            modifier = Modifier.padding(12.dp),
                        )
                    }
                }

                // Device & IP path section
                SectionCard {
                    Column(
                        modifier = Modifier.padding(14.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text("连接与设备", style = MaterialTheme.typography.titleSmall)
                        if (peerRoutes.isEmpty()) {
                            Text(
                                text = "当前不在线，消息将在对方上线后自动送达。",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        } else {
                            peerRoutes.forEach { rt ->
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Row(
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                                        modifier = Modifier.weight(1f),
                                    ) {
                                        DeviceTypeBadge(rt.deviceType)
                                        Text(
                                            text = rt.deviceName,
                                            style = MaterialTheme.typography.bodySmall,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    }
                                    RouteChip(routeKind = rt.routeKind, label = rt.routeLabel)
                                }
                            }
                        }
                    }
                }

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Button(
                        onClick = {
                            selectedPeer = null
                            onOpenChat("dm:${peer.userId}", displayName)
                        },
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(Icons.Rounded.ChatBubbleOutline, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(modifier = Modifier.width(6.dp))
                        Text("发消息")
                    }
                    OutlinedButton(
                        onClick = {
                            selectedPeer = null
                            showNudgeDialogFor = peer
                        },
                        enabled = peer.isOnline && !peer.isBlocked,
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(Icons.Rounded.NotificationsActive, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(modifier = Modifier.width(6.dp))
                        Text("震动呼唤")
                    }
                }

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    OutlinedButton(
                        onClick = {
                            selectedPeer = null
                            showRemarkDialogFor = peer
                        },
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(Icons.Rounded.Edit, contentDescription = null, modifier = Modifier.size(17.dp))
                        Spacer(modifier = Modifier.width(6.dp))
                        Text("修改备注")
                    }
                    OutlinedButton(
                        onClick = {
                            val nextBlocked = !peer.isBlocked
                            selectedPeer = null
                            scope.launch {
                                ReteEngineHolder.setPeerBlocked(peer.userId, nextBlocked)
                                    .onSuccess {
                                        Toast.makeText(
                                            context,
                                            if (nextBlocked) "已屏蔽该同事" else "已解除屏蔽",
                                            Toast.LENGTH_SHORT,
                                        ).show()
                                    }
                                    .onFailure { err ->
                                        Toast.makeText(context, err.message ?: "操作失败", Toast.LENGTH_SHORT).show()
                                    }
                            }
                        },
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Block,
                            contentDescription = null,
                            tint = if (peer.isBlocked) MaterialTheme.colorScheme.primary else StatusBusy,
                            modifier = Modifier.size(17.dp),
                        )
                        Spacer(modifier = Modifier.width(6.dp))
                        Text(
                            text = if (peer.isBlocked) "解除屏蔽" else "屏蔽",
                            color = if (peer.isBlocked) MaterialTheme.colorScheme.primary else StatusBusy,
                        )
                    }
                }
            }
        }
    }

    if (showManualConnect) {
        ManualConnectDialog(
            onDismiss = { showManualConnect = false },
            onConnect = { ip, port ->
                scope.launch {
                    ReteEngineHolder.addManualPeer(ip, port)
                        .onSuccess { rt ->
                            showManualConnect = false
                            Toast.makeText(context, "已连接 ${rt.displayName}（${rt.routeLabel}）", Toast.LENGTH_SHORT).show()
                        }
                        .onFailure { err ->
                            Toast.makeText(context, err.message ?: "连接失败", Toast.LENGTH_LONG).show()
                        }
                }
            },
        )
    }

    if (showTeamPasscode) {
        TeamPasscodeDialog(
            current = uiState.networkStatus?.networkId.orEmpty(),
            onDismiss = { showTeamPasscode = false },
            onSave = { code ->
                scope.launch {
                    ReteEngineHolder.setNetworkId(code)
                        .onSuccess {
                            showTeamPasscode = false
                            Toast.makeText(
                                context,
                                if (code.isBlank()) "已恢复默认局域网互通" else "已更新团队暗号",
                                Toast.LENGTH_SHORT,
                            ).show()
                        }
                        .onFailure { err ->
                            Toast.makeText(context, err.message ?: "保存失败", Toast.LENGTH_SHORT).show()
                        }
                }
            },
        )
    }

    showRemarkDialogFor?.let { peer ->
        var text by remember(peer) { mutableStateOf(peer.remark) }
        AlertDialog(
            onDismissRequest = { showRemarkDialogFor = null },
            title = { Text("修改备注") },
            text = {
                OutlinedTextField(
                    value = text,
                    onValueChange = { text = it.take(32) },
                    label = { Text("备注名（仅本地可见）") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    scope.launch {
                        ReteEngineHolder.setPeerRemark(peer.userId, text)
                            .onSuccess {
                                showRemarkDialogFor = null
                                Toast.makeText(context, "备注已更新", Toast.LENGTH_SHORT).show()
                            }
                            .onFailure { err ->
                                Toast.makeText(context, err.message ?: "更新失败", Toast.LENGTH_SHORT).show()
                            }
                    }
                }) { Text("保存") }
            },
            dismissButton = {
                TextButton(onClick = { showRemarkDialogFor = null }) { Text("取消") }
            },
        )
    }

    showNudgeDialogFor?.let { peer ->
        NudgeSendDialog(
            targetName = peer.remark.ifBlank { peer.displayName },
            onDismiss = { showNudgeDialogFor = null },
            onSend = { message ->
                showNudgeDialogFor = null
                scope.launch {
                    ReteEngineHolder.sendNudge(peer.userId, "dm:${peer.userId}", message)
                        .onSuccess { ack ->
                            val tip = when (ack.status) {
                                "delivered" -> "已发送震动呼唤"
                                "silenced_by_presence" -> "已送达（对方忙碌/勿扰，已静默提醒）"
                                "rate_limited" -> "呼唤太频繁，请 ${ack.retryAfterSecs} 秒后再试"
                                "disabled" -> "对方已关闭震动呼唤"
                                else -> "呼唤未送达"
                            }
                            Toast.makeText(context, tip, Toast.LENGTH_SHORT).show()
                        }
                        .onFailure { err ->
                            Toast.makeText(context, err.message ?: "发送失败", Toast.LENGTH_SHORT).show()
                        }
                }
            },
        )
    }
}

@Composable
private fun QuickActionTile(
    icon: ImageVector,
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Surface(
        modifier = modifier.clickable(onClick = onClick),
        shape = RoundedCornerShape(10.dp),
        color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.72f),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 10.dp),
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.primary,
                modifier = Modifier.size(18.dp),
            )
            Spacer(modifier = Modifier.width(6.dp))
            Text(
                text = label,
                style = MaterialTheme.typography.labelLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun ContactSectionHeader(title: String) {
    Text(
        text = title,
        style = MaterialTheme.typography.labelMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 8.dp),
    )
}

@Composable
private fun ContactRow(
    peer: FfiPeerInfo,
    routes: List<FfiPeerRoute>,
    onClick: () -> Unit,
) {
    val name = peer.remark.ifBlank { peer.displayName }
    val primaryDevice = routes.firstOrNull()?.deviceType
    Surface(
        color = MaterialTheme.colorScheme.surface,
        modifier = Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            AvatarBadge(
                name = name,
                seed = peer.userId,
                size = 44.dp,
                showPresenceDot = true,
                isOnline = peer.isOnline,
                presence = peer.presence,
            )
            Spacer(modifier = Modifier.width(12.dp))
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text(
                        text = name,
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.Medium,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    if (primaryDevice != null) {
                        DeviceTypeBadge(primaryDevice)
                    }
                    if (peer.isOnline) {
                        RouteChip(routeKind = peer.routeKind)
                    }
                }
                val subtitle = peer.statusText.ifBlank {
                    peer.department.ifBlank {
                        if (peer.isOnline) peer.routeLabel else presenceLabel(false, peer.presence)
                    }
                }
                Text(
                    text = subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun ManualConnectDialog(
    onDismiss: () -> Unit,
    onConnect: (ip: String, port: UShort) -> Unit,
) {
    var input by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("手动连接同事") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = "适用于跨网段或禁用广播的办公网络，输入对方 IP 与端口（默认 47682）。",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                OutlinedTextField(
                    value = input,
                    onValueChange = {
                        input = it
                        error = null
                    },
                    placeholder = { Text("例如 192.168.1.50:47682", fontFamily = FontFamily.Monospace) },
                    isError = error != null,
                    supportingText = error?.let { msg -> { Text(msg) } },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            TextButton(onClick = {
                val trimmed = input.trim()
                val ip = trimmed.substringBefore(':').trim()
                val portStr = if (':' in trimmed) trimmed.substringAfter(':').trim() else "47682"
                val port = portStr.toIntOrNull()
                if (ip.isBlank() || port == null || port !in 1..65535) {
                    error = "请输入有效的 IPv4 地址和端口（1-65535）"
                } else {
                    onConnect(ip, port.toUShort())
                }
            }) { Text("连接") }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("取消") }
        },
    )
}

@Composable
private fun TeamPasscodeDialog(
    current: String,
    onDismiss: () -> Unit,
    onSave: (String) -> Unit,
) {
    var passcode by remember(current) { mutableStateOf(current) }
    AlertDialog(
        onDismissRequest = onDismiss,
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
                    onValueChange = { passcode = it.take(64) },
                    label = { Text("团队暗号（可留空）") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            TextButton(onClick = { onSave(passcode.trim()) }) { Text("保存") }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("取消") }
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
        title = { Text("震动呼唤 · $targetName") },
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
                    label = { Text("呼唤内容（最多 200 字）") },
                    maxLines = 4,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            TextButton(onClick = { onSend(message.trim().ifBlank { "呼唤了你" }) }) {
                Text("发送呼唤")
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("取消") }
        },
    )
}
