package com.limes.android.ui.screens

import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.InsertDriveFile
import androidx.compose.material.icons.rounded.AddLink
import androidx.compose.material.icons.rounded.Block
import androidx.compose.material.icons.rounded.Campaign
import androidx.compose.material.icons.rounded.ChatBubbleOutline
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.FolderShared
import androidx.compose.material.icons.rounded.GroupAdd
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.NotificationsActive
import androidx.compose.material.icons.rounded.PeopleOutline
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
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
import com.limes.android.core.FileUriHelper
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.ffi.FfiBroadcastStatus
import com.limes.android.ffi.FfiPeerInfo
import com.limes.android.ffi.FfiPeerRoute
import com.limes.android.ui.components.AvatarBadge
import com.limes.android.ui.components.DeviceTypeBadge
import com.limes.android.ui.components.EmptyStateView
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.RouteChip
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.presenceLabel
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

const val DEFAULT_PEER_PORT = 47682

/**
 * Validates user-entered peer endpoint (`IPv4`, `IPv4:port`, or `[IPv6]:port`).
 * Pure JVM helper for unit testing.
 */
internal fun parseManualPeerEndpoint(raw: String, defaultPort: Int = DEFAULT_PEER_PORT): Result<Pair<String, UShort>> {
    val trimmed = raw.trim()
    if (trimmed.isEmpty()) {
        return Result.failure(IllegalArgumentException("请输入对方设备的 IP 地址"))
    }
    val ip: String
    val portStr: String
    if (trimmed.startsWith('[')) {
        val closeIdx = trimmed.indexOf(']')
        if (closeIdx <= 1) {
            return Result.failure(IllegalArgumentException("IPv6 地址格式不正确，示例：[fe80::1]:47682"))
        }
        ip = trimmed.substring(1, closeIdx).trim()
        val tail = trimmed.substring(closeIdx + 1).trim()
        portStr = when {
            tail.isEmpty() -> defaultPort.toString()
            tail.startsWith(':') -> tail.substring(1).trim()
            else -> return Result.failure(IllegalArgumentException("IPv6 端口格式不正确，示例：[fe80::1]:47682"))
        }
        if (!ip.contains(':') || ip.any { !(it.isDigit() || it in 'a'..'f' || it in 'A'..'F' || it == ':' || it == '.') }) {
            return Result.failure(IllegalArgumentException("IPv6 地址格式不正确"))
        }
    } else {
        val colonCount = trimmed.count { it == ':' }
        if (colonCount > 1) {
            return Result.failure(IllegalArgumentException("请输入有效的 IPv4 地址和端口（如 192.168.1.50:47682）"))
        }
        ip = trimmed.substringBefore(':').trim()
        portStr = if (colonCount == 1) trimmed.substringAfter(':').trim() else defaultPort.toString()
        if (!isValidIpv4(ip)) {
            return Result.failure(IllegalArgumentException("IPv4 地址格式不正确（如 192.168.1.50）"))
        }
    }
    val port = portStr.toIntOrNull()
    if (port == null || port !in 1..65535) {
        return Result.failure(IllegalArgumentException("端口号需在 1–65535 之间"))
    }
    return Result.success(ip to port.toUShort())
}

