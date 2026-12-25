package com.limes.android.ui.screens

import android.widget.Toast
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
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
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
import androidx.compose.material.icons.rounded.PersonRemove
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.SearchOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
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
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.ImageViewerDialog
import com.limes.android.ui.components.RouteChip
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.filterColleaguesByQuery
import com.limes.android.ui.components.presenceLabel
import com.limes.android.ui.screens.contacts.BroadcastBottomSheet
import com.limes.android.ui.screens.contacts.CreateGroupBottomSheet
import com.limes.android.ui.screens.contacts.ManualConnectDialog
import com.limes.android.ui.screens.contacts.NudgeSendDialog
import com.limes.android.ui.screens.contacts.RemarkEditDialog
import com.limes.android.ui.screens.contacts.TeamPasscodeDialog
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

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

    var searchQuery by rememberSaveable { mutableStateOf("") }
    var selectedPeer by remember { mutableStateOf<FfiPeerInfo?>(null) }
    var avatarPreview by remember { mutableStateOf<Pair<String, String>?>(null) }
    var showManualConnect by remember { mutableStateOf(false) }
    var showTeamPasscode by remember { mutableStateOf(false) }
    var showBroadcastSheet by remember { mutableStateOf(false) }
    var showCreateGroupSheet by remember { mutableStateOf(false) }
    var showRemarkDialogFor by remember { mutableStateOf<FfiPeerInfo?>(null) }
    var showNudgeDialogFor by remember { mutableStateOf<FfiPeerInfo?>(null) }
    var showRemoveConfirmFor by remember { mutableStateOf<FfiPeerInfo?>(null) }
    var blockBusyUid by remember { mutableStateOf<String?>(null) }
    var removingContact by remember { mutableStateOf(false) }

    val colleagues = remember(uiState.peers) {
        uiState.peers
            .filter { !it.isSelf }
            .sortedWith(
                compareBy<FfiPeerInfo> { it.isBlocked }
                    .thenByDescending { it.isOnline }
                    .thenBy { (it.remark.ifBlank { it.displayName }).lowercase() },
            )
    }
    val filteredColleagues = remember(colleagues, searchQuery) {
        filterColleaguesByQuery(colleagues, searchQuery)
    }
    val onlinePeers = remember(filteredColleagues) { filteredColleagues.filter { it.isOnline && !it.isBlocked } }
    val offlinePeers = remember(filteredColleagues) { filteredColleagues.filter { !it.isOnline && !it.isBlocked } }
    val blockedPeers = remember(filteredColleagues) { filteredColleagues.filter { it.isBlocked } }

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
                OutlinedTextField(
                    value = searchQuery,
                    onValueChange = { searchQuery = it },
                    placeholder = {
                        Text(
                            text = "搜索姓名、备注或部门",
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    },
                    leadingIcon = {
                        Icon(
                            imageVector = Icons.Rounded.Search,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(20.dp),
                        )
                    },
                    trailingIcon = {
                        if (searchQuery.isNotEmpty()) {
                            IconButton(onClick = { searchQuery = "" }) {
                                Icon(
                                    imageVector = Icons.Rounded.Close,
                                    contentDescription = "清除搜索",
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                        }
                    },
                    singleLine = true,
                    shape = RoundedCornerShape(12.dp),
                    colors = OutlinedTextFieldDefaults.colors(
                        focusedBorderColor = MaterialTheme.colorScheme.primary,
                        unfocusedBorderColor = MaterialTheme.colorScheme.outlineVariant,
                        focusedContainerColor = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.5f),
                        unfocusedContainerColor = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.65f),
                    ),
                    modifier = Modifier.fillMaxWidth(),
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
        } else if (filteredColleagues.isEmpty()) {
            EmptyStateView(
                icon = Icons.Rounded.SearchOff,
                title = "未找到匹配同事",
                subtitle = "没有符合「${searchQuery.trim()}」的同事，请更换关键词重试。",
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
                    val avatarHash = peer.avatarHash?.trim()?.takeIf { it.isNotEmpty() }
                    val avatarMod = if (avatarHash != null) {
                        Modifier
                            .clip(CircleShape)
                            .clickable {
                                scope.launch {
                                    val resolved = ReteEngineHolder.resolveCasFilePath(avatarHash)
                                    val exists = resolved != null && withContext(Dispatchers.IO) {
                                        File(resolved).isFile
                                    }
                                    if (resolved != null && exists) {
                                        avatarPreview = resolved to "$displayName 的头像"
                                    } else {
                                        Toast.makeText(context, "头像原图暂不可用", Toast.LENGTH_SHORT).show()
                                    }
                                }
                            }
                    } else {
                        Modifier
                    }
                    AvatarBadge(
                        name = displayName,
                        seed = peer.userId,
                        size = 56.dp,
                        avatarHash = peer.avatarHash,
                        showPresenceDot = true,
                        isOnline = peer.isOnline,
                        presence = peer.presence,
                        badgeBorderColor = MaterialTheme.colorScheme.surface,
                        modifier = avatarMod,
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
                        if (peer.remark.isNotBlank() && peer.remark != peer.displayName) {
                            Text(
                                text = "昵称：${peer.displayName}",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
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

                OutlinedButton(
                    enabled = !isBlockBusy && !removingContact,
                    onClick = {
                        selectedPeer = null
                        showRemoveConfirmFor = peer
                    },
                    border = BorderStroke(0.5.dp, busyTextColor.copy(alpha = 0.55f)),
                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 10.dp),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.PersonRemove,
                        contentDescription = null,
                        tint = busyTextColor,
                        modifier = Modifier.size(17.dp),
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(
                        text = "移除联系人",
                        color = busyTextColor,
                        maxLines = 1,
                    )
                }
            }
        }
    }

    avatarPreview?.let { (path, title) ->
        ImageViewerDialog(
            filePath = path,
            title = title,
            onDismiss = { avatarPreview = null },
        )
    }

    showRemoveConfirmFor?.let { peer ->
        val displayName = peer.remark.ifBlank { peer.displayName }
        var purgeHistory by remember(peer.userId) { mutableStateOf(false) }
        val errorColor = MaterialTheme.colorScheme.error

        AlertDialog(
            onDismissRequest = { if (!removingContact) showRemoveConfirmFor = null },
            title = { Text("移除联系人") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(
                        text = "确定要将「$displayName」从通讯录中移除吗？移除后可重新通过局域网发现或手动连接。",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(8.dp))
                            .clickable(enabled = !removingContact) { purgeHistory = !purgeHistory }
                            .padding(vertical = 2.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Checkbox(
                            checked = purgeHistory,
                            onCheckedChange = { purgeHistory = it },
                            enabled = !removingContact,
                        )
                        Text(
                            text = "同时清空本地聊天记录",
                            style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                }
            },
            confirmButton = {
                Button(
                    enabled = !removingContact,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = errorColor,
                        contentColor = MaterialTheme.colorScheme.onError,
                    ),
                    onClick = {
                        removingContact = true
                        scope.launch {
                            ReteEngineHolder.removeContact(peer.userId, purgeHistory)
                                .onSuccess {
                                    showRemoveConfirmFor = null
                                    Toast.makeText(
                                        context,
                                        if (purgeHistory) "已移除联系人并清空记录" else "已移除联系人",
                                        Toast.LENGTH_SHORT,
                                    ).show()
                                }
                                .onFailure { err ->
                                    Toast.makeText(
                                        context,
                                        ErrorHumanizer.humanize(err, "移除联系人失败，请重试"),
                                        Toast.LENGTH_SHORT,
                                    ).show()
                                }
                            removingContact = false
                        }
                    },
                ) {
                    if (removingContact) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(15.dp),
                            strokeWidth = 2.dp,
                            color = MaterialTheme.colorScheme.onError,
                        )
                        Spacer(modifier = Modifier.width(6.dp))
                        Text("移除中…")
                    } else {
                        Text("移除")
                    }
                }
            },
            dismissButton = {
                TextButton(
                    enabled = !removingContact,
                    onClick = { showRemoveConfirmFor = null },
                ) {
                    Text("取消")
                }
            },
        )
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
