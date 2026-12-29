package com.limes.android.ui.screens

import android.widget.Toast
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ChatBubbleOutline
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.DeleteSweep
import androidx.compose.material.icons.rounded.Notifications
import androidx.compose.material.icons.rounded.NotificationsOff
import androidx.compose.material.icons.rounded.PushPin
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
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
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.RouteChip
import com.limes.android.ui.components.UnreadBadge
import com.limes.android.ui.components.formatShortTime
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

const val SELF_CONV_ID = "self"

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MessagesTabScreen(
    uiState: ReteUiState,
    onOpenChat: (convId: String, title: String) -> Unit,
    onOpenChatAtMessage: (convId: String, title: String, anchorMsgId: String, anchorTsMs: Long) -> Unit = { c, t, _, _ -> onOpenChat(c, t) },
    onConversationDeleted: (convId: String) -> Unit = {},
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var searchQuery by rememberSaveable { mutableStateOf("") }
    var searchResults by remember { mutableStateOf<List<FfiMessage>>(emptyList()) }
    var isSearching by remember { mutableStateOf(false) }
    var completedQuery by remember { mutableStateOf("") }
    var menuConv by remember { mutableStateOf<FfiConversation?>(null) }
    var confirmClearConv by remember { mutableStateOf<FfiConversation?>(null) }
    var confirmDeleteConv by remember { mutableStateOf<FfiConversation?>(null) }
    var actionBusy by remember { mutableStateOf(false) }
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
                avatarHash = null,
                isPinned = true,
                isMuted = false,
                unreadCount = 0L,
                lastMsgId = null,
                lastMsgPreview = "在自己的电脑与手机间互传文字和文件",
                lastMsgAtMs = 0L,
                unreadMentionType = null,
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
                put(c.convId, resolveConvTitle(c, peersById))
            }
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background),
    ) {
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
                    onOpenChatAtMessage(msg.convId, title, msg.msgId, msg.createdAtMs)
                },
            )
        } else {
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(bottom = 16.dp),
            ) {
                item(key = SELF_CONV_ID, contentType = "conversation_row") {
                    val selfDraft = uiState.draftsByConv[SELF_CONV_ID]
                    val selfDraftPreview = formatDraftPreviewText(
                        selfDraft?.content.orEmpty(),
                        selfDraft?.replyToId,
                    )
                    ConversationRow(
                        title = "我的设备（文件传输助手）",
                        preview = selfConv.lastMsgPreview?.takeIf { it.isNotBlank() }
                            ?: "在自己的电脑与手机间互传文字和文件",
                        draftPreview = selfDraftPreview,
                        timestampMs = selfConv.lastMsgAtMs,
                        unreadCount = selfConv.unreadCount,
                        seed = SELF_CONV_ID,
                        avatarHash = null,
                        isSelfDeviceChat = true,
                        isGroup = false,
                        isPinned = true,
                        isMuted = selfConv.isMuted,
                        isOnline = true,
                        presence = FfiPresenceStatus.ONLINE,
                        routeKind = FfiRouteKind.OFFLINE,
                        onClick = { onOpenChat(SELF_CONV_ID, "我的设备（文件传输助手）") },
                        onLongClick = { menuConv = selfConv },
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
                        peersById[conv.convId.removePrefix("dm:")]
                    } else {
                        null
                    }
                    val displayTitle = resolveConvTitle(conv, peersById)
                    val draft = uiState.draftsByConv[conv.convId]
                    val draftPreview = formatDraftPreviewText(
                        draft?.content.orEmpty(),
                        draft?.replyToId,
                    )
                    ConversationRow(
                        title = displayTitle,
                        preview = conv.lastMsgPreview?.takeIf { it.isNotBlank() }
                            ?: if (conv.convType == FfiConversationType.GROUP) {
                                "点击进入群聊"
                            } else {
                                "点击发送消息"
                            },
                        draftPreview = draftPreview,
                        unreadMentionType = if (conv.unreadCount > 0L) conv.unreadMentionType else null,
                        timestampMs = conv.lastMsgAtMs,
                        unreadCount = conv.unreadCount,
                        seed = conv.convId,
                        avatarHash = if (conv.convType == FfiConversationType.GROUP) conv.avatarHash else peer?.avatarHash,
                        isSelfDeviceChat = false,
                        isGroup = conv.convType == FfiConversationType.GROUP,
                        isPinned = conv.isPinned,
                        isMuted = conv.isMuted,
                        isOnline = peer?.isOnline == true,
                        presence = peer?.presence ?: FfiPresenceStatus.AWAY,
                        routeKind = peer?.routeKind ?: FfiRouteKind.OFFLINE,
                        onClick = { onOpenChat(conv.convId, displayTitle) },
                        onLongClick = { menuConv = conv },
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

    // Conversation governance BottomSheet (pin / mute)
    menuConv?.let { staleConv ->
        val current = uiState.conversations.firstOrNull { it.convId == staleConv.convId } ?: staleConv
        val isSelf = current.convId == SELF_CONV_ID
        val title = resolveConvTitle(current, peersById)

        ModalBottomSheet(
            onDismissRequest = { if (!actionBusy) menuConv = null },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            containerColor = MaterialTheme.colorScheme.surface,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 20.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Text(
                    text = title,
                    style = MaterialTheme.typography.titleMedium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(bottom = 6.dp),
                )
                HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)

                if (!isSelf) {
                    val nextPinned = !current.isPinned
                    ConversationMenuRow(
                        icon = Icons.Rounded.PushPin,
                        label = if (nextPinned) "置顶会话" else "取消置顶",
                        enabled = !actionBusy,
                        onClick = {
                            actionBusy = true
                            scope.launch {
                                ReteEngineHolder.setConversationPinned(current.convId, nextPinned)
                                    .onSuccess {
                                        Toast.makeText(
                                            context,
                                            if (nextPinned) "已置顶会话" else "已取消置顶",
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
                                actionBusy = false
                                menuConv = null
                            }
                        },
                    )
                }

                val nextMuted = !current.isMuted
                ConversationMenuRow(
                    icon = if (nextMuted) Icons.Rounded.NotificationsOff else Icons.Rounded.Notifications,
                    label = if (nextMuted) "开启免打扰" else "取消免打扰",
                    enabled = !actionBusy,
                    onClick = {
                        actionBusy = true
                        scope.launch {
                            ReteEngineHolder.setConversationMuted(current.convId, nextMuted)
                                .onSuccess {
                                    Toast.makeText(
                                        context,
                                        if (nextMuted) "已开启消息免打扰" else "已恢复消息提醒",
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
                            actionBusy = false
                            menuConv = null
                        }
                    },
                )

                HorizontalDivider(
                    color = MaterialTheme.reteColors.subtleDivider,
                    thickness = 0.5.dp,
                    modifier = Modifier.padding(vertical = 4.dp),
                )

                if (!isSelf) {
                    ConversationMenuRow(
                        icon = Icons.Rounded.VisibilityOff,
                        label = "隐藏会话",
                        enabled = !actionBusy,
                        onClick = {
                            actionBusy = true
                            scope.launch {
                                ReteEngineHolder.hideConversation(current.convId)
                                    .onSuccess {
                                        Toast.makeText(context, "已隐藏会话", Toast.LENGTH_SHORT).show()
                                    }
                                    .onFailure { err ->
                                        Toast.makeText(
                                            context,
                                            ErrorHumanizer.humanize(err, "隐藏失败，请重试"),
                                            Toast.LENGTH_SHORT,
                                        ).show()
                                    }
                                actionBusy = false
                                menuConv = null
                            }
                        },
                    )
                }

                ConversationMenuRow(
                    icon = Icons.Rounded.DeleteSweep,
                    label = "清空聊天记录",
                    enabled = !actionBusy,
                    onClick = {
                        menuConv = null
                        confirmClearConv = current
                    },
                )

                if (!isSelf) {
                    ConversationMenuRow(
                        icon = Icons.Rounded.DeleteOutline,
                        label = "删除会话",
                        tint = MaterialTheme.reteColors.statusBusyText,
                        enabled = !actionBusy,
                        onClick = {
                            menuConv = null
                            confirmDeleteConv = current
                        },
                    )
                }
            }
        }
    }

    confirmClearConv?.let { target ->
        val targetTitle = resolveConvTitle(target, peersById)
        AlertDialog(
            onDismissRequest = { if (!actionBusy) confirmClearConv = null },
            title = { Text("清空聊天记录") },
            text = {
                Text("确认清空「$targetTitle」中的所有聊天记录？此操作不可撤销，已保存至本机的文件不会被删除。")
            },
            confirmButton = {
                TextButton(
                    enabled = !actionBusy,
                    onClick = {
                        actionBusy = true
                        scope.launch {
                            ReteEngineHolder.clearConversationMessages(target.convId)
                                .onSuccess { count ->
                                    Toast.makeText(context, "已清空 $count 条消息", Toast.LENGTH_SHORT).show()
                                }
                                .onFailure { err ->
                                    Toast.makeText(
                                        context,
                                        ErrorHumanizer.humanize(err, "清空失败，请重试"),
                                        Toast.LENGTH_SHORT,
                                    ).show()
                                }
                            actionBusy = false
                            confirmClearConv = null
                        }
                    },
                ) {
                    Text("确认清空", color = MaterialTheme.reteColors.statusBusyText)
                }
            },
            dismissButton = {
                TextButton(enabled = !actionBusy, onClick = { confirmClearConv = null }) {
                    Text("取消")
                }
            },
        )
    }

    confirmDeleteConv?.let { target ->
        val targetTitle = resolveConvTitle(target, peersById)
        AlertDialog(
            onDismissRequest = { if (!actionBusy) confirmDeleteConv = null },
            title = { Text("删除会话") },
            text = {
                Text("确认删除「$targetTitle」及其中全部聊天记录？此操作不可撤销。")
            },
            confirmButton = {
                TextButton(
                    enabled = !actionBusy,
                    onClick = {
                        actionBusy = true
                        scope.launch {
                            ReteEngineHolder.deleteConversation(target.convId)
                                .onSuccess {
                                    onConversationDeleted(target.convId)
                                    Toast.makeText(context, "已删除会话", Toast.LENGTH_SHORT).show()
                                }
                                .onFailure { err ->
                                    Toast.makeText(
                                        context,
                                        ErrorHumanizer.humanize(err, "删除失败，请重试"),
                                        Toast.LENGTH_SHORT,
                                    ).show()
                                }
                            actionBusy = false
                            confirmDeleteConv = null
                        }
                    },
                ) {
                    Text("确认删除", color = MaterialTheme.reteColors.statusBusyText)
                }
            },
            dismissButton = {
                TextButton(enabled = !actionBusy, onClick = { confirmDeleteConv = null }) {
                    Text("取消")
                }
            },
        )
    }
}

@Composable
private fun ConversationMenuRow(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    label: String,
    enabled: Boolean,
    tint: androidx.compose.ui.graphics.Color = MaterialTheme.colorScheme.onSurface,
    onClick: () -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(enabled = enabled, onClick = onClick)
            .padding(vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = tint,
            modifier = Modifier.size(21.dp),
        )
        Text(
            text = label,
            style = MaterialTheme.typography.bodyLarge,
            color = tint,
        )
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

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun ConversationRow(
    title: String,
    preview: String,
    draftPreview: String?,
    unreadMentionType: String? = null,
    timestampMs: Long,
    unreadCount: Long,
    seed: String,
    avatarHash: String?,
    isSelfDeviceChat: Boolean,
    isGroup: Boolean,
    isPinned: Boolean,
    isMuted: Boolean,
    isOnline: Boolean,
    presence: FfiPresenceStatus,
    routeKind: FfiRouteKind,
    onClick: () -> Unit,
    onLongClick: () -> Unit,
) {
    val rowBg = if (isPinned) {
        MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.28f)
    } else {
        MaterialTheme.colorScheme.surface
    }
    val brandTextColor = MaterialTheme.reteColors.brandText
    val draftBodyColor = MaterialTheme.colorScheme.onSurface.copy(alpha = 0.85f)

    Surface(
        color = rowBg,
        modifier = Modifier
            .fillMaxWidth()
            .combinedClickable(
                onClick = onClick,
                onLongClick = onLongClick,
            ),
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
                            fontWeight = if (unreadCount > 0L && !isMuted) FontWeight.Bold else FontWeight.Medium,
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
                    val mentionPrefix = when {
                        unreadCount <= 0L -> null
                        unreadMentionType == "me" -> "[有人@我] "
                        unreadMentionType == "all" -> "[@所有人] "
                        else -> null
                    }
                    val mentionColor = if (unreadMentionType == "me") {
                        MaterialTheme.reteColors.statusBusyText
                    } else {
                        brandTextColor
                    }
                    if (draftPreview != null) {
                        val draftText = remember(mentionPrefix, mentionColor, draftPreview, brandTextColor, draftBodyColor) {
                            buildAnnotatedString {
                                if (mentionPrefix != null) {
                                    withStyle(
                                        SpanStyle(
                                            color = mentionColor,
                                            fontWeight = FontWeight.SemiBold,
                                        ),
                                    ) {
                                        append(mentionPrefix)
                                    }
                                }
                                withStyle(
                                    SpanStyle(
                                        color = brandTextColor,
                                        fontWeight = FontWeight.SemiBold,
                                    ),
                                ) {
                                    append("草稿：")
                                }
                                withStyle(SpanStyle(color = draftBodyColor)) {
                                    append(draftPreview)
                                }
                            }
                        }
                        Text(
                            text = draftText,
                            style = MaterialTheme.typography.bodyMedium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                    } else if (mentionPrefix != null) {
                        val mutedColor = MaterialTheme.colorScheme.onSurfaceVariant
                        val mentionedText = remember(mentionPrefix, mentionColor, preview, mutedColor) {
                            buildAnnotatedString {
                                withStyle(
                                    SpanStyle(
                                        color = mentionColor,
                                        fontWeight = FontWeight.SemiBold,
                                    ),
                                ) {
                                    append(mentionPrefix)
                                }
                                withStyle(SpanStyle(color = mutedColor)) {
                                    append(preview)
                                }
                            }
                        }
                        Text(
                            text = mentionedText,
                            style = MaterialTheme.typography.bodyMedium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                    } else {
                        Text(
                            text = preview,
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                    }
                    if (isMuted) {
                        Spacer(modifier = Modifier.width(6.dp))
                        Icon(
                            imageVector = Icons.Rounded.NotificationsOff,
                            contentDescription = "已免打扰",
                            tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.72f),
                            modifier = Modifier.size(14.dp),
                        )
                    }
                    if (unreadCount > 0L) {
                        Spacer(modifier = Modifier.width(6.dp))
                        UnreadBadge(count = unreadCount, isMuted = isMuted)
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
