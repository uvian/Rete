package com.limes.android.ui.screens

import android.graphics.Bitmap
import android.widget.Toast
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowLeft
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.rounded.BrokenImage
import androidx.compose.material.icons.rounded.CalendarMonth
import androidx.compose.material.icons.rounded.Campaign
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material.icons.rounded.PersonAdd
import androidx.compose.material.icons.rounded.PersonRemove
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
import androidx.compose.material3.SecondaryTabRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.core.FileUriHelper
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.ffi.FfiGroupDetail
import com.limes.android.ffi.FfiMediaItem
import com.limes.android.ffi.FfiMediaKindFilter
import com.limes.android.ffi.FfiMessage
import com.limes.android.ffi.FfiPeerInfo
import com.limes.android.ffi.FfiTransferState
import com.limes.android.ui.components.AvatarBadge
import com.limes.android.ui.components.ConversationPickerItem
import com.limes.android.ui.components.ConversationPickerList
import com.limes.android.ui.components.EmptyStateView
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.SafeBitmapLoader
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.formatBytes
import com.limes.android.ui.components.formatShortTime
import com.limes.android.ui.components.presenceLabel
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.time.LocalDate

internal data class ForwardPayload(
    val msg: FfiMessage,
    val localFilePath: String?,
    val displayLabel: String,
) {
    val isFileTransfer: Boolean get() = localFilePath != null
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ForwardMessageSheet(
    payload: ForwardPayload,
    uiState: ReteUiState,
    onDismiss: () -> Unit,
    onForwarded: (targetTitle: String) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var searchQuery by remember { mutableStateOf("") }
    var forwarding by remember { mutableStateOf(false) }

    fun handleSelect(target: ConversationPickerItem) {
        if (forwarding || !target.enabled) return
        forwarding = true
        scope.launch {
            val result = if (payload.localFilePath != null) {
                ReteEngineHolder.sendFile(target.convId, payload.localFilePath)
            } else {
                ReteEngineHolder.sendText(target.convId, payload.msg.content, null).map { Unit }
            }
            result.onSuccess {
                onForwarded(target.title)
            }.onFailure { err ->
                Toast.makeText(
                    context,
                    ErrorHumanizer.humanize(err, "转发失败，请重试"),
                    Toast.LENGTH_SHORT,
                ).show()
            }
            forwarding = false
        }
    }

    ModalBottomSheet(
        onDismissRequest = { if (!forwarding) onDismiss() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp)
                .padding(bottom = 20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text("转发消息", style = MaterialTheme.typography.titleLarge)

            SectionCard {
                Text(
                    text = payload.displayLabel,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(12.dp),
                )
            }

            if (forwarding) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(16.dp),
                        strokeWidth = 2.dp,
                        color = MaterialTheme.colorScheme.primary,
                    )
                    Text("正在转发…", style = MaterialTheme.typography.bodySmall)
                }
            }

            ConversationPickerList(
                uiState = uiState,
                searchQuery = searchQuery,
                onSearchQueryChange = { searchQuery = it },
                allowGroups = !payload.isFileTransfer,
                groupDisabledReason = "群聊暂不支持直接转发文件",
                enabled = !forwarding,
                onSelect = ::handleSelect,
            )
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun GroupInfoSheet(
    groupDetail: FfiGroupDetail,
    selfUid: String,
    uiState: ReteUiState,
    onDismiss: () -> Unit,
    onGroupUpdated: (FfiGroupDetail) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val peersById = remember(uiState.peers) { uiState.peers.associateBy { it.userId } }
    val isOwner = groupDetail.ownerUid == selfUid

    var isBusy by remember { mutableStateOf(false) }
    var showRenameDialog by remember { mutableStateOf(false) }
    var showAnnouncementDialog by remember { mutableStateOf(false) }
    var showInviteSheet by remember { mutableStateOf(false) }
    var removeTargetUid by remember { mutableStateOf<String?>(null) }

    val members = remember(groupDetail.memberUserIds, groupDetail.ownerUid, selfUid) {
        groupDetail.memberUserIds.sortedWith(
            compareByDescending<String> { it == groupDetail.ownerUid }
                .thenByDescending { it == selfUid },
        )
    }

    ModalBottomSheet(
        onDismissRequest = { if (!isBusy) onDismiss() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(max = 580.dp)
                .navigationBarsPadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                AvatarBadge(
                    name = groupDetail.title,
                    seed = groupDetail.convId,
                    size = 48.dp,
                    isGroup = true,
                )
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = groupDetail.title,
                        style = MaterialTheme.typography.titleLarge,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = "${members.size} 位成员" + if (isOwner) " · 我是群主" else "",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                if (isOwner) {
                    IconButton(
                        enabled = !isBusy,
                        onClick = { showRenameDialog = true },
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Edit,
                            contentDescription = "修改群名",
                            tint = MaterialTheme.colorScheme.primary,
                        )
                    }
                }
            }

            // Announcement card
            SectionCard {
                Column(
                    modifier = Modifier.padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Campaign,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.primary,
                                modifier = Modifier.size(18.dp),
                            )
                            Text("群公告", style = MaterialTheme.typography.titleSmall)
                        }
                        TextButton(
                            enabled = !isBusy,
                            onClick = { showAnnouncementDialog = true },
                            contentPadding = PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                        ) {
                            Text(if (groupDetail.announcement.isBlank()) "发布公告" else "编辑公告")
                        }
                    }
                    Text(
                        text = groupDetail.announcement.ifBlank { "暂无群公告，点击右上角即可发布置顶提醒。" },
                        style = MaterialTheme.typography.bodySmall,
                        color = if (groupDetail.announcement.isBlank()) {
                            MaterialTheme.colorScheme.onSurfaceVariant
                        } else {
                            MaterialTheme.colorScheme.onSurface
                        },
                    )
                }
            }

            // Member management section
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(
                    text = "群成员 · ${members.size}",
                    style = MaterialTheme.typography.titleSmall,
                )
                if (isOwner) {
                    OutlinedButton(
                        enabled = !isBusy,
                        onClick = { showInviteSheet = true },
                        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                        modifier = Modifier.height(34.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.PersonAdd,
                            contentDescription = null,
                            modifier = Modifier.size(16.dp),
                        )
                        Spacer(modifier = Modifier.width(4.dp))
                        Text("邀请成员", style = MaterialTheme.typography.labelMedium)
                    }
                }
            }

            SectionCard {
                Column {
                    members.forEachIndexed { idx, uid ->
                        val peer = peersById[uid]
                        val isMemberSelf = uid == selfUid
                        val isMemberOwner = uid == groupDetail.ownerUid
                        val displayName = when {
                            isMemberSelf -> uiState.profile?.displayName?.ifBlank { "我" } ?: "我"
                            peer != null -> peer.remark.ifBlank { peer.displayName }
                            else -> "成员 (${uid.take(6)})"
                        }
                        val isOnline = isMemberSelf || peer?.isOnline == true
                        val statusLabel = when {
                            isMemberSelf -> "在线（本机）"
                            peer != null -> presenceLabel(peer.isOnline, peer.presence)
                            else -> "离线"
                        }

                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 14.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            AvatarBadge(
                                name = displayName,
                                seed = uid,
                                size = 38.dp,
                                avatarHash = if (isMemberSelf) uiState.profile?.avatarHash else peer?.avatarHash,
                                showPresenceDot = true,
                                isOnline = isOnline,
                                presence = if (isMemberSelf) {
                                    uiState.profile?.presence ?: com.limes.android.ffi.FfiPresenceStatus.ONLINE
                                } else {
                                    peer?.presence ?: com.limes.android.ffi.FfiPresenceStatus.AWAY
                                },
                                badgeBorderColor = MaterialTheme.colorScheme.surface,
                            )
                            Spacer(modifier = Modifier.width(10.dp))
                            Column(
                                modifier = Modifier.weight(1f),
                                verticalArrangement = Arrangement.spacedBy(2.dp),
                            ) {
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    Text(
                                        text = displayName,
                                        style = MaterialTheme.typography.bodyMedium,
                                        fontWeight = FontWeight.Medium,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.weight(1f, fill = false),
                                    )
                                    if (isMemberOwner) {
                                        Surface(
                                            shape = RoundedCornerShape(4.dp),
                                            color = MaterialTheme.colorScheme.primaryContainer,
                                        ) {
                                            Text(
                                                text = "群主",
                                                style = MaterialTheme.typography.labelSmall,
                                                color = MaterialTheme.reteColors.brandText,
                                                modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                                            )
                                        }
                                    }
                                    if (isMemberSelf) {
                                        Surface(
                                            shape = RoundedCornerShape(4.dp),
                                            color = MaterialTheme.colorScheme.surfaceVariant,
                                        ) {
                                            Text(
                                                text = "我",
                                                style = MaterialTheme.typography.labelSmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                                            )
                                        }
                                    }
                                }
                                Text(
                                    text = statusLabel,
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                            if (isOwner && !isMemberSelf) {
                                IconButton(
                                    enabled = !isBusy,
                                    onClick = { removeTargetUid = uid },
                                    modifier = Modifier.size(36.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.PersonRemove,
                                        contentDescription = "移除成员",
                                        tint = MaterialTheme.reteColors.statusBusyText,
                                        modifier = Modifier.size(18.dp),
                                    )
                                }
                            }
                        }
                        if (idx < members.lastIndex) {
                            HorizontalDivider(
                                color = MaterialTheme.reteColors.subtleDivider,
                                thickness = 0.5.dp,
                                modifier = Modifier.padding(start = 62.dp),
                            )
                        }
                    }
                }
            }
        }
    }

    if (showRenameDialog) {
        var nameInput by remember(groupDetail.title) { mutableStateOf(groupDetail.title) }
        AlertDialog(
            onDismissRequest = { if (!isBusy) showRenameDialog = false },
            title = { Text("修改群名称") },
            text = {
                OutlinedTextField(
                    value = nameInput,
                    onValueChange = { nameInput = it.take(48) },
                    enabled = !isBusy,
                    label = { Text("新群名称") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
            },
            confirmButton = {
                Button(
                    enabled = !isBusy && nameInput.isNotBlank(),
                    onClick = {
                        val trimmed = nameInput.trim()
                        if (trimmed == groupDetail.title) {
                            showRenameDialog = false
                            return@Button
                        }
                        isBusy = true
                        scope.launch {
                            ReteEngineHolder.updateGroupMembers(
                                groupId = groupDetail.groupId,
                                newName = trimmed,
                            ).onSuccess { updated ->
                                onGroupUpdated(updated)
                                Toast.makeText(context, "群名称已更新", Toast.LENGTH_SHORT).show()
                                showRenameDialog = false
                            }.onFailure { err ->
                                Toast.makeText(
                                    context,
                                    ErrorHumanizer.humanize(err, "修改群名称失败"),
                                    Toast.LENGTH_SHORT,
                                ).show()
                            }
                            isBusy = false
                        }
                    },
                ) { Text(if (isBusy) "保存中…" else "确认修改") }
            },
            dismissButton = {
                TextButton(enabled = !isBusy, onClick = { showRenameDialog = false }) { Text("取消") }
            },
        )
    }

    if (showAnnouncementDialog) {
        var annInput by remember(groupDetail.announcement) { mutableStateOf(groupDetail.announcement) }
        var confirmStep by remember { mutableStateOf(false) }

        if (!confirmStep) {
            AlertDialog(
                onDismissRequest = { if (!isBusy) showAnnouncementDialog = false },
                title = { Text("编辑群公告") },
                text = {
                    OutlinedTextField(
                        value = annInput,
                        onValueChange = { annInput = it.take(1000) },
                        enabled = !isBusy,
                        label = { Text("公告内容（留空可清空公告）") },
                        minLines = 3,
                        maxLines = 6,
                        modifier = Modifier.fillMaxWidth(),
                    )
                },
                confirmButton = {
                    Button(
                        enabled = !isBusy,
                        onClick = { confirmStep = true },
                    ) { Text("发布") }
                },
                dismissButton = {
                    TextButton(enabled = !isBusy, onClick = { showAnnouncementDialog = false }) {
                        Text("取消")
                    }
                },
            )
        } else {
            AlertDialog(
                onDismissRequest = { if (!isBusy) confirmStep = false },
                title = { Text(if (annInput.isBlank()) "确认清空群公告" else "确认发布群公告") },
                text = {
                    Text(
                        if (annInput.isBlank()) {
                            "清空后，顶部置顶公告条将立即收起。"
                        } else {
                            "发布后将置顶展示并同步给全部在线群成员：\n${annInput.trim().take(120)}"
                        },
                    )
                },
                confirmButton = {
                    Button(
                        enabled = !isBusy,
                        onClick = {
                            isBusy = true
                            scope.launch {
                                ReteEngineHolder.publishGroupAnnouncement(
                                    groupDetail.groupId,
                                    annInput.trim(),
                                ).onSuccess { updated ->
                                    onGroupUpdated(updated)
                                    Toast.makeText(
                                        context,
                                        if (annInput.isBlank()) "已清空群公告" else "群公告已发布",
                                        Toast.LENGTH_SHORT,
                                    ).show()
                                    showAnnouncementDialog = false
                                }.onFailure { err ->
                                    Toast.makeText(
                                        context,
                                        ErrorHumanizer.humanize(err, "发布群公告失败"),
                                        Toast.LENGTH_SHORT,
                                    ).show()
                                }
                                isBusy = false
                                confirmStep = false
                            }
                        },
                    ) { Text(if (isBusy) "发布中…" else "确认") }
                },
                dismissButton = {
                    TextButton(enabled = !isBusy, onClick = { confirmStep = false }) { Text("返回编辑") }
                },
            )
        }
    }

    removeTargetUid?.let { targetUid ->
        val targetPeer = peersById[targetUid]
        val targetName = targetPeer?.let { it.remark.ifBlank { it.displayName } } ?: targetUid.take(6)
        AlertDialog(
            onDismissRequest = { if (!isBusy) removeTargetUid = null },
            title = { Text("移除群成员") },
            text = { Text("确认将「$targetName」移出当前群聊？移除后对方将不再接收新消息。") },
            confirmButton = {
                TextButton(
                    enabled = !isBusy,
                    onClick = {
                        isBusy = true
                        scope.launch {
                            ReteEngineHolder.updateGroupMembers(
                                groupId = groupDetail.groupId,
                                removeUserIds = listOf(targetUid),
                            ).onSuccess { updated ->
                                onGroupUpdated(updated)
                                Toast.makeText(context, "已移除 $targetName", Toast.LENGTH_SHORT).show()
                                removeTargetUid = null
                            }.onFailure { err ->
                                Toast.makeText(
                                    context,
                                    ErrorHumanizer.humanize(err, "移除失败，请重试"),
                                    Toast.LENGTH_SHORT,
                                ).show()
                            }
                            isBusy = false
                        }
                    },
                ) {
                    Text("确认移除", color = MaterialTheme.reteColors.statusBusyText)
                }
            },
            dismissButton = {
                TextButton(enabled = !isBusy, onClick = { removeTargetUid = null }) { Text("取消") }
            },
        )
    }

    if (showInviteSheet) {
        val currentMemberSet = groupDetail.memberUserIds.toSet()
        val candidates = remember(uiState.peers, currentMemberSet) {
            uiState.peers.filter { !it.isSelf && !it.isBlocked && it.userId !in currentMemberSet }
                .sortedWith(compareByDescending<FfiPeerInfo> { it.isOnline }.thenBy { it.remark.ifBlank { it.displayName } })
        }
        InviteMembersSheet(
            candidates = candidates,
            onDismiss = { showInviteSheet = false },
            onConfirmInvite = { selectedIds ->
                isBusy = true
                scope.launch {
                    ReteEngineHolder.updateGroupMembers(
                        groupId = groupDetail.groupId,
                        addUserIds = selectedIds,
                    ).onSuccess { updated ->
                        onGroupUpdated(updated)
                        Toast.makeText(context, "已邀请 ${selectedIds.size} 位成员", Toast.LENGTH_SHORT).show()
                        showInviteSheet = false
                    }.onFailure { err ->
                        Toast.makeText(
                            context,
                            ErrorHumanizer.humanize(err, "邀请失败，请重试"),
                            Toast.LENGTH_SHORT,
                        ).show()
                    }
                    isBusy = false
                }
            },
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun InviteMembersSheet(
    candidates: List<FfiPeerInfo>,
    onDismiss: () -> Unit,
    onConfirmInvite: (List<String>) -> Unit,
) {
    var searchQuery by remember { mutableStateOf("") }
    var selectedIds by remember { mutableStateOf<Set<String>>(emptySet()) }
    var submitting by remember { mutableStateOf(false) }

    val filtered = remember(candidates, searchQuery) {
        val q = searchQuery.trim().lowercase()
        if (q.isEmpty()) candidates else {
            candidates.filter {
                it.displayName.lowercase().contains(q) ||
                    it.remark.lowercase().contains(q) ||
                    it.department.lowercase().contains(q)
            }
        }
    }

    ModalBottomSheet(
        onDismissRequest = { if (!submitting) onDismiss() },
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
            Text("邀请群成员", style = MaterialTheme.typography.titleLarge)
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
                modifier = Modifier.fillMaxWidth(),
            )
            if (filtered.isEmpty()) {
                Text(
                    text = if (candidates.isEmpty()) "通讯录中的同事已全部在群内" else "未找到匹配同事",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(vertical = 16.dp),
                )
            } else {
                LazyColumn(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = 280.dp),
                ) {
                    items(filtered, key = { it.userId }) { peer ->
                        val checked = peer.userId in selectedIds
                        val name = peer.remark.ifBlank { peer.displayName }
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable(enabled = !submitting) {
                                    selectedIds = if (checked) selectedIds - peer.userId else selectedIds + peer.userId
                                }
                                .padding(vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Checkbox(
                                checked = checked,
                                onCheckedChange = { c ->
                                    selectedIds = if (c) selectedIds + peer.userId else selectedIds - peer.userId
                                },
                                enabled = !submitting,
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
                                Text(name, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text(
                                    text = presenceLabel(peer.isOnline, peer.presence),
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                    }
                }
            }
            Button(
                enabled = !submitting && selectedIds.isNotEmpty(),
                onClick = {
                    submitting = true
                    onConfirmInvite(selectedIds.toList())
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text("确认邀请（${selectedIds.size} 人）")
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ConversationMediaCalendarSheet(
    convId: String,
    onDismiss: () -> Unit,
    onOpenImage: (path: String, title: String) -> Unit,
    onJumpToDate: (year: Int, month: Int, day: Int) -> Unit,
) {
    var selectedTab by remember { mutableIntStateOf(0) } // 0 = media, 1 = calendar

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(bottom = 16.dp),
        ) {
            Text(
                text = "文件与聊天记录",
                style = MaterialTheme.typography.titleLarge,
                modifier = Modifier.padding(horizontal = 20.dp, vertical = 4.dp),
            )
            SecondaryTabRow(
                selectedTabIndex = selectedTab,
                containerColor = MaterialTheme.colorScheme.surface,
            ) {
                Tab(
                    selected = selectedTab == 0,
                    onClick = { selectedTab = 0 },
                    text = { Text("图片 / 文件", maxLines = 1) },
                )
                Tab(
                    selected = selectedTab == 1,
                    onClick = { selectedTab = 1 },
                    text = { Text("按日期查找", maxLines = 1) },
                )
            }
            HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)

            if (selectedTab == 0) {
                MediaWallTabContent(
                    convId = convId,
                    onOpenImage = onOpenImage,
                )
            } else {
                CalendarJumpTabContent(
                    convId = convId,
                    onSelectDay = { year, month, day ->
                        onJumpToDate(year, month, day)
                    },
                )
            }
        }
    }
}

@Composable
private fun MediaWallTabContent(
    convId: String,
    onOpenImage: (path: String, title: String) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var kind by remember { mutableStateOf(FfiMediaKindFilter.IMAGES) }
    var items by remember { mutableStateOf<List<FfiMediaItem>>(emptyList()) }
    var loading by remember { mutableStateOf(true) }
    var busyTransferIds by remember { mutableStateOf<Set<String>>(emptySet()) }
    var reloadNonce by remember { mutableIntStateOf(0) }

    LaunchedEffect(convId, kind, reloadNonce) {
        loading = true
        items = ReteEngineHolder.queryConversationMedia(convId, kind, limit = 120u, offset = 0u)
            .getOrDefault(emptyList())
        loading = false
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .height(420.dp)
            .padding(horizontal = 16.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilterChip(
                selected = kind == FfiMediaKindFilter.IMAGES,
                onClick = { kind = FfiMediaKindFilter.IMAGES },
                label = { Text("图片") },
                colors = FilterChipDefaults.filterChipColors(
                    selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                    selectedLabelColor = MaterialTheme.reteColors.brandText,
                ),
            )
            FilterChip(
                selected = kind == FfiMediaKindFilter.FILES,
                onClick = { kind = FfiMediaKindFilter.FILES },
                label = { Text("文件") },
                colors = FilterChipDefaults.filterChipColors(
                    selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                    selectedLabelColor = MaterialTheme.reteColors.brandText,
                ),
            )
        }

        when {
            loading -> {
                Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(24.dp),
                        strokeWidth = 2.dp,
                        color = MaterialTheme.colorScheme.primary,
                    )
                }
            }

            items.isEmpty() -> {
                EmptyStateView(
                    icon = if (kind == FfiMediaKindFilter.IMAGES) Icons.Rounded.Image else Icons.Rounded.Description,
                    title = if (kind == FfiMediaKindFilter.IMAGES) "暂无图片记录" else "暂无文件记录",
                    subtitle = "本会话中收发过的内容会自动汇总到这里。",
                )
            }

            kind == FfiMediaKindFilter.IMAGES -> {
                LazyVerticalGrid(
                    columns = GridCells.Fixed(3),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                    modifier = Modifier.fillMaxSize(),
                ) {
                    items(items, key = { it.transfer.transferId }) { item ->
                        val tr = item.transfer
                        val isBusy = tr.transferId in busyTransferIds
                        MediaImageGridTile(
                            item = item,
                            busy = isBusy,
                            onOpen = { path -> onOpenImage(path, tr.fileName) },
                            onPull = {
                                if (isBusy) return@MediaImageGridTile
                                busyTransferIds = busyTransferIds + tr.transferId
                                scope.launch {
                                    ReteEngineHolder.acceptIncomingFile(tr.transferId)
                                        .onSuccess {
                                            Toast.makeText(context, "已开始下载图片", Toast.LENGTH_SHORT).show()
                                            reloadNonce++
                                        }
                                        .onFailure { err ->
                                            Toast.makeText(
                                                context,
                                                ErrorHumanizer.humanize(err, "下载失败"),
                                                Toast.LENGTH_SHORT,
                                            ).show()
                                        }
                                    busyTransferIds = busyTransferIds - tr.transferId
                                }
                            },
                        )
                    }
                }
            }

            else -> {
                LazyColumn(
                    modifier = Modifier.fillMaxSize(),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    items(items, key = { it.transfer.transferId }) { item ->
                        val tr = item.transfer
                        val isDone = tr.state == FfiTransferState.DONE && tr.localPath.isNotBlank()
                        val isPending = tr.state == FfiTransferState.PENDING_MANUAL
                        val isBusy = tr.transferId in busyTransferIds
                        SectionCard {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clickable(enabled = isDone) {
                                        FileUriHelper.openFileWithSystemApp(context, tr.localPath)
                                            .onFailure { err ->
                                                Toast.makeText(
                                                    context,
                                                    ErrorHumanizer.humanize(err, "无法打开文件"),
                                                    Toast.LENGTH_SHORT,
                                                ).show()
                                            }
                                    }
                                    .padding(horizontal = 12.dp, vertical = 10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Surface(
                                    shape = RoundedCornerShape(8.dp),
                                    color = MaterialTheme.colorScheme.primaryContainer,
                                    modifier = Modifier.size(36.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.Description,
                                        contentDescription = null,
                                        tint = MaterialTheme.colorScheme.primary,
                                        modifier = Modifier.padding(8.dp),
                                    )
                                }
                                Spacer(modifier = Modifier.width(10.dp))
                                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                    Text(
                                        text = tr.fileName,
                                        style = MaterialTheme.typography.titleSmall,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Text(
                                        text = "${formatBytes(tr.totalSize.toLong().coerceAtLeast(0L))} · ${formatShortTime(item.createdAtMs)}",
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                                when {
                                    isDone -> Icon(
                                        imageVector = Icons.Rounded.FolderOpen,
                                        contentDescription = "打开文件",
                                        tint = MaterialTheme.colorScheme.primary,
                                        modifier = Modifier.size(18.dp),
                                    )
                                    isPending -> TextButton(
                                        enabled = !isBusy,
                                        onClick = {
                                            busyTransferIds = busyTransferIds + tr.transferId
                                            scope.launch {
                                                ReteEngineHolder.acceptIncomingFile(tr.transferId)
                                                    .onSuccess {
                                                        Toast.makeText(context, "已开始下载", Toast.LENGTH_SHORT).show()
                                                        reloadNonce++
                                                    }
                                                    .onFailure { err ->
                                                        Toast.makeText(
                                                            context,
                                                            ErrorHumanizer.humanize(err, "下载失败"),
                                                            Toast.LENGTH_SHORT,
                                                        ).show()
                                                    }
                                                busyTransferIds = busyTransferIds - tr.transferId
                                            }
                                        },
                                    ) { Text("下载") }
                                    else -> Text(
                                        text = when (tr.state) {
                                            FfiTransferState.TRANSFERRING -> "传输中"
                                            FfiTransferState.PAUSED -> "已暂停"
                                            FfiTransferState.FAILED -> "已中断"
                                            FfiTransferState.CANCELED -> "已取消"
                                            else -> "未就绪"
                                        },
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun MediaImageGridTile(
    item: FfiMediaItem,
    busy: Boolean,
    onOpen: (String) -> Unit,
    onPull: () -> Unit,
) {
    val tr = item.transfer
    val path = tr.localPath.takeIf { tr.state == FfiTransferState.DONE && it.isNotBlank() }
    var bmp by remember(path) { mutableStateOf<Bitmap?>(null) }
    var loaded by remember(path) { mutableStateOf(path == null) }

    LaunchedEffect(path) {
        if (path == null) {
            bmp = null
            loaded = true
            return@LaunchedEffect
        }
        loaded = false
        bmp = withContext(Dispatchers.IO) {
            if (File(path).isFile) SafeBitmapLoader.loadThumbnail(path, maxDimPx = 384) else null
        }
        loaded = true
    }

    Box(
        modifier = Modifier
            .aspectRatio(1f)
            .clip(RoundedCornerShape(8.dp))
            .background(MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.65f))
            .clickable(enabled = !busy && (bmp != null || tr.state == FfiTransferState.PENDING_MANUAL)) {
                if (bmp != null && path != null) {
                    onOpen(path)
                } else if (tr.state == FfiTransferState.PENDING_MANUAL) {
                    onPull()
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        val bitmap = bmp
        when {
            bitmap != null -> {
                val img = remember(bitmap) { bitmap.asImageBitmap() }
                Image(
                    bitmap = img,
                    contentDescription = tr.fileName,
                    contentScale = ContentScale.Crop,
                    modifier = Modifier.fillMaxSize(),
                )
            }
            !loaded -> CircularProgressIndicator(
                modifier = Modifier.size(18.dp),
                strokeWidth = 2.dp,
                color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f),
            )
            tr.state == FfiTransferState.PENDING_MANUAL -> Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Download,
                    contentDescription = "下载图片",
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(20.dp),
                )
                Text("下载", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.primary)
            }
            else -> Icon(
                imageVector = Icons.Rounded.BrokenImage,
                contentDescription = "图片不可用",
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(20.dp),
            )
        }
    }
}

private val WEEKDAY_HEADERS = listOf("一", "二", "三", "四", "五", "六", "日")

@Composable
private fun CalendarJumpTabContent(
    convId: String,
    onSelectDay: (year: Int, month: Int, day: Int) -> Unit,
) {
    val today = remember { LocalDate.now() }
    var displayYear by remember { mutableIntStateOf(today.year) }
    var displayMonth by remember { mutableIntStateOf(today.monthValue) }
    var activeDays by remember { mutableStateOf<Set<Int>>(emptySet()) }
    var loading by remember { mutableStateOf(true) }

    val grid = remember(displayYear, displayMonth) {
        buildCalendarMonthGrid(displayYear, displayMonth)
    }
    val tzOffsetMinutes = remember { localTzOffsetMinutes() }

    LaunchedEffect(convId, displayYear, displayMonth) {
        loading = true
        activeDays = ReteEngineHolder.listActiveDatesInMonth(
            convId = convId,
            year = displayYear,
            month = displayMonth,
            tzOffsetMinutes = tzOffsetMinutes,
        ).getOrDefault(emptyList()).map { it.toInt() }.toSet()
        loading = false
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 340.dp)
            .padding(horizontal = 20.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            IconButton(
                onClick = {
                    val (y, m) = shiftYearMonth(displayYear, displayMonth, -1)
                    displayYear = y
                    displayMonth = m
                },
            ) {
                Icon(Icons.AutoMirrored.Rounded.KeyboardArrowLeft, contentDescription = "上个月")
            }
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.CalendarMonth,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(18.dp),
                )
                Text(
                    text = "${displayYear}年${displayMonth}月",
                    style = MaterialTheme.typography.titleMedium,
                )
            }
            val canGoNext = displayYear < today.year || (displayYear == today.year && displayMonth < today.monthValue)
            IconButton(
                enabled = canGoNext,
                onClick = {
                    val (y, m) = shiftYearMonth(displayYear, displayMonth, 1)
                    displayYear = y
                    displayMonth = m
                },
            ) {
                Icon(
                    imageVector = Icons.AutoMirrored.Rounded.KeyboardArrowRight,
                    contentDescription = "下个月",
                )
            }
        }

        // Weekday header
        Row(modifier = Modifier.fillMaxWidth()) {
            WEEKDAY_HEADERS.forEach { label ->
                Text(
                    text = label,
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.weight(1f),
                )
            }
        }

        if (loading) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(220.dp),
                contentAlignment = Alignment.Center,
            ) {
                CircularProgressIndicator(
                    modifier = Modifier.size(22.dp),
                    strokeWidth = 2.dp,
                    color = MaterialTheme.colorScheme.primary,
                )
            }
        } else {
            val rowCount = grid.totalCells / 7
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                for (row in 0 until rowCount) {
                    Row(modifier = Modifier.fillMaxWidth()) {
                        for (col in 0 until 7) {
                            val cellIndex = row * 7 + col
                            val dayNum = cellIndex - grid.leadingBlanks + 1
                            val isValidDay = dayNum in 1..grid.daysInMonth
                            val hasMessages = isValidDay && dayNum in activeDays
                            val isToday = isValidDay &&
                                displayYear == today.year &&
                                displayMonth == today.monthValue &&
                                dayNum == today.dayOfMonth

                            Box(
                                modifier = Modifier
                                    .weight(1f)
                                    .aspectRatio(1.1f)
                                    .padding(2.dp)
                                    .clip(CircleShape)
                                    .background(
                                        if (hasMessages) {
                                            MaterialTheme.colorScheme.primaryContainer
                                        } else {
                                            MaterialTheme.colorScheme.surface
                                        },
                                    )
                                    .then(
                                        if (isToday) {
                                            Modifier.border(
                                                BorderStroke(1.dp, MaterialTheme.colorScheme.primary),
                                                CircleShape,
                                            )
                                        } else {
                                            Modifier
                                        },
                                    )
                                    .clickable(enabled = hasMessages) {
                                        onSelectDay(displayYear, displayMonth, dayNum)
                                    },
                                contentAlignment = Alignment.Center,
                            ) {
                                if (isValidDay) {
                                    Column(
                                        horizontalAlignment = Alignment.CenterHorizontally,
                                        verticalArrangement = Arrangement.Center,
                                    ) {
                                        Text(
                                            text = dayNum.toString(),
                                            style = MaterialTheme.typography.bodySmall,
                                            fontWeight = if (hasMessages) FontWeight.SemiBold else FontWeight.Normal,
                                            color = when {
                                                hasMessages -> MaterialTheme.reteColors.brandText
                                                isToday -> MaterialTheme.colorScheme.primary
                                                else -> MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.5f)
                                            },
                                        )
                                        if (hasMessages) {
                                            Box(
                                                modifier = Modifier
                                                    .size(4.dp)
                                                    .clip(CircleShape)
                                                    .background(MaterialTheme.colorScheme.primary),
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Text(
                text = if (activeDays.isEmpty()) {
                    "本月暂无聊天记录，可切换上个月查看。"
                } else {
                    "本月共有 ${activeDays.size} 天有消息记录，点击高亮日期即可定位当天首条消息。"
                },
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 4.dp),
            )
        }
    }
}