private fun isValidIpv4(ip: String): Boolean {
    val parts = ip.split('.')
    if (parts.size != 4) return false
    return parts.all { seg ->
        if (seg.isEmpty() || seg.length > 3 || !seg.all { it.isDigit() }) return false
        val num = seg.toIntOrNull() ?: return false
        num in 0..255 && !(seg.length > 1 && seg.startsWith('0'))
    }
}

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
    var showBroadcastSheet by remember { mutableStateOf(false) }
    var showCreateGroupSheet by remember { mutableStateOf(false) }
    var showRemarkDialogFor by remember { mutableStateOf<FfiPeerInfo?>(null) }
    var showNudgeDialogFor by remember { mutableStateOf<FfiPeerInfo?>(null) }
    var blockBusyUid by remember { mutableStateOf<String?>(null) }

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
        // Quick action bar: 1 primary group-create CTA + balanced secondary office actions
        Surface(color = MaterialTheme.colorScheme.surface) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    QuickActionTile(
                        icon = Icons.Rounded.GroupAdd,
                        label = "发起群聊",
                        emphasized = true,
                        onClick = { showCreateGroupSheet = true },
                        modifier = Modifier.weight(1f),
                    )
                    QuickActionTile(
                        icon = Icons.Rounded.Campaign,
                        label = "批量群发",
                        onClick = { showBroadcastSheet = true },
                        modifier = Modifier.weight(1f),
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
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
                    item(key = "hdr_online", contentType = "section_header") {
                        ContactSectionHeader("在线 · ${onlinePeers.size}")
                    }
                    items(onlinePeers, key = { "on_${it.userId}" }, contentType = { "contact_row" }) { peer ->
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
                    item(key = "hdr_offline", contentType = "section_header") {
                        ContactSectionHeader("离线 · ${offlinePeers.size}")
                    }
                    items(offlinePeers, key = { "off_${it.userId}" }, contentType = { "contact_row" }) { peer ->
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
                    item(key = "hdr_blocked", contentType = "section_header") {
                        ContactSectionHeader("已屏蔽 · ${blockedPeers.size}")
                    }
                    items(blockedPeers, key = { "blk_${it.userId}" }, contentType = { "contact_row" }) { peer ->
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
    selectedPeer?.let { stalePeer ->
        val peer = uiState.peers.firstOrNull { it.userId == stalePeer.userId } ?: stalePeer
        val peerRoutes = routesByUid[peer.userId].orEmpty()
        val displayName = peer.remark.ifBlank { peer.displayName }
        val isBlockBusy = blockBusyUid == peer.userId
        val busyTextColor = MaterialTheme.reteColors.statusBusyText

        ModalBottomSheet(
            onDismissRequest = { if (!isBlockBusy) selectedPeer = null },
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
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    AvatarBadge(
                        name = displayName,
                        seed = peer.userId,
                        size = 56.dp,
                        avatarHash = peer.avatarHash,
                        showPresenceDot = true,
                        isOnline = peer.isOnline,
                        presence = peer.presence,
                        badgeBorderColor = MaterialTheme.colorScheme.surface,
                    )
                    Spacer(modifier = Modifier.width(14.dp))
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(3.dp),
                    ) {
                        Text(
                            text = displayName,
                            style = MaterialTheme.typography.titleLarge,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = listOfNotNull(
                                presenceLabel(peer.isOnline, peer.presence),
                                peer.department.takeIf { it.isNotBlank() },
                            ).joinToString(" · "),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        if (peer.statusText.isNotBlank()) {
                            Text(
                                text = peer.statusText,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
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
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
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
                                            modifier = Modifier.weight(1f, fill = false),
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
                        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 10.dp),
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(Icons.Rounded.ChatBubbleOutline, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(modifier = Modifier.width(6.dp))
                        Text("发消息", maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    OutlinedButton(
                        onClick = {
                            selectedPeer = null
                            showNudgeDialogFor = peer
                        },
                        enabled = peer.isOnline && !peer.isBlocked,
                        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 10.dp),
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(Icons.Rounded.NotificationsActive, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(modifier = Modifier.width(6.dp))
                        Text("震动呼唤", maxLines = 1, overflow = TextOverflow.Ellipsis)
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
                        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 10.dp),
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(Icons.Rounded.Edit, contentDescription = null, modifier = Modifier.size(17.dp))
                        Spacer(modifier = Modifier.width(6.dp))
                        Text("修改备注", maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    OutlinedButton(
                        enabled = !isBlockBusy,
                        onClick = {
                            val nextBlocked = !peer.isBlocked
                            blockBusyUid = peer.userId
                            scope.launch {
                                ReteEngineHolder.setPeerBlocked(peer.userId, nextBlocked)
                                    .onSuccess {
                                        selectedPeer = null
                                        Toast.makeText(
                                            context,
                                            if (nextBlocked) "已屏蔽该同事" else "已解除屏蔽",
                                            Toast.LENGTH_SHORT,
                                        ).show()
                                    }
                                    .onFailure { err ->
                                        Toast.makeText(
                                            context,
                                            ErrorHumanizer.humanize(err, "操作失败，请重试"),
                                            Toast.LENGTH_SHORT,
                                        ).show()
                                    }
                                blockBusyUid = null
                            }
                        },
                        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 10.dp),
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Block,
                            contentDescription = null,
                            tint = if (peer.isBlocked) MaterialTheme.colorScheme.primary else busyTextColor,
                            modifier = Modifier.size(17.dp),
                        )
                        Spacer(modifier = Modifier.width(6.dp))
                        Text(
                            text = if (peer.isBlocked) "解除屏蔽" else "屏蔽",
                            color = if (peer.isBlocked) MaterialTheme.colorScheme.primary else busyTextColor,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
    }

    if (showManualConnect) {
        ManualConnectDialog(
            onDismiss = { showManualConnect = false },
            onConnectSuccess = { msg ->
                showManualConnect = false
                Toast.makeText(context, msg, Toast.LENGTH_SHORT).show()
            },
        )
    }

    if (showTeamPasscode) {
        TeamPasscodeDialog(
            current = uiState.networkStatus?.networkId.orEmpty(),
            onDismiss = { showTeamPasscode = false },
            onSaved = { code ->
                showTeamPasscode = false
                Toast.makeText(
                    context,
                    if (code.isBlank()) "已恢复默认局域网互通" else "已更新团队暗号",
                    Toast.LENGTH_SHORT,
                ).show()
            },
        )
    }

    if (showBroadcastSheet) {
        BroadcastBottomSheet(
            colleagues = colleagues.filter { !it.isBlocked },
            onDismiss = { showBroadcastSheet = false },
        )
    }

    if (showCreateGroupSheet) {
        CreateGroupBottomSheet(
            colleagues = colleagues.filter { !it.isBlocked },
            onDismiss = { showCreateGroupSheet = false },
            onCreatedOpenChat = { convId, title ->
                showCreateGroupSheet = false
                onOpenChat(convId, title)
            },
        )
    }

    showRemarkDialogFor?.let { peer ->
        RemarkEditDialog(
            peer = peer,
            onDismiss = { showRemarkDialogFor = null },
            onSaved = {
                showRemarkDialogFor = null
                Toast.makeText(context, "备注已更新", Toast.LENGTH_SHORT).show()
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
                            Toast.makeText(
                                context,
                                ErrorHumanizer.humanize(err, "呼唤发送失败，请重试"),
                                Toast.LENGTH_SHORT,
                            ).show()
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
    emphasized: Boolean = false,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Surface(
        modifier = modifier
            .heightIn(min = 40.dp)
            .clickable(onClick = onClick),
        shape = RoundedCornerShape(10.dp),
        color = if (emphasized) {
            MaterialTheme.colorScheme.primaryContainer
        } else {
            MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.72f)
        },
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 6.dp, vertical = 10.dp),
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = if (emphasized) MaterialTheme.reteColors.brandText else MaterialTheme.colorScheme.primary,
                modifier = Modifier.size(16.dp),
            )
            Spacer(modifier = Modifier.width(4.dp))
            Text(
                text = label,
                style = MaterialTheme.typography.labelMedium,
                fontWeight = if (emphasized) FontWeight.SemiBold else FontWeight.Medium,
                color = if (emphasized) MaterialTheme.reteColors.brandText else MaterialTheme.colorScheme.onSurface,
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
                avatarHash = peer.avatarHash,
                showPresenceDot = true,
                isOnline = peer.isOnline,
                presence = peer.presence,
                badgeBorderColor = MaterialTheme.colorScheme.surface,
            )
            Spacer(modifier = Modifier.width(12.dp))
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        text = name,
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.Medium,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    if (peer.isOnline) {
                        RouteChip(routeKind = peer.routeKind)
                    }
                }
                val subtitle = peer.statusText.ifBlank {
                    peer.department.ifBlank {
                        if (peer.isOnline) {
                            peer.routeLabel
                        } else {
                            presenceLabel(false, peer.presence)
                        }
                    }
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    if (primaryDevice != null) {
                        DeviceTypeBadge(primaryDevice)
                        Text(
                            text = "·",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Text(
                        text = subtitle,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                }
            }
        }
    }
}

@Composable
private fun ManualConnectDialog(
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
private fun TeamPasscodeDialog(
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
private fun RemarkEditDialog(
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
private fun BroadcastBottomSheet(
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

    val filtered = remember(colleagues, searchQuery) {
        val q = searchQuery.trim().lowercase()
        if (q.isEmpty()) colleagues else {
            colleagues.filter {
                it.displayName.lowercase().contains(q) ||
                    it.remark.lowercase().contains(q) ||
                    it.department.lowercase().contains(q)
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

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                OutlinedTextField(
                    value = searchQuery,
                    onValueChange = { searchQuery = it },
                    placeholder = { Text("搜索同事姓名或部门") },
                    leadingIcon = { Icon(Icons.Rounded.Search, contentDescription = null, modifier = Modifier.size(18.dp)) },
                    trailingIcon = {
                        if (searchQuery.isNotEmpty()) {
                            IconButton(onClick = { searchQuery = "" }) {
                                Icon(Icons.Rounded.Close, contentDescription = "清除", modifier = Modifier.size(16.dp))
                            }
                        }
                    },
                    singleLine = true,
                    modifier = Modifier.weight(1f),
                )
                TextButton(
                    enabled = !sending,
                    onClick = {
                        selectedUserIds = colleagues.filter { it.isOnline }.map { it.userId }.toSet()
                    },
                ) { Text("全选在线") }
                if (selectedUserIds.isNotEmpty()) {
                    TextButton(enabled = !sending, onClick = { selectedUserIds = emptySet() }) {
                        Text("清空")
                    }
                }
            }

            if (filtered.isEmpty()) {
                Text(
                    text = "暂无可选同事",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(vertical = 12.dp),
                )
            } else {
                LazyColumn(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = 260.dp),
                ) {
                    items(filtered, key = { it.userId }) { peer ->
                        val checked = peer.userId in selectedUserIds
                        val name = peer.remark.ifBlank { peer.displayName }
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable(enabled = !sending) {
                                    selectedUserIds = if (checked) {
                                        selectedUserIds - peer.userId
                                    } else {
                                        selectedUserIds + peer.userId
                                    }
                                }
                                .padding(vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Checkbox(
                                checked = checked,
                                onCheckedChange = { isChecked ->
                                    selectedUserIds = if (isChecked) {
                                        selectedUserIds + peer.userId
                                    } else {
                                        selectedUserIds - peer.userId
                                    }
                                },
                                enabled = !sending,
                            )
                            AvatarBadge(
                                name = name,
                                seed = peer.userId,
                                size = 34.dp,
                                avatarHash = peer.avatarHash,
                                showPresenceDot = true,
                                isOnline = peer.isOnline,
                                presence = peer.presence,
                                badgeBorderColor = MaterialTheme.colorScheme.surface,
                            )
                            Spacer(modifier = Modifier.width(10.dp))
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = name,
                                    style = MaterialTheme.typography.bodyMedium,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    text = listOfNotNull(
                                        presenceLabel(peer.isOnline, peer.presence),
                                        peer.department.takeIf { it.isNotBlank() },
                                    ).joinToString(" · "),
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    maxLines = 1,
                                )
                            }
                        }
                    }
                }
            }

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
private fun CreateGroupBottomSheet(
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

    val filtered = remember(colleagues, searchQuery) {
        val q = searchQuery.trim().lowercase()
        if (q.isEmpty()) colleagues else {
            colleagues.filter {
                it.displayName.lowercase().contains(q) ||
                    it.remark.lowercase().contains(q) ||
                    it.department.lowercase().contains(q)
            }
        }
    }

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

            OutlinedTextField(
                value = searchQuery,
                onValueChange = { searchQuery = it },
                enabled = !creating,
                placeholder = { Text("搜索要邀请的同事") },
                leadingIcon = { Icon(Icons.Rounded.Search, contentDescription = null, modifier = Modifier.size(18.dp)) },
                trailingIcon = {
                    if (searchQuery.isNotEmpty()) {
                        IconButton(onClick = { searchQuery = "" }) {
                            Icon(Icons.Rounded.Close, contentDescription = "清除", modifier = Modifier.size(16.dp))
                        }
                    }
                },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )

            if (filtered.isEmpty()) {
                Text(
                    text = if (colleagues.isEmpty()) "暂无可邀请的同事，可先创建群聊后随时拉人。" else "未找到匹配同事",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(vertical = 12.dp),
                )
            } else {
                LazyColumn(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = 260.dp),
                ) {
                    items(filtered, key = { it.userId }) { peer ->
                        val checked = peer.userId in selectedUserIds
                        val name = peer.remark.ifBlank { peer.displayName }
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable(enabled = !creating) {
                                    selectedUserIds = if (checked) {
                                        selectedUserIds - peer.userId
                                    } else {
                                        selectedUserIds + peer.userId
                                    }
                                }
                                .padding(vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Checkbox(
                                checked = checked,
                                onCheckedChange = { isChecked ->
                                    selectedUserIds = if (isChecked) {
                                        selectedUserIds + peer.userId
                                    } else {
                                        selectedUserIds - peer.userId
                                    }
                                },
                                enabled = !creating,
                            )
                            AvatarBadge(
                                name = name,
                                seed = peer.userId,
                                size = 34.dp,
                                avatarHash = peer.avatarHash,
                                showPresenceDot = true,
                                isOnline = peer.isOnline,
                                presence = peer.presence,
                                badgeBorderColor = MaterialTheme.colorScheme.surface,
                            )
                            Spacer(modifier = Modifier.width(10.dp))
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = name,
                                    style = MaterialTheme.typography.bodyMedium,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    text = listOfNotNull(
                                        presenceLabel(peer.isOnline, peer.presence),
                                        peer.department.takeIf { it.isNotBlank() },
                                    ).joinToString(" · "),
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    maxLines = 1,
                                )
                            }
                        }
                    }
                }
            }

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
