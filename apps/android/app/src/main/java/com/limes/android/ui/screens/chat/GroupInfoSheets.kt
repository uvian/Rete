package com.limes.android.ui.screens.chat

import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Campaign
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.PersonAdd
import androidx.compose.material.icons.rounded.PersonRemove
import androidx.compose.material.icons.rounded.PhotoCamera
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.ffi.FfiGroupDetail
import com.limes.android.ffi.FfiMessage
import com.limes.android.ffi.FfiPeerInfo
import com.limes.android.ffi.FfiPresenceStatus
import com.limes.android.ui.components.AvatarBadge
import com.limes.android.ui.components.ColleagueMultiPickerList
import com.limes.android.ui.components.ConversationPickerItem
import com.limes.android.ui.components.ConversationPickerList
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.SafeBitmapLoader
import com.limes.android.ui.components.SectionCard
import com.limes.android.ui.components.presenceLabel
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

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
    var showEditProfileDialog by remember { mutableStateOf(false) }
    var showAnnouncementDialog by remember { mutableStateOf(false) }
    var showInviteSheet by remember { mutableStateOf(false) }
    var removeTargetUid by remember { mutableStateOf<String?>(null) }

    val groupAvatarPicker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.PickVisualMedia(),
    ) { uri ->
        if (uri == null || isBusy || !isOwner) return@rememberLauncherForActivityResult
        isBusy = true
        scope.launch {
            val encoded = withContext(Dispatchers.IO) {
                SafeBitmapLoader.encodeAvatarBytes(context, uri)
            }
            encoded.onSuccess { bytes ->
                ReteEngineHolder.updateGroupProfile(
                    groupId = groupDetail.groupId,
                    avatarBytes = bytes,
                ).onSuccess { updated ->
                    onGroupUpdated(updated)
                    Toast.makeText(context, "群头像已更新并同步", Toast.LENGTH_SHORT).show()
                }.onFailure { err ->
                    Toast.makeText(
                        context,
                        ErrorHumanizer.humanize(err, "更新群头像失败"),
                        Toast.LENGTH_SHORT,
                    ).show()
                }
            }.onFailure { err ->
                Toast.makeText(
                    context,
                    ErrorHumanizer.humanize(err, "读取群头像图片失败"),
                    Toast.LENGTH_SHORT,
                ).show()
            }
            isBusy = false
        }
    }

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
                .heightIn(max = 620.dp)
                .navigationBarsPadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                AvatarBadge(
                    name = groupDetail.title,
                    seed = groupDetail.convId,
                    size = 56.dp,
                    isGroup = true,
                    avatarHash = groupDetail.avatarHash,
                )
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = groupDetail.title,
                        style = MaterialTheme.typography.titleLarge,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = "${members.size} 位成员" + if (isOwner) " · 我是群主" else " · 仅群主可修改群资料",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                if (isOwner) {
                    IconButton(
                        enabled = !isBusy,
                        onClick = { showEditProfileDialog = true },
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Edit,
                            contentDescription = "编辑群资料",
                            tint = MaterialTheme.colorScheme.primary,
                        )
                    }
                }
            }

            // Group profile card (description + owner avatar actions)
            SectionCard {
                Column(
                    modifier = Modifier.padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Text("群描述", style = MaterialTheme.typography.titleSmall)
                        Text(
                            text = groupDetail.description.ifBlank {
                                if (isOwner) "暂无群描述，点击编辑按钮添加群简介。" else "暂无群描述"
                            },
                            style = MaterialTheme.typography.bodySmall,
                            color = if (groupDetail.description.isBlank()) {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            } else {
                                MaterialTheme.colorScheme.onSurface
                            },
                        )
                    }
                    if (isOwner) {
                        HorizontalDivider(
                            color = MaterialTheme.reteColors.subtleDivider,
                            thickness = 0.5.dp,
                        )
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            OutlinedButton(
                                enabled = !isBusy,
                                onClick = {
                                    groupAvatarPicker.launch(
                                        PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                                    )
                                },
                                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                                modifier = Modifier.height(34.dp),
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.PhotoCamera,
                                    contentDescription = null,
                                    modifier = Modifier.size(16.dp),
                                )
                                Spacer(modifier = Modifier.width(6.dp))
                                Text("更换头像", style = MaterialTheme.typography.labelMedium)
                            }
                            if (!groupDetail.avatarHash.isNullOrBlank()) {
                                OutlinedButton(
                                    enabled = !isBusy,
                                    onClick = {
                                        isBusy = true
                                        scope.launch {
                                            ReteEngineHolder.updateGroupProfile(
                                                groupId = groupDetail.groupId,
                                                clearAvatar = true,
                                            ).onSuccess { updated ->
                                                onGroupUpdated(updated)
                                                Toast.makeText(context, "已清除群头像", Toast.LENGTH_SHORT).show()
                                            }.onFailure { err ->
                                                Toast.makeText(
                                                    context,
                                                    ErrorHumanizer.humanize(err, "清除群头像失败"),
                                                    Toast.LENGTH_SHORT,
                                                ).show()
                                            }
                                            isBusy = false
                                        }
                                    },
                                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                                    modifier = Modifier.height(34.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.DeleteOutline,
                                        contentDescription = null,
                                        modifier = Modifier.size(16.dp),
                                    )
                                    Spacer(modifier = Modifier.width(6.dp))
                                    Text("清除头像", style = MaterialTheme.typography.labelMedium)
                                }
                            }
                            Spacer(modifier = Modifier.weight(1f))
                            TextButton(
                                enabled = !isBusy,
                                onClick = { showEditProfileDialog = true },
                                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                                modifier = Modifier.height(34.dp),
                            ) {
                                Text("编辑资料", style = MaterialTheme.typography.labelMedium)
                            }
                        }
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
                                    uiState.profile?.presence ?: FfiPresenceStatus.ONLINE
                                } else {
                                    peer?.presence ?: FfiPresenceStatus.AWAY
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

    if (showEditProfileDialog) {
        var nameInput by remember(groupDetail.title) { mutableStateOf(groupDetail.title) }
        var descInput by remember(groupDetail.description) { mutableStateOf(groupDetail.description) }
        val trimmedName = nameInput.trim()
        val trimmedDesc = descInput.trim()
        val nameBytes = trimmedName.toByteArray(Charsets.UTF_8).size
        val descBytes = trimmedDesc.toByteArray(Charsets.UTF_8).size
        val isValid = trimmedName.isNotEmpty() && nameBytes <= 64 && descBytes <= 512
        AlertDialog(
            onDismissRequest = { if (!isBusy) showEditProfileDialog = false },
            title = { Text("编辑群资料") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    OutlinedTextField(
                        value = nameInput,
                        onValueChange = { nameInput = it },
                        enabled = !isBusy,
                        label = { Text("群名称（$nameBytes/64 字节）") },
                        isError = trimmedName.isEmpty() || nameBytes > 64,
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = descInput,
                        onValueChange = { descInput = it },
                        enabled = !isBusy,
                        label = { Text("群描述（$descBytes/512 字节）") },
                        isError = descBytes > 512,
                        minLines = 3,
                        maxLines = 5,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            },
            confirmButton = {
                Button(
                    enabled = !isBusy && isValid,
                    onClick = {
                        val nameChanged = trimmedName != groupDetail.title
                        val descChanged = trimmedDesc != groupDetail.description
                        if (!nameChanged && !descChanged) {
                            showEditProfileDialog = false
                            return@Button
                        }
                        isBusy = true
                        scope.launch {
                            ReteEngineHolder.updateGroupProfile(
                                groupId = groupDetail.groupId,
                                name = if (nameChanged) trimmedName else null,
                                description = if (descChanged) trimmedDesc else null,
                            ).onSuccess { updated ->
                                onGroupUpdated(updated)
                                Toast.makeText(context, "群资料已更新并同步", Toast.LENGTH_SHORT).show()
                                showEditProfileDialog = false
                            }.onFailure { err ->
                                Toast.makeText(
                                    context,
                                    ErrorHumanizer.humanize(err, "更新群资料失败"),
                                    Toast.LENGTH_SHORT,
                                ).show()
                            }
                            isBusy = false
                        }
                    },
                ) { Text(if (isBusy) "保存中…" else "保存资料") }
            },
            dismissButton = {
                TextButton(enabled = !isBusy, onClick = { showEditProfileDialog = false }) { Text("取消") }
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
            ColleagueMultiPickerList(
                colleagues = candidates,
                selectedUserIds = selectedIds,
                onSelectionChange = { selectedIds = it },
                searchQuery = searchQuery,
                onSearchQueryChange = { searchQuery = it },
                searchPlaceholder = "搜索同事姓名或部门",
                emptyText = "通讯录中的同事已全部在群内",
                noMatchText = "未找到匹配同事",
                enabled = !submitting,
                showSelectAllOnline = false,
                showClearButton = false,
                showDepartmentInSubtitle = false,
                maxListHeight = 280.dp,
            )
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
