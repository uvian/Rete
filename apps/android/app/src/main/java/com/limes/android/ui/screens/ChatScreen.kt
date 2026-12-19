package com.limes.android.ui.screens

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.BitmapFactory
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.InsertDriveFile
import androidx.compose.material.icons.automirrored.rounded.Reply
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material.icons.automirrored.rounded.Undo
import androidx.compose.material.icons.rounded.AddCircleOutline
import androidx.compose.material.icons.rounded.Campaign
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material.icons.rounded.NotificationsActive
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.core.CardParser
import com.limes.android.core.CollabCard
import com.limes.android.core.FileUriHelper
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.ffi.FfiCoreEvent
import com.limes.android.ffi.FfiGroupDetail
import com.limes.android.ffi.FfiGroupReadStatus
import com.limes.android.ffi.FfiMessage
import com.limes.android.ffi.FfiMessageReaction
import com.limes.android.ffi.FfiMessageStatus
import com.limes.android.ffi.FfiMessageType
import com.limes.android.ffi.FfiPeerInfo
import com.limes.android.ffi.FfiRouteKind
import com.limes.android.ffi.FfiTransfer
import com.limes.android.ffi.FfiTransferState
import com.limes.android.ui.components.AvatarBadge
import com.limes.android.ui.components.ImageViewerDialog
import com.limes.android.ui.components.RouteChip
import com.limes.android.ui.components.formatBytes
import com.limes.android.ui.components.formatClockTime
import com.limes.android.ui.components.formatDateDivider
import com.limes.android.ui.components.isSameCalendarDay
import com.limes.android.ui.components.presenceLabel
import com.limes.android.ui.theme.StatusAway
import com.limes.android.ui.theme.StatusBusy
import com.limes.android.ui.theme.StatusOnline
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private val QUICK_REACTIONS = listOf("👍", "❤️", "👌", "🎉", "😄")

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ChatScreen(
    convId: String,
    initialTitle: String,
    uiState: ReteUiState,
    onBack: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val listState = rememberLazyListState()

    val isSelfChat = convId == SELF_CONV_ID
    val isGroup = convId.startsWith("grp:")
    val groupId = if (isGroup) convId.removePrefix("grp:") else null
    val peerUid = if (convId.startsWith("dm:")) convId.removePrefix("dm:") else null
    val selfUid = uiState.profile?.userId.orEmpty()

    val peersById = remember(uiState.peers) { uiState.peers.associateBy { it.userId } }
    val activePeer = peerUid?.let { peersById[it] }
    val transfersByMsgId = remember(uiState.transfers) {
        uiState.transfers.associateBy { it.msgId }
    }

    var messages by remember(convId) { mutableStateOf<List<FfiMessage>>(emptyList()) }
    var reactionsByMsgId by remember(convId) { mutableStateOf<Map<String, List<FfiMessageReaction>>>(emptyMap()) }
    var groupReadCountByMsgId by remember(convId) { mutableStateOf<Map<String, Int>>(emptyMap()) }
    var groupDetail by remember(convId) { mutableStateOf<FfiGroupDetail?>(null) }
    var inputText by remember { mutableStateOf("") }
    var replyTarget by remember { mutableStateOf<FfiMessage?>(null) }
    var actionTarget by remember { mutableStateOf<FfiMessage?>(null) }
    var showAttachmentSheet by remember { mutableStateOf(false) }
    var showNudgeDialog by remember { mutableStateOf(false) }
    var viewerImage by remember { mutableStateOf<Pair<String, String>?>(null) }
    var groupReadSheet by remember { mutableStateOf<FfiGroupReadStatus?>(null) }
    var announcementExpanded by remember { mutableStateOf(false) }

    val messagesById = remember(messages) { messages.associateBy { it.msgId } }

    suspend fun reloadMessages() {
        val loaded = ReteEngineHolder.loadMessages(convId, 200u)
        messages = loaded
        val ids = loaded.map { it.msgId }
        val rxns = ReteEngineHolder.loadReactions(ids)
        reactionsByMsgId = rxns.filter { !it.removed }.groupBy { it.msgId }
        if (groupId != null) {
            groupDetail = ReteEngineHolder.loadGroupDetail(groupId)
            val myGroupMsgIds = loaded
                .filter { it.senderUid == selfUid && it.msgType != FfiMessageType.SYSTEM && it.status != FfiMessageStatus.RECALLED }
                .takeLast(30)
                .map { it.msgId }
            val counts = buildMap {
                myGroupMsgIds.forEach { mid ->
                    ReteEngineHolder.loadGroupReadStatus(groupId, mid).getOrNull()?.let { st ->
                        put(mid, st.readCount.toInt())
                    }
                }
            }
            groupReadCountByMsgId = counts
        }
        ReteEngineHolder.markConversationRead(convId)
    }

    LaunchedEffect(convId) {
        reloadMessages()
    }

    // Live updates from core event stream
    LaunchedEffect(convId) {
        ReteEngineHolder.events.collect { ev ->
            when (ev) {
                is FfiCoreEvent.MessageReceived -> if (ev.message.convId == convId) reloadMessages()
                is FfiCoreEvent.MessageStatusUpdated -> if (ev.convId == convId) reloadMessages()
                is FfiCoreEvent.MessageRecalled -> if (ev.convId == convId) reloadMessages()
                is FfiCoreEvent.MessageReactionUpdated -> if (ev.convId == convId) reloadMessages()
                is FfiCoreEvent.ReadReceiptReceived -> if (ev.convId == convId) reloadMessages()
                is FfiCoreEvent.CardUpdated -> if (ev.convId == convId) reloadMessages()
                is FfiCoreEvent.GroupUpdated -> if (ev.groupId == groupId) reloadMessages()
                is FfiCoreEvent.GroupAnnouncementUpdated -> if (ev.groupId == groupId) reloadMessages()
                is FfiCoreEvent.FileOfferPending,
                is FfiCoreEvent.FileTransferCompleted,
                is FfiCoreEvent.FileTransferFailed,
                -> ReteEngineHolder.refreshTransfersAsync()
                else -> Unit
            }
        }
    }

    // Smooth auto-scroll on new messages
    LaunchedEffect(messages.size) {
        if (messages.isNotEmpty()) {
            listState.animateScrollToItem(messages.lastIndex)
        }
    }

    // Android Photo Picker & SAF document picker -> safe copy to cache -> sendFile
    fun handlePickedUri(uri: android.net.Uri) {
        scope.launch {
            val copyRes = withContext(Dispatchers.IO) { FileUriHelper.copyUriToCache(context, uri) }
            copyRes.onSuccess { cachedFile ->
                ReteEngineHolder.sendFile(convId, cachedFile.absolutePath)
                    .onSuccess {
                        reloadMessages()
                        Toast.makeText(context, "已加入发送队列：${cachedFile.name}", Toast.LENGTH_SHORT).show()
                    }
                    .onFailure { err ->
                        Toast.makeText(context, err.message ?: "发送文件失败", Toast.LENGTH_LONG).show()
                    }
            }.onFailure { err ->
                Toast.makeText(context, err.message ?: "读取文件失败", Toast.LENGTH_SHORT).show()
            }
        }
    }

    val photoPicker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.PickVisualMedia(),
    ) { uri -> uri?.let(::handlePickedUri) }

    val filePicker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocument(),
    ) { uri -> uri?.let(::handlePickedUri) }

    val headerTitle = when {
        isSelfChat -> "我的设备（文件传输助手）"
        isGroup -> groupDetail?.title ?: initialTitle
        activePeer != null -> activePeer.remark.ifBlank { activePeer.displayName }
        else -> initialTitle
    }

    Scaffold(
        topBar = {
            Column(modifier = Modifier.background(MaterialTheme.colorScheme.surface)) {
                TopAppBar(
                    navigationIcon = {
                        IconButton(onClick = onBack) {
                            Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "返回")
                        }
                    },
                    title = {
                        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                Text(
                                    text = headerTitle,
                                    style = MaterialTheme.typography.titleMedium,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f, fill = false),
                                )
                                if (activePeer != null && activePeer.routeKind != FfiRouteKind.OFFLINE) {
                                    RouteChip(routeKind = activePeer.routeKind)
                                }
                            }
                            val subtitle = when {
                                isSelfChat -> "同账号设备间离线直传"
                                isGroup -> "${groupDetail?.memberUserIds?.size ?: 0} 位成员"
                                activePeer != null -> {
                                    val st = presenceLabel(activePeer.isOnline, activePeer.presence)
                                    val sig = activePeer.statusText.takeIf { it.isNotBlank() }
                                    if (sig != null) "$st · $sig" else st
                                }
                                else -> "局域网会话"
                            }
                            Text(
                                text = subtitle,
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    },
                    actions = {
                        if (activePeer != null && activePeer.isOnline && !activePeer.isBlocked) {
                            IconButton(onClick = { showNudgeDialog = true }) {
                                Icon(
                                    imageVector = Icons.Rounded.NotificationsActive,
                                    contentDescription = "震动呼唤",
                                    tint = MaterialTheme.colorScheme.primary,
                                )
                            }
                        }
                    },
                    colors = TopAppBarDefaults.topAppBarColors(
                        containerColor = MaterialTheme.colorScheme.surface,
                    ),
                )
                HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)

                // Group pinned announcement banner
                val announcement = groupDetail?.announcement.orEmpty()
                if (isGroup && announcement.isNotBlank()) {
                    Surface(
                        color = MaterialTheme.reteColors.bannerBg,
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable { announcementExpanded = !announcementExpanded },
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.Top,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Campaign,
                                contentDescription = "群公告",
                                tint = MaterialTheme.reteColors.bannerFg,
                                modifier = Modifier.size(18.dp),
                            )
                            Text(
                                text = announcement,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.reteColors.bannerFg,
                                maxLines = if (announcementExpanded) 10 else 2,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }
                    HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
                }

                // Peer offline notice banner
                if (activePeer != null && !activePeer.isOnline && activePeer.offlineNotice.isNotBlank()) {
                    Surface(
                        color = MaterialTheme.reteColors.bannerBg,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text(
                            text = "对方当前离线：${activePeer.offlineNotice}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.reteColors.bannerFg,
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                        )
                    }
                    HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
                }
            }
        },
        bottomBar = {
            ChatComposerBar(
                text = inputText,
                onTextChange = { inputText = it },
                replyTarget = replyTarget,
                replySenderName = replyTarget?.let { r ->
                    if (r.senderUid == selfUid) "我" else peersById[r.senderUid]?.let { it.remark.ifBlank { it.displayName } } ?: "同事"
                },
                onClearReply = { replyTarget = null },
                onOpenAttachments = { showAttachmentSheet = true },
                onSend = {
                    val trimmed = inputText.trim()
                    if (trimmed.isEmpty()) return@ChatComposerBar
                    val replyId = replyTarget?.msgId
                    inputText = ""
                    replyTarget = null
                    scope.launch {
                        ReteEngineHolder.sendText(convId, trimmed, replyId)
                            .onSuccess { res ->
                                reloadMessages()
                                if (res.queuedOffline) {
                                    Toast.makeText(context, "对方离线，消息已暂存待送达", Toast.LENGTH_SHORT).show()
                                }
                            }
                            .onFailure { err ->
                                Toast.makeText(context, err.message ?: "发送失败", Toast.LENGTH_SHORT).show()
                            }
                    }
                },
            )
        },
    ) { innerPadding ->
        LazyColumn(
            state = listState,
            modifier = Modifier
                .fillMaxSize()
                .background(MaterialTheme.colorScheme.background)
                .padding(innerPadding),
            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            itemsIndexed(messages, key = { _, m -> m.msgId }) { index, msg ->
                val showDateDivider = index == 0 ||
                    !isSameCalendarDay(messages[index - 1].createdAtMs, msg.createdAtMs)
                if (showDateDivider) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(vertical = 6.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Surface(
                            shape = RoundedCornerShape(999.dp),
                            color = MaterialTheme.colorScheme.surfaceVariant,
                        ) {
                            Text(
                                text = formatDateDivider(msg.createdAtMs),
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                            )
                        }
                    }
                }

                if (msg.msgType == FfiMessageType.SYSTEM) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(vertical = 4.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = msg.content,
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                } else {
                    val isMine = msg.senderUid == selfUid
                    val senderName = if (isMine) "我" else peersById[msg.senderUid]?.let {
                        it.remark.ifBlank { it.displayName }
                    } ?: "同事"
                    val transfer = transfersByMsgId[msg.msgId]
                    val quoted = msg.replyToId?.let { messagesById[it] }
                    val msgReactions = reactionsByMsgId[msg.msgId].orEmpty()
                    val groupTotal = groupDetail?.memberUserIds?.size?.minus(1)?.coerceAtLeast(0) ?: 0

                    ChatMessageRow(
                        msg = msg,
                        isMine = isMine,
                        showSenderName = isGroup && !isMine,
                        senderName = senderName,
                        selfUid = selfUid,
                        isGroup = isGroup,
                        groupReadCount = groupReadCountByMsgId[msg.msgId] ?: 0,
                        groupTargetCount = groupTotal,
                        transfer = transfer,
                        quotedMessage = quoted,
                        reactions = msgReactions,
                        onLongPress = { actionTarget = msg },
                        onOpenImage = { path, title -> viewerImage = path to title },
                        onOpenFile = { path ->
                            FileUriHelper.openFileWithSystemApp(context, path)
                                .onFailure { err ->
                                    Toast.makeText(context, err.message ?: "无法打开文件", Toast.LENGTH_SHORT).show()
                                }
                        },
                        onPullTransfer = { tid ->
                            scope.launch {
                                ReteEngineHolder.acceptIncomingFile(tid)
                                    .onSuccess {
                                        Toast.makeText(context, "已发起按需下载", Toast.LENGTH_SHORT).show()
                                    }
                                    .onFailure { err ->
                                        Toast.makeText(context, err.message ?: "下载失败", Toast.LENGTH_LONG).show()
                                    }
                            }
                        },
                        onPauseTransfer = { tid ->
                            scope.launch { ReteEngineHolder.pauseTransfer(tid) }
                        },
                        onResumeTransfer = { tid ->
                            scope.launch {
                                ReteEngineHolder.resumeTransfer(tid)
                                    .onFailure { err ->
                                        Toast.makeText(context, err.message ?: "恢复失败", Toast.LENGTH_SHORT).show()
                                    }
                            }
                        },
                        onCancelTransfer = { tid ->
                            scope.launch { ReteEngineHolder.cancelTransfer(tid) }
                        },
                        onTapReaction = { emoji ->
                            scope.launch {
                                ReteEngineHolder.toggleReaction(msg.msgId, emoji)
                                reloadMessages()
                            }
                        },
                        onTapGroupRead = {
                            val gid = groupId ?: return@ChatMessageRow
                            scope.launch {
                                ReteEngineHolder.loadGroupReadStatus(gid, msg.msgId)
                                    .onSuccess { groupReadSheet = it }
                                    .onFailure { err ->
                                        Toast.makeText(context, err.message ?: "读取已读列表失败", Toast.LENGTH_SHORT).show()
                                    }
                            }
                        },
                        onCardAck = {
                            scope.launch {
                                ReteEngineHolder.submitCardAck(msg.msgId)
                                    .onSuccess { reloadMessages() }
                                    .onFailure { err ->
                                        Toast.makeText(context, err.message ?: "操作失败", Toast.LENGTH_SHORT).show()
                                    }
                            }
                        },
                        onCardVote = { optIds ->
                            scope.launch {
                                ReteEngineHolder.submitCardVote(msg.msgId, optIds)
                                    .onSuccess { reloadMessages() }
                                    .onFailure { err ->
                                        Toast.makeText(context, err.message ?: "投票失败", Toast.LENGTH_SHORT).show()
                                    }
                            }
                        },
                        onCardJielong = { entryText ->
                            scope.launch {
                                ReteEngineHolder.submitCardJielong(msg.msgId, entryText)
                                    .onSuccess { reloadMessages() }
                                    .onFailure { err ->
                                        Toast.makeText(context, err.message ?: "接龙失败", Toast.LENGTH_SHORT).show()
                                    }
                            }
                        },
                        onRaffleAction = { mode ->
                            scope.launch {
                                val res = if (mode == "blind_box") {
                                    ReteEngineHolder.drawBlindBoxLot(msg.msgId)
                                } else {
                                    ReteEngineHolder.joinSignupRaffle(msg.msgId)
                                }
                                res.onSuccess { reloadMessages() }
                                    .onFailure { err ->
                                        Toast.makeText(context, err.message ?: "参与失败", Toast.LENGTH_SHORT).show()
                                    }
                            }
                        },
                    )
                }
            }
        }
    }

    // Message Long-Press Action Sheet
    actionTarget?.let { target ->
        val isMine = target.senderUid == selfUid
        val isRecalled = target.status == FfiMessageStatus.RECALLED
        ModalBottomSheet(
            onDismissRequest = { actionTarget = null },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            containerColor = MaterialTheme.colorScheme.surface,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 28.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (!isRecalled) {
                    // Quick emoji reactions bar
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(vertical = 4.dp),
                        horizontalArrangement = Arrangement.SpaceEvenly,
                    ) {
                        QUICK_REACTIONS.forEach { emoji ->
                            Surface(
                                shape = CircleShape,
                                color = MaterialTheme.colorScheme.surfaceVariant,
                                modifier = Modifier
                                    .size(44.dp)
                                    .clickable {
                                        actionTarget = null
                                        scope.launch {
                                            ReteEngineHolder.toggleReaction(target.msgId, emoji)
                                            reloadMessages()
                                        }
                                    },
                            ) {
                                Box(contentAlignment = Alignment.Center) {
                                    Text(text = emoji, style = MaterialTheme.typography.titleMedium)
                                }
                            }
                        }
                    }
                    HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)

                    SheetActionRow(Icons.AutoMirrored.Rounded.Reply, "引用回复") {
                        replyTarget = target
                        actionTarget = null
                    }
                    if (target.content.isNotBlank()) {
                        SheetActionRow(Icons.Rounded.ContentCopy, "复制") {
                            val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                            cm?.setPrimaryClip(ClipData.newPlainText("Rete", target.content))
                            Toast.makeText(context, "已复制", Toast.LENGTH_SHORT).show()
                            actionTarget = null
                        }
                    }
                    if (isMine) {
                        SheetActionRow(Icons.AutoMirrored.Rounded.Undo, "撤回消息") {
                            actionTarget = null
                            scope.launch {
                                ReteEngineHolder.recallMessage(target.msgId)
                                    .onSuccess { reloadMessages() }
                                    .onFailure { err ->
                                        Toast.makeText(context, err.message ?: "撤回失败", Toast.LENGTH_SHORT).show()
                                    }
                            }
                        }
                    }
                }
                SheetActionRow(Icons.Rounded.DeleteOutline, "删除", isDestructive = true) {
                    actionTarget = null
                    scope.launch {
                        ReteEngineHolder.deleteMessage(target.msgId)
                            .onSuccess { reloadMessages() }
                            .onFailure { err ->
                                Toast.makeText(context, err.message ?: "删除失败", Toast.LENGTH_SHORT).show()
                            }
                    }
                }
            }
        }
    }

    // Attachment picker sheet
    if (showAttachmentSheet) {
        ModalBottomSheet(
            onDismissRequest = { showAttachmentSheet = false },
            containerColor = MaterialTheme.colorScheme.surface,
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 24.dp, vertical = 20.dp)
                    .navigationBarsPadding(),
                horizontalArrangement = Arrangement.SpaceEvenly,
            ) {
                AttachmentOption(Icons.Rounded.Image, "相册选图") {
                    showAttachmentSheet = false
                    photoPicker.launch(
                        PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                    )
                }
                AttachmentOption(Icons.AutoMirrored.Rounded.InsertDriveFile, "选择文件") {
                    showAttachmentSheet = false
                    filePicker.launch(arrayOf("*/*"))
                }
            }
        }
    }

    // Group read/unread members sheet
    groupReadSheet?.let { status ->
        ModalBottomSheet(
            onDismissRequest = { groupReadSheet = null },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            containerColor = MaterialTheme.colorScheme.surface,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 28.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text(
                    text = "消息已读情况（${status.readCount}/${status.totalTargetCount}）",
                    style = MaterialTheme.typography.titleMedium,
                )
                Text(
                    text = "已读 · ${status.readMembers.size}",
                    style = MaterialTheme.typography.labelMedium,
                    color = StatusOnline,
                )
                if (status.readMembers.isEmpty()) {
                    Text(
                        text = "暂无已读成员",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                } else {
                    status.readMembers.forEach { rm ->
                        val p = peersById[rm.userId]
                        val label = p?.let { it.remark.ifBlank { it.displayName } } ?: rm.userId.take(8)
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text(label, style = MaterialTheme.typography.bodyMedium)
                            Text(
                                text = formatClockTime(rm.readAtMs),
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
                HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
                Text(
                    text = "未读 · ${status.unreadUserIds.size}",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                if (status.unreadUserIds.isEmpty()) {
                    Text(
                        text = "全部成员已读",
                        style = MaterialTheme.typography.bodySmall,
                        color = StatusOnline,
                    )
                } else {
                    status.unreadUserIds.forEach { uid ->
                        val p = peersById[uid]
                        val label = p?.let { it.remark.ifBlank { it.displayName } } ?: uid.take(8)
                        Text(label, style = MaterialTheme.typography.bodyMedium)
                    }
                }
            }
        }
    }

    if (showNudgeDialog && activePeer != null) {
        NudgeSendDialog(
            targetName = headerTitle,
            onDismiss = { showNudgeDialog = false },
            onSend = { msg ->
                showNudgeDialog = false
                scope.launch {
                    ReteEngineHolder.sendNudge(activePeer.userId, convId, msg)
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

    viewerImage?.let { (path, title) ->
        ImageViewerDialog(
            filePath = path,
            title = title,
            onDismiss = { viewerImage = null },
        )
    }
}

@OptIn(ExperimentalFoundationApi::class, ExperimentalLayoutApi::class)
@Composable
private fun ChatMessageRow(
    msg: FfiMessage,
    isMine: Boolean,
    showSenderName: Boolean,
    senderName: String,
    selfUid: String,
    isGroup: Boolean,
    groupReadCount: Int,
    groupTargetCount: Int,
    transfer: FfiTransfer?,
    quotedMessage: FfiMessage?,
    reactions: List<FfiMessageReaction>,
    onLongPress: () -> Unit,
    onOpenImage: (path: String, title: String) -> Unit,
    onOpenFile: (path: String) -> Unit,
    onPullTransfer: (transferId: String) -> Unit,
    onPauseTransfer: (transferId: String) -> Unit,
    onResumeTransfer: (transferId: String) -> Unit,
    onCancelTransfer: (transferId: String) -> Unit,
    onTapReaction: (emoji: String) -> Unit,
    onTapGroupRead: () -> Unit,
    onCardAck: () -> Unit,
    onCardVote: (List<String>) -> Unit,
    onCardJielong: (String) -> Unit,
    onRaffleAction: (mode: String) -> Unit,
) {
    val colors = MaterialTheme.reteColors
    val isRecalled = msg.status == FfiMessageStatus.RECALLED
    val parsedCard = remember(msg.extraJson, selfUid) {
        CardParser.parse(msg.extraJson, selfUid)
    }

    if (isRecalled) {
        Box(modifier = Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
            Text(
                text = if (isMine) "你撤回了一条消息" else "${senderName}撤回了一条消息",
                style = MaterialTheme.typography.labelSmall,
                fontStyle = FontStyle.Italic,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        return
    }

    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = if (isMine) Arrangement.End else Arrangement.Start,
        verticalAlignment = Alignment.Top,
    ) {
        if (!isMine) {
            AvatarBadge(name = senderName, seed = msg.senderUid, size = 34.dp)
            Spacer(modifier = Modifier.width(8.dp))
        }

        Column(
            horizontalAlignment = if (isMine) Alignment.End else Alignment.Start,
            verticalArrangement = Arrangement.spacedBy(4.dp),
            modifier = Modifier.weight(1f, fill = false),
        ) {
            if (showSenderName) {
                Text(
                    text = senderName,
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(start = 2.dp),
                )
            }

            // Bubble content
            val bubbleBg = if (isMine) colors.bubbleOutgoing else colors.bubbleIncoming
            val bubbleFg = if (isMine) colors.bubbleOutgoingText else colors.bubbleIncomingText
            val border = if (isMine) null else BorderStroke(0.5.dp, colors.bubbleIncomingBorder)

            Surface(
                shape = RoundedCornerShape(
                    topStart = if (isMine) 14.dp else 4.dp,
                    topEnd = if (isMine) 4.dp else 14.dp,
                    bottomStart = 14.dp,
                    bottomEnd = 14.dp,
                ),
                color = bubbleBg,
                border = border,
                modifier = Modifier
                    .widthIn(max = 280.dp)
                    .combinedClickable(
                        onClick = {},
                        onLongClick = onLongPress,
                    ),
            ) {
                Column(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 9.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    if (quotedMessage != null) {
                        Surface(
                            shape = RoundedCornerShape(6.dp),
                            color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.65f),
                        ) {
                            Text(
                                text = quotedMessage.content.take(60),
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                            )
                        }
                    }

                    when {
                        parsedCard is CollabCard.Sticker -> {
                            CasImageThumbnail(
                                hashHex = parsedCard.hash,
                                title = "表情",
                                onOpen = onOpenImage,
                            )
                        }

                        parsedCard is CollabCard.AckNotice -> {
                            AckNoticeCardContent(
                                card = parsedCard,
                                body = msg.content,
                                selfUid = selfUid,
                                onAck = onCardAck,
                            )
                        }

                        parsedCard is CollabCard.Poll -> {
                            PollOrJielongCardContent(
                                card = parsedCard,
                                selfUid = selfUid,
                                onVote = onCardVote,
                                onJielong = onCardJielong,
                            )
                        }

                        parsedCard is CollabCard.Raffle -> {
                            RaffleCardContent(
                                card = parsedCard,
                                selfUid = selfUid,
                                onAction = { onRaffleAction(parsedCard.mode) },
                            )
                        }

                        msg.msgType == FfiMessageType.IMAGE ||
                            (msg.msgType == FfiMessageType.FILE &&
                                transfer?.state == FfiTransferState.DONE &&
                                FileUriHelper.isImageFilename(transfer.fileName)) -> {
                            val imgPath = transfer?.localPath?.takeIf { it.isNotBlank() }
                            if (imgPath != null) {
                                FileImageThumbnail(
                                    filePath = imgPath,
                                    title = transfer.fileName,
                                    onOpen = onOpenImage,
                                )
                            } else {
                                Text(text = "[图片] ${msg.content}", style = MaterialTheme.typography.bodyMedium, color = bubbleFg)
                            }
                        }

                        msg.msgType == FfiMessageType.FILE || msg.msgType == FfiMessageType.FOLDER -> {
                            FileBubbleCard(
                                fallbackName = msg.content,
                                transfer = transfer,
                                onOpen = onOpenFile,
                                onPull = onPullTransfer,
                                onPause = onPauseTransfer,
                                onResume = onResumeTransfer,
                                onCancel = onCancelTransfer,
                            )
                        }

                        else -> {
                            Text(
                                text = msg.content,
                                style = MaterialTheme.typography.bodyLarge,
                                color = bubbleFg,
                            )
                        }
                    }
                }
            }

            // Emoji reactions row
            if (reactions.isNotEmpty()) {
                val grouped = reactions.groupBy { it.emoji }
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    grouped.forEach { (emoji, list) ->
                        val mine = list.any { it.userId == selfUid }
                        Surface(
                            shape = RoundedCornerShape(999.dp),
                            color = if (mine) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surface,
                            border = BorderStroke(
                                0.5.dp,
                                if (mine) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.outlineVariant,
                            ),
                            modifier = Modifier.clickable { onTapReaction(emoji) },
                        ) {
                            Text(
                                text = "$emoji ${list.size}",
                                style = MaterialTheme.typography.labelSmall,
                                color = if (mine) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                            )
                        }
                    }
                }
            }

            // Timestamp & Read/Unread status line
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                modifier = Modifier.padding(horizontal = 2.dp),
            ) {
                if (isMine && isGroup && groupTargetCount > 0) {
                    Text(
                        text = "$groupReadCount/$groupTargetCount 已读",
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.clickable { onTapGroupRead() },
                    )
                } else if (isMine) {
                    val statusLabel = when (msg.status) {
                        FfiMessageStatus.SENDING -> "发送中"
                        FfiMessageStatus.SENT -> "未读"
                        FfiMessageStatus.DELIVERED -> "未读"
                        FfiMessageStatus.READ -> "已读"
                        FfiMessageStatus.FAILED -> "发送失败"
                        FfiMessageStatus.RECALLED -> ""
                    }
                    if (statusLabel.isNotEmpty()) {
                        Text(
                            text = statusLabel,
                            style = MaterialTheme.typography.labelSmall,
                            color = when (msg.status) {
                                FfiMessageStatus.READ -> StatusOnline
                                FfiMessageStatus.FAILED -> StatusBusy
                                else -> MaterialTheme.colorScheme.onSurfaceVariant
                            },
                        )
                    }
                }
                Text(
                    text = formatClockTime(msg.createdAtMs),
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

@Composable
private fun FileBubbleCard(
    fallbackName: String,
    transfer: FfiTransfer?,
    onOpen: (String) -> Unit,
    onPull: (String) -> Unit,
    onPause: (String) -> Unit,
    onResume: (String) -> Unit,
    onCancel: (String) -> Unit,
) {
    val fileName = transfer?.fileName ?: fallbackName
    val total = transfer?.totalSize?.toLong() ?: 0L
    val transferred = transfer?.transferred?.toLong() ?: 0L
    val progress = if (total > 0L) (transferred.toFloat() / total.toFloat()).coerceIn(0f, 1f) else 0f

    Column(
        modifier = Modifier
            .widthIn(min = 210.dp, max = 256.dp)
            .clickable(enabled = transfer?.state == FfiTransferState.DONE && !transfer.localPath.isBlank()) {
                transfer?.localPath?.let(onOpen)
            },
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Surface(
                shape = RoundedCornerShape(8.dp),
                color = MaterialTheme.colorScheme.primaryContainer,
                modifier = Modifier.size(38.dp),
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
                    text = fileName,
                    style = MaterialTheme.typography.titleSmall,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = if (total > 0L) formatBytes(total) else "文件",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }

        when (transfer?.state) {
            FfiTransferState.PENDING_MANUAL -> {
                Text(
                    text = "大文件超过自动下载阈值，点击按需拉取",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Button(
                    onClick = { onPull(transfer.transferId) },
                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp),
                    modifier = Modifier.height(34.dp),
                ) {
                    Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.width(4.dp))
                    Text("下载", style = MaterialTheme.typography.labelMedium)
                }
            }

            FfiTransferState.QUEUED,
            FfiTransferState.TRANSFERRING,
            -> {
                LinearProgressIndicator(
                    progress = { progress },
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(4.dp)
                        .clip(RoundedCornerShape(2.dp)),
                    color = MaterialTheme.colorScheme.primary,
                    trackColor = MaterialTheme.colorScheme.surfaceVariant,
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = if (total > 0L) "${formatBytes(transferred)} / ${formatBytes(total)}" else "等待传输…",
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Row {
                        IconButton(
                            onClick = { onPause(transfer.transferId) },
                            modifier = Modifier.size(28.dp),
                        ) {
                            Icon(Icons.Rounded.Pause, contentDescription = "暂停", modifier = Modifier.size(16.dp))
                        }
                        IconButton(
                            onClick = { onCancel(transfer.transferId) },
                            modifier = Modifier.size(28.dp),
                        ) {
                            Icon(Icons.Rounded.Close, contentDescription = "取消", modifier = Modifier.size(16.dp))
                        }
                    }
                }
            }

            FfiTransferState.PAUSED,
            FfiTransferState.FAILED,
            -> {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = if (transfer.state == FfiTransferState.PAUSED) "已暂停，可断点续传" else "传输中断",
                        style = MaterialTheme.typography.labelSmall,
                        color = if (transfer.state == FfiTransferState.PAUSED) StatusAway else StatusBusy,
                    )
                    TextButton(
                        onClick = { onResume(transfer.transferId) },
                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                    ) {
                        Icon(
                            imageVector = if (transfer.state == FfiTransferState.PAUSED) Icons.Rounded.PlayArrow else Icons.Rounded.Refresh,
                            contentDescription = null,
                            modifier = Modifier.size(15.dp),
                        )
                        Spacer(modifier = Modifier.width(3.dp))
                        Text(if (transfer.state == FfiTransferState.PAUSED) "继续" else "重试", style = MaterialTheme.typography.labelSmall)
                    }
                }
            }

            FfiTransferState.DONE -> {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Icon(Icons.Rounded.FolderOpen, contentDescription = null, tint = StatusOnline, modifier = Modifier.size(14.dp))
                    Text(
                        text = "已完成 · 点击打开",
                        style = MaterialTheme.typography.labelSmall,
                        color = StatusOnline,
                    )
                }
            }

            FfiTransferState.CANCELED -> {
                Text("已取消", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }

            null -> Unit
        }
    }
}

@Composable
private fun FileImageThumbnail(
    filePath: String,
    title: String,
    onOpen: (path: String, title: String) -> Unit,
) {
    var thumb by remember(filePath) { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(filePath) {
        thumb = withContext(Dispatchers.IO) { decodeSampledBitmap(filePath, 600) }
    }
    val img = thumb
    if (img != null) {
        Image(
            bitmap = img,
            contentDescription = title,
            contentScale = ContentScale.Crop,
            modifier = Modifier
                .widthIn(min = 120.dp, max = 220.dp)
                .heightIn(min = 90.dp, max = 240.dp)
                .clip(RoundedCornerShape(10.dp))
                .clickable { onOpen(filePath, title) },
        )
    } else {
        Text(text = "[图片] $title", style = MaterialTheme.typography.bodySmall)
    }
}

@Composable
private fun CasImageThumbnail(
    hashHex: String,
    title: String,
    onOpen: (path: String, title: String) -> Unit,
) {
    var path by remember(hashHex) { mutableStateOf<String?>(null) }
    LaunchedEffect(hashHex) {
        path = ReteEngineHolder.resolveCasFilePath(hashHex)
    }
    val resolved = path
    if (resolved != null) {
        FileImageThumbnail(filePath = resolved, title = title, onOpen = onOpen)
    } else {
        Text(text = "[表情]", style = MaterialTheme.typography.bodySmall)
    }
}

@Composable
private fun AckNoticeCardContent(
    card: CollabCard.AckNotice,
    body: String,
    selfUid: String,
    onAck: () -> Unit,
) {
    val alreadyAcked = card.ackedUserIds.containsKey(selfUid)
    Column(verticalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.widthIn(min = 200.dp)) {
        Text(text = card.title.ifBlank { "确认通知" }, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
        if (body.isNotBlank()) {
            Text(text = body, style = MaterialTheme.typography.bodySmall)
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "已确认 ${card.ackedUserIds.size} 人",
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (alreadyAcked) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                    Icon(Icons.Rounded.CheckCircle, contentDescription = null, tint = StatusOnline, modifier = Modifier.size(15.dp))
                    Text("已收到", style = MaterialTheme.typography.labelSmall, color = StatusOnline)
                }
            } else {
                Button(
                    onClick = onAck,
                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                    modifier = Modifier.height(32.dp),
                ) {
                    Text("我已收到", style = MaterialTheme.typography.labelSmall)
                }
            }
        }
    }
}

@Composable
private fun PollOrJielongCardContent(
    card: CollabCard.Poll,
    selfUid: String,
    onVote: (List<String>) -> Unit,
    onJielong: (String) -> Unit,
) {
    var jielongInput by remember { mutableStateOf(card.entriesByUser[selfUid].orEmpty()) }
    val myVotes = card.votesByUser[selfUid].orEmpty().toSet()

    Column(verticalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.widthIn(min = 210.dp)) {
        Text(
            text = (if (card.mode == "jielong") "接龙 · " else "投票 · ") + card.title,
            style = MaterialTheme.typography.titleSmall,
            fontWeight = FontWeight.SemiBold,
        )
        if (card.description.isNotBlank()) {
            Text(card.description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        if (card.mode == "jielong") {
            card.entriesByUser.values.take(6).forEachIndexed { i, entry ->
                Text(
                    text = "${i + 1}. $entry",
                    style = MaterialTheme.typography.bodySmall,
                )
            }
            if (!card.closed) {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(
                        value = jielongInput,
                        onValueChange = { jielongInput = it.take(80) },
                        placeholder = { Text("输入接龙内容", style = MaterialTheme.typography.bodySmall) },
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(
                        enabled = jielongInput.isNotBlank(),
                        onClick = { onJielong(jielongInput.trim()) },
                    ) { Text("提交") }
                }
            }
        } else {
            val isMulti = card.mode == "multi"
            card.options.forEach { opt ->
                val count = card.votesByUser.values.count { opt.id in it }
                val selected = opt.id in myVotes
                OutlinedButton(
                    onClick = {
                        if (card.closed) return@OutlinedButton
                        val next = if (isMulti) {
                            if (selected) myVotes - opt.id else myVotes + opt.id
                        } else {
                            if (selected) emptySet() else setOf(opt.id)
                        }
                        onVote(next.toList())
                    },
                    border = BorderStroke(
                        1.dp,
                        if (selected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.outline,
                    ),
                    contentPadding = PaddingValues(horizontal = 10.dp, vertical = 6.dp),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Text(opt.label, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text("$count 票", style = MaterialTheme.typography.labelSmall)
                    }
                }
            }
        }
        if (card.closed) {
            Text("已截止", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
private fun RaffleCardContent(
    card: CollabCard.Raffle,
    selfUid: String,
    onAction: () -> Unit,
) {
    val alreadyActed = if (card.mode == "blind_box") {
        selfUid in card.drawnUserIds
    } else {
        selfUid in card.joinedUserIds
    }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.widthIn(min = 200.dp)) {
        Text(text = "抽签 · ${card.title}", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
        if (card.description.isNotBlank()) {
            Text(card.description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Text(
            text = if (card.mode == "blind_box") {
                "已抽 ${card.drawnUserIds.size}/${card.poolSize}"
            } else {
                "已报名 ${card.participantCount} 人"
            },
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        card.myLotText?.let { lot ->
            Surface(shape = RoundedCornerShape(8.dp), color = MaterialTheme.colorScheme.primaryContainer) {
                Text(
                    text = "我的签位：$lot",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                )
            }
        }
        if (!alreadyActed && !card.finalized) {
            Button(
                onClick = onAction,
                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                modifier = Modifier.height(32.dp),
            ) {
                Text(if (card.mode == "blind_box") "抽取一签" else "参与抽签", style = MaterialTheme.typography.labelSmall)
            }
        }
    }
}

@Composable
private fun ChatComposerBar(
    text: String,
    onTextChange: (String) -> Unit,
    replyTarget: FfiMessage?,
    replySenderName: String?,
    onClearReply: () -> Unit,
    onOpenAttachments: () -> Unit,
    onSend: () -> Unit,
) {
    Surface(
        color = MaterialTheme.colorScheme.surface,
        tonalElevation = 1.dp,
        modifier = Modifier
            .fillMaxWidth()
            .navigationBarsPadding()
            .imePadding(),
    ) {
        Column {
            HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
            if (replyTarget != null) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.55f))
                        .padding(horizontal = 14.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "引用 ${replySenderName.orEmpty()}：${replyTarget.content.take(40)}",
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    IconButton(onClick = onClearReply, modifier = Modifier.size(24.dp)) {
                        Icon(Icons.Rounded.Close, contentDescription = "取消引用", modifier = Modifier.size(16.dp))
                    }
                }
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 8.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                IconButton(onClick = onOpenAttachments) {
                    Icon(
                        imageVector = Icons.Rounded.AddCircleOutline,
                        contentDescription = "发送图片或文件",
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                OutlinedTextField(
                    value = text,
                    onValueChange = onTextChange,
                    placeholder = {
                        Text(
                            text = "输入消息…",
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    },
                    maxLines = 4,
                    shape = RoundedCornerShape(12.dp),
                    colors = OutlinedTextFieldDefaults.colors(
                        focusedBorderColor = MaterialTheme.colorScheme.primary,
                        unfocusedBorderColor = MaterialTheme.colorScheme.outlineVariant,
                        focusedContainerColor = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.45f),
                        unfocusedContainerColor = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.55f),
                    ),
                    modifier = Modifier.weight(1f),
                )
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = if (text.isNotBlank()) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceVariant,
                    modifier = Modifier
                        .size(44.dp)
                        .clickable(enabled = text.isNotBlank(), onClick = onSend),
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Icon(
                            imageVector = Icons.AutoMirrored.Rounded.Send,
                            contentDescription = "发送",
                            tint = if (text.isNotBlank()) {
                                MaterialTheme.colorScheme.onPrimary
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            },
                            modifier = Modifier.size(20.dp),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun SheetActionRow(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    label: String,
    isDestructive: Boolean = false,
    onClick: () -> Unit,
) {
    val tint = if (isDestructive) StatusBusy else MaterialTheme.colorScheme.onSurface
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Icon(imageVector = icon, contentDescription = null, tint = tint, modifier = Modifier.size(22.dp))
        Text(text = label, style = MaterialTheme.typography.bodyLarge, color = tint)
    }
}

@Composable
private fun AttachmentOption(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    label: String,
    onClick: () -> Unit,
) {
    Column(
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
        modifier = Modifier.clickable(onClick = onClick),
    ) {
        Surface(
            shape = RoundedCornerShape(16.dp),
            color = MaterialTheme.colorScheme.primaryContainer,
            modifier = Modifier.size(56.dp),
        ) {
            Icon(
                imageVector = icon,
                contentDescription = label,
                tint = MaterialTheme.colorScheme.primary,
                modifier = Modifier.padding(14.dp),
            )
        }
        Text(text = label, style = MaterialTheme.typography.labelLarge)
    }
}

private fun decodeSampledBitmap(path: String, maxDimPx: Int): ImageBitmap? = runCatching {
    val opts = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(path, opts)
    var sample = 1
    while (opts.outWidth / sample > maxDimPx || opts.outHeight / sample > maxDimPx) {
        sample *= 2
    }
    val decodeOpts = BitmapFactory.Options().apply { inSampleSize = sample }
    BitmapFactory.decodeFile(path, decodeOpts)?.asImageBitmap()
}.getOrNull()
