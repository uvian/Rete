package com.limes.android.ui.components

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.PushPin
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.core.ReteUiState
import com.limes.android.ffi.FfiConversation
import com.limes.android.ffi.FfiConversationType
import com.limes.android.ffi.FfiPresenceStatus
import com.limes.android.ffi.FfiRouteKind
import com.limes.android.ui.screens.SELF_CONV_ID
import com.limes.android.ui.theme.reteColors

data class ConversationPickerItem(
    val convId: String,
    val title: String,
    val subtitle: String,
    val seed: String,
    val avatarHash: String? = null,
    val isSelfDevice: Boolean,
    val isGroup: Boolean,
    val isPinned: Boolean,
    val isOnline: Boolean,
    val presence: FfiPresenceStatus,
    val routeKind: FfiRouteKind,
    val enabled: Boolean,
)

/**
 * Shared searchable conversation/contact target list reused by system Share Sheet and chat
 * message forwarding: always pins "My Devices", followed by recent conversations and online peers.
 */
@Composable
fun ConversationPickerList(
    uiState: ReteUiState,
    searchQuery: String,
    onSearchQueryChange: (String) -> Unit,
    allowGroups: Boolean,
    groupDisabledReason: String = "群聊暂不支持直接发送文件",
    enabled: Boolean = true,
    excludeConvId: String? = null,
    onSelect: (ConversationPickerItem) -> Unit,
    modifier: Modifier = Modifier,
) {
    val targets = remember(
        uiState.conversations,
        uiState.peers,
        allowGroups,
        groupDisabledReason,
        excludeConvId,
        searchQuery,
    ) {
        val peersById = uiState.peers.associateBy { it.userId }
        val result = mutableListOf<ConversationPickerItem>()
        val seenConvIds = mutableSetOf<String>()

        if (excludeConvId != SELF_CONV_ID) {
            result.add(
                ConversationPickerItem(
                    convId = SELF_CONV_ID,
                    title = "我的设备（文件传输助手）",
                    subtitle = "秒传至自己的电脑或其他已绑定设备",
                    seed = SELF_CONV_ID,
                    isSelfDevice = true,
                    isGroup = false,
                    isPinned = true,
                    isOnline = true,
                    presence = FfiPresenceStatus.ONLINE,
                    routeKind = FfiRouteKind.OFFLINE,
                    enabled = true,
                ),
            )
            seenConvIds.add(SELF_CONV_ID)
        }

        val recentConvs = uiState.conversations
            .filter {
                it.convId != SELF_CONV_ID &&
                    it.convId != "__limes_share_cabinet__" &&
                    it.convId != excludeConvId
            }
            .sortedWith(
                compareByDescending<FfiConversation> { it.isPinned }
                    .thenByDescending { it.lastMsgAtMs },
            )
        recentConvs.forEach { conv ->
            val isGroup = conv.convType == FfiConversationType.GROUP
            val peer = if (conv.convType == FfiConversationType.DM) {
                peersById[conv.convId.removePrefix("dm:")]
            } else {
                null
            }
            val title = if (peer != null) {
                peer.remark.ifBlank { peer.displayName.ifBlank { conv.title } }
            } else {
                conv.title.ifBlank { "未命名会话" }
            }
            val groupBlocked = !allowGroups && isGroup
            val subtitle = when {
                groupBlocked -> groupDisabledReason
                isGroup -> "最近群聊"
                peer?.isOnline == true -> peer.department.ifBlank { "最近联系人" }
                else -> "最近会话（对方当前离线）"
            }
            result.add(
                ConversationPickerItem(
                    convId = conv.convId,
                    title = title,
                    subtitle = subtitle,
                    seed = conv.convId,
                    avatarHash = peer?.avatarHash,
                    isSelfDevice = false,
                    isGroup = isGroup,
                    isPinned = conv.isPinned,
                    isOnline = peer?.isOnline == true,
                    presence = peer?.presence ?: FfiPresenceStatus.AWAY,
                    routeKind = peer?.routeKind ?: FfiRouteKind.OFFLINE,
                    enabled = !groupBlocked,
                ),
            )
            seenConvIds.add(conv.convId)
        }

        uiState.peers
            .filter { !it.isSelf && !it.isBlocked && it.isOnline }
            .sortedBy { it.remark.ifBlank { it.displayName } }
            .forEach { peer ->
                val convId = "dm:${peer.userId}"
                if (convId in seenConvIds || convId == excludeConvId) return@forEach
                result.add(
                    ConversationPickerItem(
                        convId = convId,
                        title = peer.remark.ifBlank { peer.displayName },
                        subtitle = peer.department.ifBlank { "在线同事" },
                        seed = convId,
                        avatarHash = peer.avatarHash,
                        isSelfDevice = false,
                        isGroup = false,
                        isPinned = false,
                        isOnline = true,
                        presence = peer.presence,
                        routeKind = peer.routeKind,
                        enabled = true,
                    ),
                )
            }

        val q = searchQuery.trim().lowercase()
        if (q.isEmpty()) result else {
            result.filter {
                it.title.lowercase().contains(q) || it.subtitle.lowercase().contains(q)
            }
        }
    }

    Column(
        modifier = modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        OutlinedTextField(
            value = searchQuery,
            onValueChange = onSearchQueryChange,
            enabled = enabled,
            placeholder = {
                Text(
                    text = "搜索会话或联系人",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            },
            leadingIcon = {
                Icon(
                    imageVector = Icons.Rounded.Search,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp),
                )
            },
            trailingIcon = {
                if (searchQuery.isNotEmpty()) {
                    IconButton(onClick = { onSearchQueryChange("") }) {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = "清除",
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
                focusedContainerColor = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.45f),
                unfocusedContainerColor = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.55f),
            ),
            modifier = Modifier.fillMaxWidth(),
        )

        if (targets.isEmpty()) {
            Text(
                text = "未找到匹配的会话或联系人",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(vertical = 20.dp),
            )
        } else {
            LazyColumn(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 120.dp, max = 380.dp),
            ) {
                items(targets, key = { it.convId }) { item ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable(enabled = item.enabled && enabled) { onSelect(item) }
                            .padding(vertical = 10.dp, horizontal = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        AvatarBadge(
                            name = item.title,
                            seed = item.seed,
                            size = 42.dp,
                            avatarHash = item.avatarHash,
                            isSelfDeviceChat = item.isSelfDevice,
                            isGroup = item.isGroup,
                            showPresenceDot = !item.isSelfDevice && !item.isGroup,
                            isOnline = item.isOnline,
                            presence = item.presence,
                        )
                        Spacer(modifier = Modifier.width(12.dp))
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(4.dp),
                            ) {
                                Text(
                                    text = item.title,
                                    style = MaterialTheme.typography.titleSmall,
                                    fontWeight = if (item.isSelfDevice) FontWeight.SemiBold else FontWeight.Medium,
                                    color = if (item.enabled) {
                                        MaterialTheme.colorScheme.onSurface
                                    } else {
                                        MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f)
                                    },
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f, fill = false),
                                )
                                if (item.isPinned && !item.isSelfDevice) {
                                    Icon(
                                        imageVector = Icons.Rounded.PushPin,
                                        contentDescription = "已置顶",
                                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.size(12.dp),
                                    )
                                }
                                if (item.routeKind != FfiRouteKind.OFFLINE) {
                                    RouteChip(routeKind = item.routeKind)
                                }
                            }
                            Text(
                                text = item.subtitle,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    HorizontalDivider(
                        color = MaterialTheme.reteColors.subtleDivider,
                        thickness = 0.5.dp,
                        modifier = Modifier.padding(start = 58.dp),
                    )
                }
            }
        }
    }
}
