package com.limes.android.ui.components

import android.widget.Toast
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.InsertDriveFile
import androidx.compose.material.icons.automirrored.rounded.Notes
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.PushPin
import androidx.compose.material.icons.rounded.Search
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
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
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
import com.limes.android.core.EnginePhase
import com.limes.android.core.FileUriHelper
import com.limes.android.core.IncomingSharePayload
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.ffi.FfiConversationType
import com.limes.android.ffi.FfiPresenceStatus
import com.limes.android.ffi.FfiRouteKind
import com.limes.android.ui.screens.SELF_CONV_ID
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.io.File

private data class ShareTargetItem(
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

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ShareTargetSheet(
    payload: IncomingSharePayload,
    uiState: ReteUiState,
    onDismiss: () -> Unit,
    onSentOpenChat: (convId: String, title: String) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var searchQuery by remember { mutableStateOf("") }
    var sendingStatus by remember { mutableStateOf<String?>(null) }
    var firstFileName by remember(payload.id) { mutableStateOf<String?>(null) }

    LaunchedEffect(payload.id) {
        val firstUri = payload.streamUris.firstOrNull() ?: return@LaunchedEffect
        val resolved = withContext(Dispatchers.IO) {
            FileUriHelper.peekDisplayName(context, firstUri)
        }
        firstFileName = resolved
    }

    val targets = remember(uiState.conversations, uiState.peers, payload.hasFiles, searchQuery) {
        val peersById = uiState.peers.associateBy { it.userId }
        val result = mutableListOf<ShareTargetItem>()
        val seenConvIds = mutableSetOf<String>()

        // 1. Always pinned "My Devices (File Transfer Assistant)"
        result.add(
            ShareTargetItem(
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

        // 2. Recent conversations
        val recentConvs = uiState.conversations
            .filter { it.convId != SELF_CONV_ID && it.convId != "__limes_share_cabinet__" }
            .sortedWith(
                compareByDescending<com.limes.android.ffi.FfiConversation> { it.isPinned }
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
            val fileUnsupported = payload.hasFiles && isGroup
            val subtitle = when {
                fileUnsupported -> "群聊暂不支持直接分享文件"
                isGroup -> "最近群聊"
                peer?.isOnline == true -> peer.department.ifBlank { "最近联系人" }
                else -> "最近会话（对方当前离线）"
            }
            result.add(
                ShareTargetItem(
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
                    enabled = !fileUnsupported,
                ),
            )
            seenConvIds.add(conv.convId)
        }

        // 3. Remaining online contacts not already in recent conversations
        uiState.peers
            .filter { !it.isSelf && !it.isBlocked && it.isOnline }
            .sortedBy { it.remark.ifBlank { it.displayName } }
            .forEach { peer ->
                val convId = "dm:${peer.userId}"
                if (convId in seenConvIds) return@forEach
                result.add(
                    ShareTargetItem(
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

    fun sendToTarget(target: ShareTargetItem) {
        if (sendingStatus != null || !target.enabled) return
        sendingStatus = "正在准备发送…"
        scope.launch {
            val readyState = withTimeoutOrNull(8_000L) {
                ReteEngineHolder.uiState.first {
                    it.phase == EnginePhase.Running || it.phase == EnginePhase.Error
                }
            }
            if (readyState == null || readyState.phase != EnginePhase.Running) {
                sendingStatus = null
                Toast.makeText(context, "核心引擎尚未就绪，请稍后再试", Toast.LENGTH_LONG).show()
                return@launch
            }

            val totalCount = payload.streamUris.size + if (payload.hasText) 1 else 0
            var doneCount = 0
            var failedCount = 0
            var firstError: String? = null

            for ((index, uri) in payload.streamUris.withIndex()) {
                currentCoroutineContext().ensureActive()
                sendingStatus = "正在处理并发送文件（${index + 1}/$totalCount）…"
                val copyRes = withContext(Dispatchers.IO) {
                    FileUriHelper.copyUriToCache(context, uri)
                }
                val copyErr = copyRes.exceptionOrNull()
                if (copyErr is CancellationException) throw copyErr
                val copiedFile: File? = copyRes.getOrNull()
                if (copiedFile == null) {
                    failedCount++
                    if (firstError == null) {
                        firstError = copyErr?.message ?: "无法读取共享文件"
                    }
                    continue
                }
                ReteEngineHolder.sendFile(target.convId, copiedFile.absolutePath)
                    .onSuccess { doneCount++ }
                    .onFailure { err ->
                        failedCount++
                        if (firstError == null) firstError = err.message ?: "文件发送失败"
                        // Clean up unreferenced cache copy when enqueue fails immediately.
                        withContext(Dispatchers.IO) {
                            runCatching { copiedFile.delete() }
                        }
                    }
            }

            val shareText = payload.text
            if (!shareText.isNullOrBlank()) {
                sendingStatus = "正在发送文本消息…"
                ReteEngineHolder.sendText(target.convId, shareText, null)
                    .onSuccess { doneCount++ }
                    .onFailure { err ->
                        failedCount++
                        if (firstError == null) firstError = err.message ?: "文本发送失败"
                    }
            }

            sendingStatus = null
            val tip = when {
                failedCount == 0 -> "已发送 $doneCount 项至 ${target.title}"
                doneCount > 0 -> "已发送 $doneCount 项，$failedCount 项失败（${firstError.orEmpty()}）"
                else -> firstError ?: "发送失败"
            }
            Toast.makeText(context, tip, if (failedCount == 0) Toast.LENGTH_SHORT else Toast.LENGTH_LONG).show()
            if (doneCount > 0) {
                onSentOpenChat(target.convId, target.title)
            }
        }
    }

    ModalBottomSheet(
        onDismissRequest = { if (sendingStatus == null) onDismiss() },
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
            Text(
                text = "选择发送目标",
                style = MaterialTheme.typography.titleLarge,
            )

            // Share content preview card
            SectionCard {
                Row(
                    modifier = Modifier.padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Surface(
                        shape = RoundedCornerShape(10.dp),
                        color = MaterialTheme.colorScheme.primaryContainer,
                        modifier = Modifier.size(38.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Icon(
                                imageVector = if (payload.hasFiles) {
                                    Icons.AutoMirrored.Rounded.InsertDriveFile
                                } else {
                                    Icons.AutoMirrored.Rounded.Notes
                                },
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.primary,
                                modifier = Modifier.size(20.dp),
                            )
                        }
                    }
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        val headline = when {
                            payload.streamUris.size > 1 -> "待发送 ${payload.streamUris.size} 个文件"
                            payload.streamUris.size == 1 -> firstFileName ?: "待发送 1 个文件"
                            else -> "待发送文本内容"
                        }
                        Text(
                            text = headline,
                            style = MaterialTheme.typography.titleSmall,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        val detail = when {
                            payload.hasText -> payload.text.orEmpty().replace('\n', ' ').trim()
                            payload.streamUris.size > 1 && firstFileName != null -> "首个文件：$firstFileName 等"
                            else -> "将安全拷贝至本地缓存后通过局域网直传"
                        }
                        Text(
                            text = detail,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }

            if (sendingStatus != null) {
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = MaterialTheme.colorScheme.surfaceVariant,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(18.dp),
                            strokeWidth = 2.dp,
                            color = MaterialTheme.colorScheme.primary,
                        )
                        Text(
                            text = sendingStatus.orEmpty(),
                            style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                }
            }

            OutlinedTextField(
                value = searchQuery,
                onValueChange = { searchQuery = it },
                enabled = sendingStatus == null,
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
                        IconButton(onClick = { searchQuery = "" }) {
                            Icon(Icons.Rounded.Close, contentDescription = "清除", modifier = Modifier.size(18.dp))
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

            LazyColumn(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 120.dp, max = 380.dp),
            ) {
                items(targets, key = { it.convId }) { item ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable(enabled = item.enabled && sendingStatus == null) {
                                sendToTarget(item)
                            }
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
