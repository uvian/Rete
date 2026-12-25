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
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.Checkbox
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.limes.android.ffi.FfiPeerInfo

/**
 * Filters colleagues case-insensitively by display name, local remark, or department.
 * Pure JVM helper for unit testing.
 */
internal fun filterColleaguesByQuery(
    colleagues: List<FfiPeerInfo>,
    query: String,
): List<FfiPeerInfo> {
    val q = query.trim().lowercase()
    if (q.isEmpty()) return colleagues
    return colleagues.filter { peer ->
        peer.displayName.lowercase().contains(q) ||
            peer.remark.lowercase().contains(q) ||
            peer.department.lowercase().contains(q)
    }
}

/**
 * Reusable colleague multi-select list with search box, optional online select-all/clear actions,
 * presence indicators, and avatar badges. Shared across broadcast, create group, and invite sheets.
 */
@Composable
internal fun ColleagueMultiPickerList(
    colleagues: List<FfiPeerInfo>,
    selectedUserIds: Set<String>,
    onSelectionChange: (Set<String>) -> Unit,
    searchQuery: String,
    onSearchQueryChange: (String) -> Unit,
    searchPlaceholder: String = "搜索同事姓名或部门",
    emptyText: String = "暂无可选同事",
    noMatchText: String = "未找到匹配同事",
    enabled: Boolean = true,
    showSelectAllOnline: Boolean = false,
    showClearButton: Boolean = false,
    showDepartmentInSubtitle: Boolean = true,
    maxListHeight: Dp = 260.dp,
) {
    val filtered = remember(colleagues, searchQuery) {
        filterColleaguesByQuery(colleagues, searchQuery)
    }

    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (showSelectAllOnline || showClearButton) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                OutlinedTextField(
                    value = searchQuery,
                    onValueChange = onSearchQueryChange,
                    enabled = enabled,
                    placeholder = { Text(searchPlaceholder) },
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
                                    modifier = Modifier.size(16.dp),
                                )
                            }
                        }
                    },
                    singleLine = true,
                    modifier = Modifier.weight(1f),
                )
                if (showSelectAllOnline) {
                    TextButton(
                        enabled = enabled,
                        onClick = {
                            onSelectionChange(colleagues.filter { it.isOnline }.map { it.userId }.toSet())
                        },
                    ) { Text("全选在线") }
                }
                if (showClearButton && selectedUserIds.isNotEmpty()) {
                    TextButton(enabled = enabled, onClick = { onSelectionChange(emptySet()) }) {
                        Text("清空")
                    }
                }
            }
        } else {
            OutlinedTextField(
                value = searchQuery,
                onValueChange = onSearchQueryChange,
                enabled = enabled,
                placeholder = { Text(searchPlaceholder) },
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
                                modifier = Modifier.size(16.dp),
                            )
                        }
                    }
                },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
        }

        if (filtered.isEmpty()) {
            Text(
                text = if (colleagues.isEmpty()) emptyText else noMatchText,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(vertical = 12.dp),
            )
        } else {
            LazyColumn(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = maxListHeight),
            ) {
                items(filtered, key = { it.userId }) { peer ->
                    val checked = peer.userId in selectedUserIds
                    val name = peer.remark.ifBlank { peer.displayName }
                    val subtitle = if (showDepartmentInSubtitle) {
                        listOfNotNull(
                            presenceLabel(peer.isOnline, peer.presence),
                            peer.department.takeIf { it.isNotBlank() },
                        ).joinToString(" · ")
                    } else {
                        presenceLabel(peer.isOnline, peer.presence)
                    }
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable(enabled = enabled) {
                                onSelectionChange(
                                    if (checked) {
                                        selectedUserIds - peer.userId
                                    } else {
                                        selectedUserIds + peer.userId
                                    },
                                )
                            }
                            .padding(vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Checkbox(
                            checked = checked,
                            onCheckedChange = { isChecked ->
                                onSelectionChange(
                                    if (isChecked) {
                                        selectedUserIds + peer.userId
                                    } else {
                                        selectedUserIds - peer.userId
                                    },
                                )
                            },
                            enabled = enabled,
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
                                text = subtitle,
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        }
    }
}
