package com.limes.android.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ChatBubbleOutline
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.PushPin
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.ffi.FfiConversation
import com.limes.android.ffi.FfiConversationType
import com.limes.android.ffi.FfiMessage
import com.limes.android.ffi.FfiPeerInfo
import com.limes.android.ffi.FfiPresenceStatus
import com.limes.android.ffi.FfiRouteKind
import com.limes.android.ui.components.AvatarBadge
import com.limes.android.ui.components.EmptyStateView
import com.limes.android.ui.components.RouteChip
import com.limes.android.ui.components.UnreadBadge
import com.limes.android.ui.components.formatShortTime
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.delay

const val SELF_CONV_ID = "self"

@Composable
fun MessagesTabScreen(
    uiState: ReteUiState,
    onOpenChat: (convId: String, title: String) -> Unit,
) {
    var searchQuery by remember { mutableStateOf("") }
    var searchResults by remember { mutableStateOf<List<FfiMessage>>(emptyList()) }
    var isSearching by remember { mutableStateOf(false) }
    var completedQuery by remember { mutableStateOf("") }
    val peersById = remember(uiState.peers) { uiState.peers.associateBy { it.userId } }

    LaunchedEffect(searchQuery) {
        val q = searchQuery.trim()
        if (q.isEmpty()) {
            searchResults = emptyList()
            completedQuery = ""
            isSearching = false
            return@LaunchedEffect
        }
        isSearching = true
        delay(180)
        val found = ReteEngineHolder.searchMessages(q)
        searchResults = found
        completedQuery = q
        isSearching = false
    }

    val selfConv = remember(uiState.conversations) {
        uiState.conversations.firstOrNull { it.convId == SELF_CONV_ID }
            ?: FfiConversation(
                convId = SELF_CONV_ID,
                convType = FfiConversationType.SELF_CHAT,
                title = "我的设备（文件传输助手）",
                isPinned = true,
                isMuted = false,
                unreadCount = 0L,
                lastMsgId = null,
                lastMsgPreview = "在自己的电脑与手机间互传文字和文件",
                lastMsgAtMs = 0L,
            )
    }

    val otherConvs = remember(uiState.conversations) {
        uiState.conversations
            .filter { it.convId != SELF_CONV_ID && it.convId != "__limes_share_cabinet__" }
            .sortedWith(
                compareByDescending<FfiConversation> { it.isPinned }
                    .thenByDescending { it.lastMsgAtMs },
            )
    }

    val convTitleById = remember(uiState.conversations, peersById) {
        buildMap {
            put(SELF_CONV_ID, "我的设备（文件传输助手）")
            uiState.conversations.forEach { c ->
                val resolved = resolveConvTitle(c, peersById)
                put(c.convId, resolved)
            }
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background),
    ) {
        // Local full-text search bar
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .background(MaterialTheme.colorScheme.surface)
                .padding(horizontal = 16.dp, vertical = 10.dp),
        ) {
            OutlinedTextField(
                value = searchQuery,
                onValueChange = { searchQuery = it },
                placeholder = {
                    Text(
                        text = "搜索同事或本地聊天记录",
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
        HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)

        if (searchQuery.isNotBlank()) {
            val trimmed = searchQuery.trim()
            SearchResultsList(
                query = trimmed,
                isSearching = isSearching || completedQuery != trimmed,
                results = searchResults,
                convTitleById = convTitleById,
                onSelect = { msg ->
                    val title = convTitleById[msg.convId] ?: "会话"
                    onOpenChat(msg.convId, title)
                },
            )
        } else {
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(bottom = 16.dp),
            ) {
                // Always pinned "My Devices (File Transfer Assistant)"
                item(key = SELF_CONV_ID, contentType = "conversation_row") {
                    ConversationRow(
                        title = "我的设备（文件传输助手）",
                        preview = selfConv.lastMsgPreview?.takeIf { it.isNotBlank() }
                            ?: "在自己的电脑与手机间互传文字和文件",
                        timestampMs = selfConv.lastMsgAtMs,
                        unreadCount = selfConv.unreadCount,
                        seed = SELF_CONV_ID,
                        avatarHash = null,
                        isSelfDeviceChat = true,
                        isGroup = false,
                        isPinned = true,
                        isOnline = true,
                        presence = FfiPresenceStatus.ONLINE,
                        routeKind = FfiRouteKind.OFFLINE,
                        onClick = { onOpenChat(SELF_CONV_ID, "我的设备（文件传输助手）") },
                    )
                    HorizontalDivider(
                        color = MaterialTheme.reteColors.subtleDivider,
                        thickness = 0.5.dp,
                        modifier = Modifier.padding(start = 74.dp),
                    )
                }

                items(
                    items = otherConvs,
                    key = { it.convId },
                    contentType = { "conversation_row" },
                ) { conv ->
                    val peer = if (conv.convType == FfiConversationType.DM) {
                        val uid = conv.convId.removePrefix("dm:")
                        peersById[uid]
                    } else {
                        null
                    }
                    val displayTitle = resolveConvTitle(conv, peersById)
                    ConversationRow(
                        title = displayTitle,
                        preview = conv.lastMsgPreview?.takeIf { it.isNotBlank() }
                            ?: if (conv.convType == FfiConversationType.GROUP) {
                                "点击进入群聊"
                            } else {
                                "点击发送消息"
                            },
                        timestampMs = conv.lastMsgAtMs,
                        unreadCount = conv.unreadCount,
                        seed = conv.convId,
                        avatarHash = peer?.avatarHash,
                        isSelfDeviceChat = false,
                        isGroup = conv.convType == FfiConversationType.GROUP,
                        isPinned = conv.isPinned,
                        isOnline = peer?.isOnline == true,
                        presence = peer?.presence ?: FfiPresenceStatus.AWAY,
                        routeKind = peer?.routeKind ?: FfiRouteKind.OFFLINE,
                        onClick = { onOpenChat(conv.convId, displayTitle) },
                    )
                    HorizontalDivider(
                        color = MaterialTheme.reteColors.subtleDivider,
                        thickness = 0.5.dp,
                        modifier = Modifier.padding(start = 74.dp),
                    )
                }

                if (otherConvs.isEmpty()) {
                    item(key = "empty_hint", contentType = "empty_state") {
                        EmptyStateView(
                            icon = Icons.Rounded.ChatBubbleOutline,
                            title = "暂无同事会话",
                            subtitle = "切换至「通讯录」选择局域网同事，即可开始聊天或互传文件。",
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun SearchResultsList(
    query: String,
    isSearching: Boolean,
    results: List<FfiMessage>,
    convTitleById: Map<String, String>,
    onSelect: (FfiMessage) -> Unit,
) {
    if (isSearching && results.isEmpty()) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .padding(vertical = 48.dp),
            contentAlignment = Alignment.Center,
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                CircularProgressIndicator(
                    modifier = Modifier.size(18.dp),
                    strokeWidth = 2.dp,
                    color = MaterialTheme.colorScheme.primary,
                )
                Text(
                    text = "正在检索本地记录…",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        return
    }
    if (!isSearching && results.isEmpty()) {
        EmptyStateView(
            icon = Icons.Rounded.Search,
            title = "未找到相关消息",
            subtitle = "没有包含「$query」的本地聊天记录。",
        )
        return
    }
    LazyColumn(modifier = Modifier.fillMaxSize()) {
        items(results, key = { it.msgId }, contentType = { "search_result" }) { msg ->
            val convTitle = convTitleById[msg.convId] ?: "会话"
            Surface(
                color = MaterialTheme.colorScheme.surface,
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable { onSelect(msg) },
            ) {
                Column(
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = convTitle,
                            style = MaterialTheme.typography.titleSmall,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(
                            text = formatShortTime(msg.createdAtMs),
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Text(
                        text = msg.content,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
        }
    }
}

@Composable
private fun ConversationRow(
    title: String,
    preview: String,
    timestampMs: Long,
    unreadCount: Long,
    seed: String,
    avatarHash: String?,
    isSelfDeviceChat: Boolean,
    isGroup: Boolean,
    isPinned: Boolean,
    isOnline: Boolean,
    presence: FfiPresenceStatus,
    routeKind: FfiRouteKind,
    onClick: () -> Unit,
) {
    val rowBg = if (isPinned) {
        MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.28f)
    } else {
        MaterialTheme.colorScheme.surface
    }
    Surface(
        color = rowBg,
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
                name = title,
                seed = seed,
                size = 46.dp,
                isSelfDeviceChat = isSelfDeviceChat,
                isGroup = isGroup,
                avatarHash = avatarHash,
                showPresenceDot = !isSelfDeviceChat && !isGroup,
                isOnline = isOnline,
                presence = presence,
                badgeBorderColor = MaterialTheme.colorScheme.surface,
            )
            Spacer(modifier = Modifier.width(12.dp))
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Row(
                        modifier = Modifier.weight(1f),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = title,
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = if (unreadCount > 0L) FontWeight.Bold else FontWeight.Medium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        if (isPinned && !isSelfDeviceChat) {
                            Spacer(modifier = Modifier.width(4.dp))
                            Icon(
                                imageVector = Icons.Rounded.PushPin,
                                contentDescription = "已置顶",
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.size(13.dp),
                            )
                        }
                        if (!isSelfDeviceChat && !isGroup && routeKind != FfiRouteKind.OFFLINE) {
                            Spacer(modifier = Modifier.width(6.dp))
                            RouteChip(routeKind = routeKind)
                        }
                    }
                    Spacer(modifier = Modifier.width(8.dp))
                    Text(
                        text = formatShortTime(timestampMs),
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = preview,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    if (unreadCount > 0L) {
                        Spacer(modifier = Modifier.width(8.dp))
                        UnreadBadge(count = unreadCount)
                    }
                }
            }
        }
    }
}

private fun resolveConvTitle(
    conv: FfiConversation,
    peersById: Map<String, FfiPeerInfo>,
): String {
    if (conv.convId == SELF_CONV_ID) return "我的设备（文件传输助手）"
    if (conv.convType == FfiConversationType.DM) {
        val uid = conv.convId.removePrefix("dm:")
        val peer = peersById[uid]
        if (peer != null) {
            return peer.remark.ifBlank { peer.displayName.ifBlank { conv.title } }
        }
    }
    return conv.title.ifBlank { "未命名会话" }
}
