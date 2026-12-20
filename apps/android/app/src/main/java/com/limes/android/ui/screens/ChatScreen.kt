package com.limes.android.ui.screens

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Bitmap
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.Forward
import androidx.compose.material.icons.automirrored.rounded.InsertDriveFile
import androidx.compose.material.icons.automirrored.rounded.ManageSearch
import androidx.compose.material.icons.automirrored.rounded.Reply
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material.icons.automirrored.rounded.Undo
import androidx.compose.material.icons.rounded.AddCircleOutline
import androidx.compose.material.icons.rounded.BrokenImage
import androidx.compose.material.icons.rounded.Campaign
import androidx.compose.material.icons.rounded.Casino
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.Groups
import androidx.compose.material.icons.rounded.HowToVote
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.NotificationsActive
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.TaskAlt
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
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
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.limes.android.core.CardParser
import com.limes.android.core.CollabCard
import com.limes.android.core.AndroidTransferCardKind
import com.limes.android.core.FileUriHelper
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.classifyAndroidTransferCard
import com.limes.android.core.ReteUiState
import com.limes.android.ffi.FfiBlindBoxRevealMode
import com.limes.android.ffi.FfiCoreEvent
import com.limes.android.ffi.FfiGroupDetail
import com.limes.android.ffi.FfiGroupReadStatus
import com.limes.android.ffi.FfiMessage
import com.limes.android.ffi.FfiMessageReaction
import com.limes.android.ffi.FfiMessageStatus
import com.limes.android.ffi.FfiMessageType
import com.limes.android.ffi.FfiPollMode
import com.limes.android.ffi.FfiRaffleSubMode
import com.limes.android.ffi.FfiRouteKind
import com.limes.android.ffi.FfiTransfer
import com.limes.android.ffi.FfiTransferState
import com.limes.android.ui.components.AvatarBadge
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.ImageViewerDialog
import com.limes.android.ui.components.RouteChip
import com.limes.android.ui.components.SafeBitmapLoader
import com.limes.android.ui.components.formatBytes
import com.limes.android.ui.components.formatClockTime
import com.limes.android.ui.components.formatDateDivider
import com.limes.android.ui.components.isSameCalendarDay
import com.limes.android.ui.components.presenceLabel
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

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
    val density = LocalDensity.current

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
    val autoLimitBytes = remember(uiState.networkStatus) {
        (uiState.networkStatus?.androidAutoAcceptMaxMb ?: 20uL).toLong().coerceAtLeast(1L) * 1024L * 1024L
    }

    var messages by remember(convId) { mutableStateOf<List<FfiMessage>>(emptyList()) }
    var reactionsByMsgId by remember(convId) { mutableStateOf<Map<String, List<FfiMessageReaction>>>(emptyMap()) }
    var groupReadCountByMsgId by remember(convId) { mutableStateOf<Map<String, Int>>(emptyMap()) }
    var groupDetail by remember(convId) { mutableStateOf<FfiGroupDetail?>(null) }

    var inputText by remember(convId) { mutableStateOf("") }
    var sendingText by remember(convId) { mutableStateOf(false) }
    var replyTarget by remember(convId) { mutableStateOf<FfiMessage?>(null) }
    var pendingReplyId by remember(convId) { mutableStateOf<String?>(null) }
    var draftHydrated by remember(convId) { mutableStateOf(false) }
    var userEditedDraft by remember(convId) { mutableStateOf(false) }
    var actionTarget by remember(convId) { mutableStateOf<FfiMessage?>(null) }
    var deleteConfirmTarget by remember(convId) { mutableStateOf<FfiMessage?>(null) }
    var forwardPayload by remember(convId) { mutableStateOf<ForwardPayload?>(null) }
    var showAttachmentSheet by remember(convId) { mutableStateOf(false) }
    var showAckNoticeSheet by remember(convId) { mutableStateOf(false) }
    var showPollCreateSheet by remember(convId) { mutableStateOf(false) }
    var showRaffleCreateSheet by remember(convId) { mutableStateOf(false) }
    var showNudgeDialog by remember(convId) { mutableStateOf(false) }
    var showGroupInfoSheet by remember(convId) { mutableStateOf(false) }
    var showMediaCalendarSheet by remember(convId) { mutableStateOf(false) }
    var viewerImage by remember(convId) { mutableStateOf<Pair<String, String>?>(null) }
    var groupReadSheet by remember(convId) { mutableStateOf<FfiGroupReadStatus?>(null) }
    var announcementExpanded by remember(convId) { mutableStateOf(false) }
    var historyBrowseLabel by remember(convId) { mutableStateOf<String?>(null) }

    var initialScrollDone by remember(convId) { mutableStateOf(false) }
    var lastObservedMsgId by remember(convId) { mutableStateOf<String?>(null) }
    var unreadWhileScrolledUp by remember(convId) { mutableIntStateOf(0) }
    var highlightedMsgId by remember(convId) { mutableStateOf<String?>(null) }
    var pendingCardMsgIds by remember(convId) { mutableStateOf<Set<String>>(emptySet()) }
    var busyTransferIds by remember(convId) { mutableStateOf<Set<String>>(emptySet()) }
    var pickingFile by remember(convId) { mutableStateOf(false) }

    val messagesById = remember(messages) { messages.associateBy { it.msgId } }
    val messageIndexById = remember(messages) {
        messages.withIndex().associate { (i, m) -> m.msgId to i }
    }
    val isViewingHistory = historyBrowseLabel != null

    // Restore saved draft (text + reply target) when entering conversation.
    LaunchedEffect(convId) {
        val loaded = ReteEngineHolder.loadDraft(convId) ?: uiState.draftsByConv[convId]
        if (loaded != null && !userEditedDraft) {
            if (inputText.isEmpty() && loaded.content.isNotEmpty()) {
                inputText = loaded.content
            }
            if (replyTarget == null && pendingReplyId == null && !loaded.replyToId.isNullOrBlank()) {
                pendingReplyId = loaded.replyToId
            }
        }
        draftHydrated = true
    }

    // Bind deferred draft reply_to_id once messages finish loading.
    LaunchedEffect(messages, pendingReplyId) {
        val targetId = pendingReplyId ?: return@LaunchedEffect
        if (replyTarget != null) {
            pendingReplyId = null
            return@LaunchedEffect
        }
        val found = messages.firstOrNull { it.msgId == targetId }
        if (found != null) {
            replyTarget = found
            pendingReplyId = null
        }
    }

    // Debounced auto-save (~300ms) while editing draft or changing reply target.
    val effectiveReplyId = replyTarget?.msgId ?: pendingReplyId
    LaunchedEffect(convId, inputText, effectiveReplyId, draftHydrated, userEditedDraft, sendingText) {
        if (!draftHydrated || !userEditedDraft || sendingText) return@LaunchedEffect
        delay(300L)
        ReteEngineHolder.saveDraft(convId, inputText, effectiveReplyId)
    }

    // Flush unsent draft immediately when leaving the chat screen (non-blocking IO commit + sync map update).
    val latestInputText by rememberUpdatedState(inputText)
    val latestReplyId by rememberUpdatedState(effectiveReplyId)
    val latestUserEdited by rememberUpdatedState(userEditedDraft)
    val latestSendingText by rememberUpdatedState(sendingText)
    DisposableEffect(convId) {
        onDispose {
            if (latestUserEdited && !latestSendingText) {
                ReteEngineHolder.saveDraftFireAndForget(convId, latestInputText, latestReplyId)
            }
        }
    }

    val isNearBottom by remember {
        derivedStateOf {
            val layout = listState.layoutInfo
            val total = layout.totalItemsCount
            if (total == 0) return@derivedStateOf true
            val lastVisible = layout.visibleItemsInfo.lastOrNull()?.index ?: return@derivedStateOf true
            lastVisible >= total - 2
        }
    }

    // Coalesced reload channel so rapid event bursts serialize cleanly without stale overwrites.
    val reloadSignal = remember(convId) { Channel<Boolean>(Channel.CONFLATED) }

    fun requestReload(markRead: Boolean = false) {
        reloadSignal.trySend(markRead)
    }

    suspend fun hydrateReactionsAndReads(loaded: List<FfiMessage>) {
        val ids = loaded.map { it.msgId }
        val rxns = ReteEngineHolder.loadReactions(ids)
        reactionsByMsgId = rxns.filter { !it.removed }.groupBy { it.msgId }
        if (groupId != null) {
            groupDetail = ReteEngineHolder.loadGroupDetail(groupId)
            val myGroupMsgIds = loaded
                .filter {
                    it.senderUid == selfUid &&
                        it.msgType != FfiMessageType.SYSTEM &&
                        it.status != FfiMessageStatus.RECALLED
                }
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
    }

    suspend fun performReload(markRead: Boolean) {
        if (isViewingHistory) {
            // Keep jumped calendar window intact while refreshing group meta if needed.
            if (groupId != null) {
                groupDetail = ReteEngineHolder.loadGroupDetail(groupId)
            }
            if (markRead) {
                unreadWhileScrolledUp += 1
            }
            return
        }
        val loaded = ReteEngineHolder.loadMessages(convId, 200u)
        messages = loaded
        hydrateReactionsAndReads(loaded)
        if (markRead) {
            ReteEngineHolder.markConversationRead(convId)
        }
    }

    fun returnToLatestMessages() {
        historyBrowseLabel = null
        scope.launch {
            val loaded = ReteEngineHolder.loadMessages(convId, 200u)
            messages = loaded
            hydrateReactionsAndReads(loaded)
            if (loaded.isNotEmpty()) {
                lastObservedMsgId = loaded.last().msgId
                listState.scrollToItem(loaded.lastIndex)
            }
            unreadWhileScrolledUp = 0
            ReteEngineHolder.markConversationRead(convId)
        }
    }

    fun jumpToCalendarDate(year: Int, month: Int, day: Int) {
        scope.launch {
            val (dayStartMs, dayEndMs) = dayRangeEpochMs(year, month, day)
            val firstHits = ReteEngineHolder.getMessagesAround(
                convId = convId,
                anchorTsMs = dayStartMs - 1L,
                beforeLimit = 0u,
                afterLimit = 1u,
            ).getOrDefault(emptyList())
            val firstMsg = firstHits.firstOrNull { it.createdAtMs in dayStartMs until dayEndMs }
            if (firstMsg == null) {
                Toast.makeText(context, "该日期暂无消息记录", Toast.LENGTH_SHORT).show()
                return@launch
            }
            val around = ReteEngineHolder.getMessagesAround(
                convId = convId,
                anchorTsMs = firstMsg.createdAtMs,
                beforeLimit = 30u,
                afterLimit = 80u,
            ).getOrDefault(emptyList())
            if (around.isEmpty()) {
                Toast.makeText(context, "加载历史上下文失败", Toast.LENGTH_SHORT).show()
                return@launch
            }
            messages = around
            hydrateReactionsAndReads(around)
            historyBrowseLabel = "${year}年${month}月${day}日"
            unreadWhileScrolledUp = 0
            val targetIdx = around.indexOfFirst { it.msgId == firstMsg.msgId }.coerceAtLeast(0)
            lastObservedMsgId = around.last().msgId
            listState.scrollToItem(targetIdx)
            highlightedMsgId = firstMsg.msgId
        }
    }

    LaunchedEffect(convId) {
        requestReload(markRead = true)
        for (shouldMarkRead in reloadSignal) {
            performReload(markRead = shouldMarkRead)
        }
    }

    // Live updates from core event stream
    LaunchedEffect(convId) {
        ReteEngineHolder.events.collect { ev ->
            when (ev) {
                is FfiCoreEvent.MessageReceived -> if (ev.message.convId == convId) requestReload(markRead = true)
                is FfiCoreEvent.MessageStatusUpdated -> if (ev.convId == convId) requestReload(markRead = false)
                is FfiCoreEvent.MessageRecalled -> if (ev.convId == convId) requestReload(markRead = false)
                is FfiCoreEvent.MessageReactionUpdated -> if (ev.convId == convId) requestReload(markRead = false)
                is FfiCoreEvent.ReadReceiptReceived -> if (ev.convId == convId) requestReload(markRead = false)
                is FfiCoreEvent.CardUpdated -> if (ev.convId == convId) {
                    // Patch in place immediately so collaborative cards refresh without flicker.
                    messages = messages.map { m ->
                        if (m.msgId == ev.msgId) m.copy(extraJson = ev.extraJson) else m
                    }
                    requestReload(markRead = false)
                }
                is FfiCoreEvent.GroupUpdated -> if (ev.groupId == groupId) requestReload(markRead = false)
                is FfiCoreEvent.GroupAnnouncementUpdated -> if (ev.groupId == groupId) requestReload(markRead = false)
                is FfiCoreEvent.FileOfferPending,
                is FfiCoreEvent.FileOfferDismissed,
                is FfiCoreEvent.FileTransferCompleted,
                is FfiCoreEvent.FileTransferFailed,
                -> {
                    ReteEngineHolder.refreshTransfersAsync()
                    if (ev is FfiCoreEvent.FileOfferPending ||
                        ev is FfiCoreEvent.FileOfferDismissed ||
                        ev is FfiCoreEvent.FileTransferCompleted
                    ) {
                        requestReload(markRead = false)
                    }
                }
                else -> Unit
            }
        }
    }

    // Smart auto-scroll: snap on initial load, smooth scroll on own send or when already near bottom,
    // and never yank users reading history or browsing a jumped calendar date!
    LaunchedEffect(messages.lastOrNull()?.msgId, messages.size) {
        if (messages.isEmpty()) return@LaunchedEffect
        val lastMsg = messages.last()
        val prevId = lastObservedMsgId
        if (!initialScrollDone) {
            listState.scrollToItem(messages.lastIndex)
            initialScrollDone = true
            lastObservedMsgId = lastMsg.msgId
            unreadWhileScrolledUp = 0
            return@LaunchedEffect
        }
        if (isViewingHistory || lastMsg.msgId == prevId) return@LaunchedEffect
        lastObservedMsgId = lastMsg.msgId
        if (lastMsg.senderUid == selfUid || isNearBottom) {
            listState.animateScrollToItem(messages.lastIndex)
            unreadWhileScrolledUp = 0
        } else {
            unreadWhileScrolledUp += 1
        }
    }

    LaunchedEffect(isNearBottom) {
        if (isNearBottom) {
            unreadWhileScrolledUp = 0
        }
    }

    // Keep latest message visible when the soft keyboard expands while user is at the bottom.
    val imeBottomPx = WindowInsets.ime.getBottom(density)
    var prevImeBottomPx by remember { mutableIntStateOf(0) }
    LaunchedEffect(imeBottomPx) {
        if (imeBottomPx > prevImeBottomPx && isNearBottom && messages.isNotEmpty()) {
            listState.animateScrollToItem(messages.lastIndex)
        }
        prevImeBottomPx = imeBottomPx
    }

    // Clear temporary highlight after jumping to a quoted message.
    LaunchedEffect(highlightedMsgId) {
        if (highlightedMsgId != null) {
            delay(1_600L)
            highlightedMsgId = null
        }
    }

    fun jumpToMessage(msgId: String) {
        val targetIndex = messageIndexById[msgId]
        if (targetIndex == null) {
            Toast.makeText(context, "原消息已删除或不在当前记录中", Toast.LENGTH_SHORT).show()
            return
        }
        scope.launch {
            listState.animateScrollToItem(targetIndex)
            highlightedMsgId = msgId
        }
    }

    fun runCardAction(msgId: String, action: suspend () -> Result<*>, failFallback: String) {
        if (msgId in pendingCardMsgIds) return
        pendingCardMsgIds = pendingCardMsgIds + msgId
        scope.launch {
            action()
                .onSuccess { requestReload(markRead = false) }
                .onFailure { err ->
                    Toast.makeText(context, ErrorHumanizer.humanize(err, failFallback), Toast.LENGTH_SHORT).show()
                }
            pendingCardMsgIds = pendingCardMsgIds - msgId
        }
    }

    fun runTransferAction(transferId: String, action: suspend () -> Unit) {
        if (transferId in busyTransferIds) return
        busyTransferIds = busyTransferIds + transferId
        scope.launch {
            try {
                action()
            } finally {
                busyTransferIds = busyTransferIds - transferId
            }
        }
    }

    // Android Photo Picker & SAF document picker -> safe copy to cache -> sendFile
    fun handlePickedUri(uri: android.net.Uri) {
        if (pickingFile) return
        pickingFile = true
        scope.launch {
            try {
                val copyRes = withContext(Dispatchers.IO) { FileUriHelper.copyUriToCache(context, uri) }
                copyRes.onSuccess { cachedFile ->
                    ReteEngineHolder.sendFile(convId, cachedFile.absolutePath)
                        .onSuccess {
                            requestReload(markRead = false)
                            Toast.makeText(context, "已加入发送队列：${cachedFile.name}", Toast.LENGTH_SHORT).show()
                        }
                        .onFailure { err ->
                            withContext(Dispatchers.IO) { runCatching { cachedFile.delete() } }
                            Toast.makeText(
                                context,
                                ErrorHumanizer.humanize(err, "发送文件失败，请重试"),
                                Toast.LENGTH_LONG,
                            ).show()
                        }
                }.onFailure { err ->
                    Toast.makeText(
                        context,
                        ErrorHumanizer.humanize(err, "读取所选文件失败"),
                        Toast.LENGTH_SHORT,
                    ).show()
                }
            } finally {
                pickingFile = false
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
        isGroup -> groupDetail?.title?.ifBlank { initialTitle } ?: initialTitle
        activePeer != null -> activePeer.remark.ifBlank { activePeer.displayName }
        else -> initialTitle
    }

    Scaffold(
        contentWindowInsets = WindowInsets(0, 0, 0, 0),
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
                                isGroup -> groupDetail?.let { "${it.memberUserIds.size} 位成员" } ?: "群聊"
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
                        IconButton(onClick = { showMediaCalendarSheet = true }) {
                            Icon(
                                imageVector = Icons.AutoMirrored.Rounded.ManageSearch,
                                contentDescription = "文件与记录",
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        if (isGroup) {
                            IconButton(
                                enabled = groupDetail != null,
                                onClick = { showGroupInfoSheet = true },
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.Groups,
                                    contentDescription = "群信息",
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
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

                if (historyBrowseLabel != null) {
                    Surface(
                        color = MaterialTheme.colorScheme.primaryContainer,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 16.dp, vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text(
                                text = "正在查看 ${historyBrowseLabel.orEmpty()} 的历史消息",
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.reteColors.brandText,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                            TextButton(
                                onClick = ::returnToLatestMessages,
                                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                                modifier = Modifier.height(28.dp),
                            ) {
                                Text(
                                    text = "返回最新消息",
                                    style = MaterialTheme.typography.labelSmall,
                                    fontWeight = FontWeight.SemiBold,
                                    color = MaterialTheme.reteColors.brandText,
                                )
                            }
                        }
                    }
                    HorizontalDivider(color = MaterialTheme.reteColors.subtleDivider, thickness = 0.5.dp)
                }

                if (pickingFile) {
                    LinearProgressIndicator(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(2.dp),
                        color = MaterialTheme.colorScheme.primary,
                        trackColor = MaterialTheme.colorScheme.surfaceVariant,
                    )
                }
            }
        },
        bottomBar = {
            ChatComposerBar(
                text = inputText,
                sending = sendingText,
                onTextChange = {
                    userEditedDraft = true
                    inputText = it
                },
                replyTarget = replyTarget,
                replySenderName = replyTarget?.let { r ->
                    if (r.senderUid == selfUid) "我" else peersById[r.senderUid]?.let { it.remark.ifBlank { it.displayName } } ?: "同事"
                },
                onClearReply = {
                    userEditedDraft = true
                    replyTarget = null
                    pendingReplyId = null
                },
                onOpenAttachments = { if (!pickingFile) showAttachmentSheet = true },
                onSend = {
                    val trimmed = inputText.trim()
                    if (trimmed.isEmpty() || sendingText) return@ChatComposerBar
                    val draftBackup = inputText
                    val replyBackup = replyTarget
                    val pendingReplyBackup = pendingReplyId
                    val replyId = replyBackup?.msgId ?: pendingReplyBackup
                    userEditedDraft = true
                    inputText = ""
                    replyTarget = null
                    pendingReplyId = null
                    sendingText = true
                    scope.launch {
                        ReteEngineHolder.sendText(convId, trimmed, replyId)
                            .onSuccess { res ->
                                ReteEngineHolder.deleteDraft(convId)
                                if (isViewingHistory) {
                                    returnToLatestMessages()
                                } else {
                                    requestReload(markRead = false)
                                }
                                if (res.queuedOffline) {
                                    Toast.makeText(context, "对方离线，消息已暂存待送达", Toast.LENGTH_SHORT).show()
                                }
                            }
                            .onFailure { err ->
                                // Restore draft on failure so user never loses typed text.
                                if (inputText.isEmpty()) inputText = draftBackup
                                if (replyTarget == null) replyTarget = replyBackup
                                if (pendingReplyId == null) pendingReplyId = pendingReplyBackup
                                Toast.makeText(
                                    context,
                                    ErrorHumanizer.humanize(err, "发送失败，内容已保留在输入框"),
                                    Toast.LENGTH_SHORT,
                                ).show()
                            }
                        sendingText = false
                    }
                },
            )
        },
    ) { innerPadding ->
        BoxWithConstraints(
            modifier = Modifier
                .fillMaxSize()
                .background(MaterialTheme.colorScheme.background)
                .padding(innerPadding),
        ) {
            val maxBubbleWidth = (maxWidth * 0.78f).coerceIn(220.dp, 320.dp)

            LazyColumn(
                state = listState,
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                itemsIndexed(
                    items = messages,
                    key = { _, m -> m.msgId },
                    contentType = { _, m -> messageContentType(m) },
                ) { index, msg ->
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
                        val transferLocalExists = transfer?.let {
                            uiState.transferLocalExists[it.transferId] == true
                        } ?: false
                        val isTransferPrompted = transfer != null && transfer.transferId in uiState.promptedTransferIds
                        val isTransferDismissed = transfer != null && transfer.transferId in uiState.dismissedTransferIds
                        val quoted = msg.replyToId?.let { messagesById[it] }
                        val quotedSenderName = quoted?.let { q ->
                            if (q.senderUid == selfUid) "我" else peersById[q.senderUid]?.let {
                                it.remark.ifBlank { it.displayName }
                            } ?: "同事"
                        }
                        val msgReactions = reactionsByMsgId[msg.msgId].orEmpty()
                        val groupTotal = groupDetail?.memberUserIds?.size?.minus(1)?.coerceAtLeast(0) ?: 0
                        val isTransferBusy = transfer != null && transfer.transferId in busyTransferIds

                        ChatMessageRow(
                            msg = msg,
                            isMine = isMine,
                            isSelfChat = isSelfChat,
                            isHighlighted = highlightedMsgId == msg.msgId,
                            maxBubbleWidth = maxBubbleWidth,
                            showSenderName = isGroup && !isMine,
                            senderName = senderName,
                            senderAvatarHash = peersById[msg.senderUid]?.avatarHash,
                            selfUid = selfUid,
                            peersById = peersById,
                            isGroup = isGroup,
                            groupReadCount = groupReadCountByMsgId[msg.msgId] ?: 0,
                            groupTargetCount = groupTotal,
                            transfer = transfer,
                            transferLocalExists = transferLocalExists,
                            isTransferPrompted = isTransferPrompted,
                            isTransferDismissed = isTransferDismissed,
                            autoLimitBytes = autoLimitBytes,
                            isTransferBusy = isTransferBusy,
                            isCardBusy = msg.msgId in pendingCardMsgIds,
                            quotedMessage = quoted,
                            quotedSenderName = quotedSenderName,
                            reactions = msgReactions,
                            onTapQuote = { msg.replyToId?.let(::jumpToMessage) },
                            onTapFailedRetry = {
                                if (msg.msgType == FfiMessageType.TEXT && msg.content.isNotBlank()) {
                                    userEditedDraft = true
                                    inputText = msg.content
                                    Toast.makeText(context, "已填入输入框，可重新发送", Toast.LENGTH_SHORT).show()
                                }
                            },
                            onLongPress = { actionTarget = msg },
                            onOpenImage = { path, title -> viewerImage = path to title },
                            onOpenFile = { path ->
                                FileUriHelper.openFileWithSystemApp(context, path)
                                    .onFailure { err ->
                                        ReteEngineHolder.refreshTransfersAsync()
                                        Toast.makeText(
                                            context,
                                            ErrorHumanizer.humanize(err, "无法打开文件"),
                                            Toast.LENGTH_SHORT,
                                        ).show()
                                    }
                            },
                            onPullTransfer = { tid ->
                                runTransferAction(tid) {
                                    ReteEngineHolder.acceptIncomingFile(tid)
                                        .onSuccess {
                                            Toast.makeText(context, "已开始下载", Toast.LENGTH_SHORT).show()
                                        }
                                        .onFailure { err ->
                                            Toast.makeText(
                                                context,
                                                ErrorHumanizer.humanize(err, "下载失败，请重试"),
                                                Toast.LENGTH_LONG,
                                            ).show()
                                        }
                                }
                            },
                            onPauseTransfer = { tid ->
                                runTransferAction(tid) {
                                    ReteEngineHolder.pauseTransfer(tid)
                                        .onFailure { err ->
                                            Toast.makeText(
                                                context,
                                                ErrorHumanizer.humanize(err, "暂停失败，请重试"),
                                                Toast.LENGTH_SHORT,
                                            ).show()
                                        }
                                }
                            },
                            onResumeTransfer = { tid ->
                                runTransferAction(tid) {
                                    ReteEngineHolder.resumeTransfer(tid)
                                        .onFailure { err ->
                                            Toast.makeText(
                                                context,
                                                ErrorHumanizer.humanize(err, "恢复失败，请重试"),
                                                Toast.LENGTH_SHORT,
                                            ).show()
                                        }
                                }
                            },
                            onCancelTransfer = { tid ->
                                runTransferAction(tid) {
                                    ReteEngineHolder.cancelTransfer(tid)
                                        .onFailure { err ->
                                            Toast.makeText(
                                                context,
                                                ErrorHumanizer.humanize(err, "取消失败，请重试"),
                                                Toast.LENGTH_SHORT,
                                            ).show()
                                        }
                                }
                            },
                            onTapReaction = { emoji ->
                                scope.launch {
                                    ReteEngineHolder.toggleReaction(msg.msgId, emoji)
                                        .onSuccess { requestReload(markRead = false) }
                                        .onFailure { err ->
                                            Toast.makeText(
                                                context,
                                                ErrorHumanizer.humanize(err, "操作失败"),
                                                Toast.LENGTH_SHORT,
                                            ).show()
                                        }
                                }
                            },
                            onTapGroupRead = {
                                val gid = groupId ?: return@ChatMessageRow
                                scope.launch {
                                    ReteEngineHolder.loadGroupReadStatus(gid, msg.msgId)
                                        .onSuccess { groupReadSheet = it }
                                        .onFailure { err ->
                                            Toast.makeText(
                                                context,
                                                ErrorHumanizer.humanize(err, "读取已读列表失败"),
                                                Toast.LENGTH_SHORT,
                                            ).show()
                                        }
                                }
                            },
                            onCardAck = {
                                runCardAction(
                                    msgId = msg.msgId,
                                    action = { ReteEngineHolder.submitCardAck(msg.msgId) },
                                    failFallback = "确认失败，请重试",
                                )
                            },
                            onCardVote = { optIds ->
                                runCardAction(
                                    msgId = msg.msgId,
                                    action = { ReteEngineHolder.submitCardVote(msg.msgId, optIds) },
                                    failFallback = "投票失败，请重试",
                                )
                            },
                            onCardJielong = { entryText ->
                                runCardAction(
                                    msgId = msg.msgId,
                                    action = { ReteEngineHolder.submitCardJielong(msg.msgId, entryText) },
                                    failFallback = "接龙失败，请重试",
                                )
                            },
                            onRaffleAction = { mode ->
                                runCardAction(
                                    msgId = msg.msgId,
                                    action = {
                                        if (mode == "blind_box") {
                                            ReteEngineHolder.drawBlindBoxLot(msg.msgId)
                                        } else {
                                            ReteEngineHolder.joinSignupRaffle(msg.msgId)
                                        }
                                    },
                                    failFallback = "参与失败，请重试",
                                )
                            },
                            onRaffleHostDraw = { mode ->
                                runCardAction(
                                    msgId = msg.msgId,
                                    action = {
                                        if (mode == "blind_box") {
                                            ReteEngineHolder.revealBlindBoxRaffle(msg.msgId)
                                        } else {
                                            ReteEngineHolder.finalizeSignupRaffle(msg.msgId)
                                        }
                                    },
                                    failFallback = "开奖失败，请重试",
                                )
                            },
                        )
                    }
                }
            }

            // Floating pill to return to bottom (and show new message count when scrolled up)
            AnimatedVisibility(
                visible = (!isNearBottom || isViewingHistory) && messages.isNotEmpty(),
                enter = fadeIn() + slideInVertically { it / 2 },
                exit = fadeOut() + slideOutVertically { it / 2 },
                modifier = Modifier
                    .align(Alignment.BottomEnd)
                    .padding(end = 14.dp, bottom = 14.dp),
            ) {
                Surface(
                    shape = RoundedCornerShape(999.dp),
                    color = if (unreadWhileScrolledUp > 0) {
                        MaterialTheme.colorScheme.primary
                    } else {
                        MaterialTheme.colorScheme.surface
                    },
                    shadowElevation = 3.dp,
                    border = if (unreadWhileScrolledUp > 0) null else BorderStroke(0.5.dp, MaterialTheme.colorScheme.outlineVariant),
                    modifier = Modifier.clickable {
                        if (isViewingHistory) {
                            returnToLatestMessages()
                        } else {
                            scope.launch {
                                listState.animateScrollToItem(messages.lastIndex)
                                unreadWhileScrolledUp = 0
                            }
                        }
                    },
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        val fg = if (unreadWhileScrolledUp > 0) {
                            MaterialTheme.colorScheme.onPrimary
                        } else {
                            MaterialTheme.colorScheme.primary
                        }
                        Icon(
                            imageVector = Icons.Rounded.KeyboardArrowDown,
                            contentDescription = "回到底部",
                            tint = fg,
                            modifier = Modifier.size(16.dp),
                        )
                        Text(
                            text = when {
                                unreadWhileScrolledUp > 0 -> "$unreadWhileScrolledUp 条新消息"
                                isViewingHistory -> "返回最新"
                                else -> "回到底部"
                            },
                            style = MaterialTheme.typography.labelMedium,
                            color = fg,
                            maxLines = 1,
                        )
                    }
                }
            }
        }
    }

    // Message Long-Press Action Sheet
    actionTarget?.let { target ->
        val isMine = target.senderUid == selfUid
        val isRecalled = target.status == FfiMessageStatus.RECALLED
        val isFailed = target.status == FfiMessageStatus.FAILED
        ModalBottomSheet(
            onDismissRequest = { actionTarget = null },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            containerColor = MaterialTheme.colorScheme.surface,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 20.dp),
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
                                                .onSuccess { requestReload(markRead = false) }
                                                .onFailure { err ->
                                                    Toast.makeText(
                                                        context,
                                                        ErrorHumanizer.humanize(err, "操作失败"),
                                                        Toast.LENGTH_SHORT,
                                                    ).show()
                                                }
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

                    if (isMine && isFailed && target.msgType == FfiMessageType.TEXT && target.content.isNotBlank()) {
                        SheetActionRow(Icons.Rounded.Edit, "重新编辑并发送") {
                            userEditedDraft = true
                            inputText = target.content
                            actionTarget = null
                        }
                    }
                    SheetActionRow(Icons.AutoMirrored.Rounded.Reply, "引用回复") {
                        userEditedDraft = true
                        replyTarget = target
                        pendingReplyId = null
                        actionTarget = null
                    }
                    SheetActionRow(Icons.AutoMirrored.Rounded.Forward, "转发") {
                        actionTarget = null
                        val parsed = CardParser.parse(target.extraJson, selfUid)
                        when {
                            parsed is CollabCard.Sticker -> {
                                scope.launch {
                                    val casPath = ReteEngineHolder.resolveCasFilePath(parsed.hash)
                                    val exists = casPath != null && withContext(Dispatchers.IO) { File(casPath).isFile }
                                    if (casPath != null && exists) {
                                        forwardPayload = ForwardPayload(
                                            msg = target,
                                            localFilePath = casPath,
                                            displayLabel = "[表情]",
                                        )
                                    } else {
                                        Toast.makeText(context, "表情文件不可用，无法转发", Toast.LENGTH_SHORT).show()
                                    }
                                }
                            }
                            target.msgType == FfiMessageType.IMAGE ||
                                target.msgType == FfiMessageType.FILE ||
                                target.msgType == FfiMessageType.FOLDER -> {
                                val tr = transfersByMsgId[target.msgId]
                                val path = tr?.localPath?.takeIf { tr.state == FfiTransferState.DONE && it.isNotBlank() }
                                val displayName = tr?.fileName.orEmpty().ifBlank { target.content }
                                scope.launch {
                                    val exists = path != null && withContext(Dispatchers.IO) { File(path).isFile }
                                    if (path != null && exists) {
                                        val tag = if (target.msgType == FfiMessageType.IMAGE) "[图片]" else "[文件]"
                                        forwardPayload = ForwardPayload(
                                            msg = target,
                                            localFilePath = path,
                                            displayLabel = "$tag $displayName",
                                        )
                                    } else {
                                        Toast.makeText(context, "请先下载该文件或图片后再转发", Toast.LENGTH_SHORT).show()
                                    }
                                }
                            }
                            target.content.isNotBlank() -> {
                                forwardPayload = ForwardPayload(
                                    msg = target,
                                    localFilePath = null,
                                    displayLabel = target.content,
                                )
                            }
                            else -> {
                                Toast.makeText(context, "该消息暂不支持转发", Toast.LENGTH_SHORT).show()
                            }
                        }
                    }
                    if (target.content.isNotBlank()) {
                        SheetActionRow(Icons.Rounded.ContentCopy, "复制") {
                            val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                            cm?.setPrimaryClip(ClipData.newPlainText("Rete", target.content))
                            Toast.makeText(context, "已复制", Toast.LENGTH_SHORT).show()
                            actionTarget = null
                        }
                    }
                    if (isMine && !isFailed) {
                        SheetActionRow(Icons.AutoMirrored.Rounded.Undo, "撤回消息") {
                            actionTarget = null
                            scope.launch {
                                ReteEngineHolder.recallMessage(target.msgId)
                                    .onSuccess { requestReload(markRead = false) }
                                    .onFailure { err ->
                                        Toast.makeText(
                                            context,
                                            ErrorHumanizer.humanize(err, "撤回失败，请重试"),
                                            Toast.LENGTH_SHORT,
                                        ).show()
                                    }
                            }
                        }
                    }
                }
                SheetActionRow(Icons.Rounded.DeleteOutline, "删除", isDestructive = true) {
                    actionTarget = null
                    deleteConfirmTarget = target
                }
            }
        }
    }

    // Confirm local deletion to prevent accidental taps
    deleteConfirmTarget?.let { target ->
        AlertDialog(
            onDismissRequest = { deleteConfirmTarget = null },
            title = { Text("删除消息") },
            text = { Text("仅在本机删除此条消息记录，不会影响对方设备。") },
            confirmButton = {
                TextButton(onClick = {
                    deleteConfirmTarget = null
                    scope.launch {
                        ReteEngineHolder.deleteMessage(target.msgId)
                            .onSuccess { requestReload(markRead = false) }
                            .onFailure { err ->
                                Toast.makeText(
                                    context,
                                    ErrorHumanizer.humanize(err, "删除失败，请重试"),
                                    Toast.LENGTH_SHORT,
                                ).show()
                            }
                    }
                }) {
                    Text("确认删除", color = MaterialTheme.reteColors.statusBusyText)
                }
            },
            dismissButton = {
                TextButton(onClick = { deleteConfirmTarget = null }) { Text("取消") }
            },
        )
    }

    // Attachment & collaboration card picker sheet (4/8dp balanced grid)
    if (showAttachmentSheet) {
        ModalBottomSheet(
            onDismissRequest = { showAttachmentSheet = false },
            containerColor = MaterialTheme.colorScheme.surface,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(horizontal = 24.dp, vertical = 16.dp),
                verticalArrangement = Arrangement.spacedBy(20.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    AttachmentOption(
                        icon = Icons.Rounded.Image,
                        label = "相册选图",
                        modifier = Modifier.weight(1f),
                    ) {
                        showAttachmentSheet = false
                        photoPicker.launch(
                            PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                        )
                    }
                    AttachmentOption(
                        icon = Icons.AutoMirrored.Rounded.InsertDriveFile,
                        label = "选择文件",
                        modifier = Modifier.weight(1f),
                    ) {
                        showAttachmentSheet = false
                        filePicker.launch(arrayOf("*/*"))
                    }
                    AttachmentOption(
                        icon = Icons.Rounded.TaskAlt,
                        label = "收到通知",
                        modifier = Modifier.weight(1f),
                    ) {
                        showAttachmentSheet = false
                        showAckNoticeSheet = true
                    }
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    AttachmentOption(
                        icon = Icons.Rounded.HowToVote,
                        label = "投票 / 接龙",
                        modifier = Modifier.weight(1f),
                    ) {
                        showAttachmentSheet = false
                        showPollCreateSheet = true
                    }
                    AttachmentOption(
                        icon = Icons.Rounded.Casino,
                        label = "互动抓阄",
                        modifier = Modifier.weight(1f),
                    ) {
                        showAttachmentSheet = false
                        showRaffleCreateSheet = true
                    }
                    Spacer(modifier = Modifier.weight(1f))
                }
                Spacer(modifier = Modifier.height(4.dp))
            }
        }
    }

    if (showAckNoticeSheet) {
        AckNoticeCreateSheet(
            convId = convId,
            onDismiss = { showAckNoticeSheet = false },
            onSent = {
                showAckNoticeSheet = false
                requestReload(markRead = false)
            },
        )
    }

    if (showPollCreateSheet) {
        PollCreateSheet(
            convId = convId,
            onDismiss = { showPollCreateSheet = false },
            onSent = {
                showPollCreateSheet = false
                requestReload(markRead = false)
            },
        )
    }

    if (showRaffleCreateSheet) {
        RaffleCreateSheet(
            convId = convId,
            onDismiss = { showRaffleCreateSheet = false },
            onSent = {
                showRaffleCreateSheet = false
                requestReload(markRead = false)
            },
        )
    }

    // Group read/unread members sheet (scrollable for large groups)
    groupReadSheet?.let { status ->
        val onlineTextColor = MaterialTheme.reteColors.statusOnlineText
        ModalBottomSheet(
            onDismissRequest = { groupReadSheet = null },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            containerColor = MaterialTheme.colorScheme.surface,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = 460.dp)
                    .navigationBarsPadding()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text(
                    text = "消息已读情况（${status.readCount}/${status.totalTargetCount}）",
                    style = MaterialTheme.typography.titleMedium,
                )
                Text(
                    text = "已读 · ${status.readMembers.size}",
                    style = MaterialTheme.typography.labelMedium,
                    color = onlineTextColor,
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
                        val label = p?.let { it.remark.ifBlank { it.displayName } } ?: "成员 (${rm.userId.take(6)})"
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = label,
                                style = MaterialTheme.typography.bodyMedium,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                            Spacer(modifier = Modifier.width(8.dp))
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
                        color = onlineTextColor,
                    )
                } else {
                    status.unreadUserIds.forEach { uid ->
                        val p = peersById[uid]
                        val label = p?.let { it.remark.ifBlank { it.displayName } } ?: "成员 (${uid.take(6)})"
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
                            Toast.makeText(
                                context,
                                ErrorHumanizer.humanize(err, "发送失败，请重试"),
                                Toast.LENGTH_SHORT,
                            ).show()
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

    forwardPayload?.let { payload ->
        ForwardMessageSheet(
            payload = payload,
            uiState = uiState,
            onDismiss = { forwardPayload = null },
            onForwarded = { targetTitle ->
                forwardPayload = null
                Toast.makeText(context, "已转发至 $targetTitle", Toast.LENGTH_SHORT).show()
            },
        )
    }

    if (showGroupInfoSheet && groupDetail != null) {
        groupDetail?.let { detail ->
            GroupInfoSheet(
                groupDetail = detail,
                selfUid = selfUid,
                uiState = uiState,
                onDismiss = { showGroupInfoSheet = false },
                onGroupUpdated = { updated ->
                    groupDetail = updated
                    requestReload(markRead = false)
                },
            )
        }
    }

    if (showMediaCalendarSheet) {
        ConversationMediaCalendarSheet(
            convId = convId,
            onDismiss = { showMediaCalendarSheet = false },
            onOpenImage = { path, title ->
                viewerImage = path to title
            },
            onJumpToDate = { year, month, day ->
                showMediaCalendarSheet = false
                jumpToCalendarDate(year, month, day)
            },
        )
    }
}

private fun messageContentType(msg: FfiMessage): String = when {
    msg.status == FfiMessageStatus.RECALLED -> "recalled"
    msg.msgType == FfiMessageType.SYSTEM -> "system"
    msg.msgType == FfiMessageType.IMAGE -> "image"
    msg.msgType == FfiMessageType.FILE || msg.msgType == FfiMessageType.FOLDER -> "file"
    !msg.extraJson.isNullOrBlank() -> "card"
    else -> "text"
}

@OptIn(ExperimentalFoundationApi::class, ExperimentalLayoutApi::class)
@Composable
private fun ChatMessageRow(
    msg: FfiMessage,
    isMine: Boolean,
    isSelfChat: Boolean,
    isHighlighted: Boolean,
    maxBubbleWidth: Dp,
    showSenderName: Boolean,
    senderName: String,
    senderAvatarHash: String?,
    selfUid: String,
    peersById: Map<String, com.limes.android.ffi.FfiPeerInfo>,
    isGroup: Boolean,
    groupReadCount: Int,
    groupTargetCount: Int,
    transfer: FfiTransfer?,
    transferLocalExists: Boolean,
    isTransferPrompted: Boolean,
    isTransferDismissed: Boolean,
    autoLimitBytes: Long,
    isTransferBusy: Boolean,
    isCardBusy: Boolean,
    quotedMessage: FfiMessage?,
    quotedSenderName: String?,
    reactions: List<FfiMessageReaction>,
    onTapQuote: () -> Unit,
    onTapFailedRetry: () -> Unit,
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
    onRaffleHostDraw: (mode: String) -> Unit,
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
            AvatarBadge(
                name = senderName,
                seed = msg.senderUid,
                size = 34.dp,
                avatarHash = senderAvatarHash,
                isOnline = true,
            )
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
            val border = when {
                isHighlighted -> BorderStroke(1.5.dp, MaterialTheme.colorScheme.primary)
                isMine -> null
                else -> BorderStroke(0.5.dp, colors.bubbleIncomingBorder)
            }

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
                    .widthIn(max = maxBubbleWidth)
                    .combinedClickable(
                        onClick = {},
                        onLongClick = onLongPress,
                    ),
            ) {
                Column(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 9.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    if (msg.replyToId != null) {
                        Surface(
                            shape = RoundedCornerShape(6.dp),
                            color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.65f),
                            modifier = Modifier.clickable(onClick = onTapQuote),
                        ) {
                            val quoteText = if (quotedMessage != null) {
                                val preview = when {
                                    quotedMessage.status == FfiMessageStatus.RECALLED -> "消息已撤回"
                                    quotedMessage.msgType == FfiMessageType.IMAGE -> "[图片]"
                                    quotedMessage.msgType == FfiMessageType.FILE -> "[文件] ${quotedMessage.content}"
                                    else -> quotedMessage.content
                                }
                                "${quotedSenderName.orEmpty()}：$preview"
                            } else {
                                "原消息已删除或不在当前记录中"
                            }
                            Text(
                                text = quoteText,
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 2,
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
                                busy = isCardBusy,
                                onAck = onCardAck,
                            )
                        }

                        parsedCard is CollabCard.Poll -> {
                            PollOrJielongCardContent(
                                msgId = msg.msgId,
                                card = parsedCard,
                                selfUid = selfUid,
                                busy = isCardBusy,
                                onVote = onCardVote,
                                onJielong = onCardJielong,
                            )
                        }

                        parsedCard is CollabCard.Raffle -> {
                            RaffleCardContent(
                                card = parsedCard,
                                isHost = isMine,
                                selfUid = selfUid,
                                peersById = peersById,
                                busy = isCardBusy,
                                onAction = { onRaffleAction(parsedCard.mode) },
                                onHostDraw = { onRaffleHostDraw(parsedCard.mode) },
                            )
                        }

                        (msg.msgType == FfiMessageType.IMAGE && transfer != null && transferLocalExists) ||
                            (msg.msgType == FfiMessageType.FILE &&
                                transfer?.state == FfiTransferState.DONE &&
                                transferLocalExists &&
                                FileUriHelper.isImageFilename(transfer.fileName)) -> {
                            val imgPath = transfer?.localPath?.takeIf { it.isNotBlank() }
                            if (imgPath != null) {
                                FileImageThumbnail(
                                    filePath = imgPath,
                                    title = transfer.fileName,
                                    onOpen = onOpenImage,
                                )
                            } else {
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.Image,
                                        contentDescription = null,
                                        tint = bubbleFg.copy(alpha = 0.72f),
                                        modifier = Modifier.size(16.dp),
                                    )
                                    Text(
                                        text = msg.content.ifBlank { "图片" },
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = bubbleFg,
                                    )
                                }
                            }
                        }

                        msg.msgType == FfiMessageType.FILE || msg.msgType == FfiMessageType.FOLDER || msg.msgType == FfiMessageType.IMAGE -> {
                            FileBubbleCard(
                                fallbackName = msg.content,
                                transfer = transfer,
                                localExists = transferLocalExists,
                                isPrompted = isTransferPrompted,
                                isDismissed = isTransferDismissed,
                                autoLimitBytes = autoLimitBytes,
                                busy = isTransferBusy,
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
                                softWrap = true,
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
                        FfiMessageStatus.SENT,
                        FfiMessageStatus.DELIVERED,
                        -> if (isSelfChat) "已发送" else "未读"
                        FfiMessageStatus.READ -> "已读"
                        FfiMessageStatus.FAILED -> "发送失败 · 点此重编"
                        FfiMessageStatus.RECALLED -> ""
                    }
                    if (statusLabel.isNotEmpty()) {
                        if (msg.status == FfiMessageStatus.FAILED) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(2.dp),
                                modifier = Modifier.clickable(onClick = onTapFailedRetry),
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.ErrorOutline,
                                    contentDescription = "发送失败",
                                    tint = colors.statusBusyText,
                                    modifier = Modifier.size(12.dp),
                                )
                                Text(
                                    text = statusLabel,
                                    style = MaterialTheme.typography.labelSmall,
                                    color = colors.statusBusyText,
                                )
                            }
                        } else {
                            Text(
                                text = statusLabel,
                                style = MaterialTheme.typography.labelSmall,
                                color = if (msg.status == FfiMessageStatus.READ) {
                                    colors.statusOnlineText
                                } else {
                                    MaterialTheme.colorScheme.onSurfaceVariant
                                },
                            )
                        }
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
    localExists: Boolean,
    isPrompted: Boolean,
    isDismissed: Boolean,
    autoLimitBytes: Long,
    busy: Boolean,
    onOpen: (String) -> Unit,
    onPull: (String) -> Unit,
    onPause: (String) -> Unit,
    onResume: (String) -> Unit,
    onCancel: (String) -> Unit,
) {
    val colors = MaterialTheme.reteColors
    val fileName = transfer?.fileName ?: fallbackName
    val total = transfer?.totalSize?.toLong() ?: 0L
    val transferred = transfer?.transferred?.toLong() ?: 0L
    val progress = if (total > 0L) (transferred.toFloat() / total.toFloat()).coerceIn(0f, 1f) else 0f
    val isSend = transfer?.direction == com.limes.android.ffi.FfiTransferDirection.SEND
    val cardKind = if (transfer != null) {
        classifyAndroidTransferCard(
            isSend = isSend,
            isDone = transfer.state == FfiTransferState.DONE,
            isPendingManual = transfer.state == FfiTransferState.PENDING_MANUAL,
            localPath = transfer.localPath,
            localExists = localExists,
            isPrompted = isPrompted,
            isDismissed = isDismissed,
        )
    } else {
        AndroidTransferCardKind.OTHER
    }

    Column(
        modifier = Modifier
            .widthIn(min = 210.dp, max = 260.dp)
            .clickable(
                enabled = transfer != null &&
                    localExists &&
                    transfer.localPath.isNotBlank() &&
                    (isSend || transfer.state == FfiTransferState.DONE),
            ) {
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

        when {
            transfer == null -> Unit

            cardKind == AndroidTransferCardKind.LOCAL_READY -> {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.FolderOpen,
                        contentDescription = null,
                        tint = colors.statusOnlineText,
                        modifier = Modifier.size(14.dp),
                    )
                    Text(
                        text = "已完成 · 点击打开",
                        style = MaterialTheme.typography.labelSmall,
                        color = colors.statusOnlineText,
                    )
                }
            }

            cardKind == AndroidTransferCardKind.REDOWNLOAD -> {
                Text(
                    text = "本地文件已移除，可重新下载",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Button(
                    enabled = !busy,
                    onClick = { onPull(transfer.transferId) },
                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp),
                    modifier = Modifier.height(34.dp),
                ) {
                    Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.width(4.dp))
                    Text("重新下载", style = MaterialTheme.typography.labelMedium)
                }
            }

            cardKind == AndroidTransferCardKind.ASK_OFFER -> {
                Text(
                    text = if (total > autoLimitBytes) "文件较大，请确认是否接收" else "收到文件，请确认是否接收",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Button(
                    enabled = !busy,
                    onClick = { onPull(transfer.transferId) },
                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp),
                    modifier = Modifier.height(34.dp),
                ) {
                    Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.width(4.dp))
                    Text("接收", style = MaterialTheme.typography.labelMedium)
                }
            }

            cardKind == AndroidTransferCardKind.ON_DEMAND_SYNC -> {
                Text(
                    text = "已同步记录，点击下载至本机",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Button(
                    enabled = !busy,
                    onClick = { onPull(transfer.transferId) },
                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp),
                    modifier = Modifier.height(34.dp),
                ) {
                    Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.width(4.dp))
                    Text("下载", style = MaterialTheme.typography.labelMedium)
                }
            }

            transfer.state == FfiTransferState.QUEUED || transfer.state == FfiTransferState.TRANSFERRING -> {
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
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = if (total > 0L) "${formatBytes(transferred)} / ${formatBytes(total)}" else "等待传输…",
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    IconButton(
                        enabled = !busy,
                        onClick = { onPause(transfer.transferId) },
                        modifier = Modifier.size(36.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Pause,
                            contentDescription = "暂停",
                            tint = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                    IconButton(
                        enabled = !busy,
                        onClick = { onCancel(transfer.transferId) },
                        modifier = Modifier.size(36.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = "取消",
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                }
            }

            transfer.state == FfiTransferState.PAUSED || transfer.state == FfiTransferState.FAILED -> {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = if (transfer.state == FfiTransferState.PAUSED) "已暂停，可断点续传" else "传输中断",
                        style = MaterialTheme.typography.labelSmall,
                        color = if (transfer.state == FfiTransferState.PAUSED) colors.statusAwayText else colors.statusBusyText,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(
                        enabled = !busy,
                        onClick = { onResume(transfer.transferId) },
                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                    ) {
                        Icon(
                            imageVector = if (transfer.state == FfiTransferState.PAUSED) Icons.Rounded.PlayArrow else Icons.Rounded.Refresh,
                            contentDescription = null,
                            modifier = Modifier.size(15.dp),
                        )
                        Spacer(modifier = Modifier.width(3.dp))
                        Text(
                            text = if (transfer.state == FfiTransferState.PAUSED) "继续" else "重试",
                            style = MaterialTheme.typography.labelSmall,
                            maxLines = 1,
                        )
                    }
                }
            }

            transfer.state == FfiTransferState.DONE -> {
                Text(
                    text = if (isSend) "已发送 · 本地文件已移除" else "已完成",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            transfer.state == FfiTransferState.CANCELED -> {
                Text("已取消", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }

            else -> Unit
        }
    }
}

private sealed interface ThumbState {
    data object Loading : ThumbState
    data class Loaded(val bitmap: Bitmap) : ThumbState
    data object Failed : ThumbState
}

@Composable
private fun FileImageThumbnail(
    filePath: String,
    title: String,
    onOpen: (path: String, title: String) -> Unit,
) {
    var state by remember(filePath) { mutableStateOf<ThumbState>(ThumbState.Loading) }
    LaunchedEffect(filePath) {
        state = ThumbState.Loading
        val bmp = withContext(Dispatchers.IO) {
            SafeBitmapLoader.loadThumbnail(filePath, SafeBitmapLoader.THUMBNAIL_MAX_DIM_PX)
        }
        state = if (bmp != null) ThumbState.Loaded(bmp) else ThumbState.Failed
    }

    when (val current = state) {
        ThumbState.Loading -> {
            Box(
                modifier = Modifier
                    .size(width = 160.dp, height = 120.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .background(MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.7f)),
                contentAlignment = Alignment.Center,
            ) {
                CircularProgressIndicator(
                    modifier = Modifier.size(20.dp),
                    strokeWidth = 2.dp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.65f),
                )
            }
        }

        is ThumbState.Loaded -> {
            val imgBitmap = remember(current.bitmap) { current.bitmap.asImageBitmap() }
            Image(
                bitmap = imgBitmap,
                contentDescription = title,
                contentScale = ContentScale.Crop,
                modifier = Modifier
                    .widthIn(min = 120.dp, max = 220.dp)
                    .heightIn(min = 90.dp, max = 240.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .clickable { onOpen(filePath, title) },
            )
        }

        ThumbState.Failed -> {
            Row(
                modifier = Modifier
                    .clip(RoundedCornerShape(10.dp))
                    .background(MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.65f))
                    .padding(horizontal = 12.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.BrokenImage,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(18.dp),
                )
                Text(
                    text = "图片不可用",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

@Composable
private fun CasImageThumbnail(
    hashHex: String,
    title: String,
    onOpen: (path: String, title: String) -> Unit,
) {
    var resolvedPath by remember(hashHex) { mutableStateOf<String?>(null) }
    var lookupDone by remember(hashHex) { mutableStateOf(false) }

    LaunchedEffect(hashHex) {
        lookupDone = false
        resolvedPath = ReteEngineHolder.resolveCasFilePath(hashHex)
        lookupDone = true
    }

    val path = resolvedPath
    when {
        path != null -> FileImageThumbnail(filePath = path, title = title, onOpen = onOpen)
        !lookupDone -> {
            Box(
                modifier = Modifier
                    .size(width = 120.dp, height = 96.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .background(MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.6f)),
                contentAlignment = Alignment.Center,
            ) {
                CircularProgressIndicator(
                    modifier = Modifier.size(18.dp),
                    strokeWidth = 2.dp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f),
                )
            }
        }
        else -> {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                modifier = Modifier.padding(vertical = 4.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.BrokenImage,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(16.dp),
                )
                Text(
                    text = "表情已失效",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

@Composable
private fun AckNoticeCardContent(
    card: CollabCard.AckNotice,
    body: String,
    selfUid: String,
    busy: Boolean,
    onAck: () -> Unit,
) {
    val alreadyAcked = card.ackedUserIds.containsKey(selfUid)
    val onlineTextColor = MaterialTheme.reteColors.statusOnlineText
    Column(verticalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.widthIn(min = 200.dp)) {
        Text(
            text = card.title.ifBlank { "确认通知" },
            style = MaterialTheme.typography.titleSmall,
            fontWeight = FontWeight.SemiBold,
        )
        if (body.isNotBlank()) {
            Text(text = body, style = MaterialTheme.typography.bodySmall)
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "已确认 ${card.ackedUserIds.size} 人",
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.weight(1f),
            )
            if (alreadyAcked) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                    Icon(Icons.Rounded.CheckCircle, contentDescription = null, tint = onlineTextColor, modifier = Modifier.size(15.dp))
                    Text("已收到", style = MaterialTheme.typography.labelSmall, color = onlineTextColor)
                }
            } else {
                Button(
                    enabled = !busy,
                    onClick = onAck,
                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                    modifier = Modifier.height(32.dp),
                ) {
                    Text(if (busy) "提交中…" else "我已收到", style = MaterialTheme.typography.labelSmall, maxLines = 1)
                }
            }
        }
    }
}

@Composable
private fun PollOrJielongCardContent(
    msgId: String,
    card: CollabCard.Poll,
    selfUid: String,
    busy: Boolean,
    onVote: (List<String>) -> Unit,
    onJielong: (String) -> Unit,
) {
    var jielongInput by remember(msgId) { mutableStateOf(card.entriesByUser[selfUid].orEmpty()) }
    var showAllEntries by remember(msgId) { mutableStateOf(false) }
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
            val allEntries = card.entriesByUser.values.toList()
            val visibleEntries = if (showAllEntries) allEntries else allEntries.take(6)
            visibleEntries.forEachIndexed { i, entry ->
                Text(
                    text = "${i + 1}. $entry",
                    style = MaterialTheme.typography.bodySmall,
                )
            }
            if (allEntries.size > 6) {
                Text(
                    text = if (showAllEntries) "收起" else "展开其余 ${allEntries.size - 6} 条",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.clickable { showAllEntries = !showAllEntries },
                )
            }
            if (!card.closed) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    OutlinedTextField(
                        value = jielongInput,
                        onValueChange = { jielongInput = it.take(80) },
                        enabled = !busy,
                        placeholder = { Text("输入接龙内容", style = MaterialTheme.typography.bodySmall) },
                        textStyle = MaterialTheme.typography.bodySmall,
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(
                        enabled = !busy && jielongInput.isNotBlank(),
                        onClick = { onJielong(jielongInput.trim()) },
                    ) { Text(if (busy) "提交中" else "提交", maxLines = 1) }
                }
            }
        } else {
            val isMulti = card.mode == "multi"
            card.options.forEach { opt ->
                val count = card.votesByUser.values.count { opt.id in it }
                val selected = opt.id in myVotes
                OutlinedButton(
                    enabled = !busy && !card.closed,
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
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = opt.label,
                            style = MaterialTheme.typography.bodySmall,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(
                            text = "$count 票",
                            style = MaterialTheme.typography.labelSmall,
                            maxLines = 1,
                        )
                    }
                }
            }
            Text(
                text = "共 ${card.votesByUser.size} 人参与" + if (isMulti) " · 多选" else " · 单选",
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        if (card.closed) {
            Text("已截止", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
private fun RaffleCardContent(
    card: CollabCard.Raffle,
    isHost: Boolean,
    selfUid: String,
    peersById: Map<String, com.limes.android.ffi.FfiPeerInfo>,
    busy: Boolean,
    onAction: () -> Unit,
    onHostDraw: () -> Unit,
) {
    val isBlindBox = card.mode == "blind_box"
    val alreadyActed = if (isBlindBox) {
        selfUid in card.drawnUserIds
    } else {
        selfUid in card.joinedUserIds
    }
    val modeLabel = if (isBlindBox) {
        if (card.revealMode == "immediate") "盲盒签筒 · 即抽即看" else "盲盒签筒 · 抽完揭晓"
    } else {
        when (card.subMode) {
            "order" -> "报名抽签 · 随机排序"
            "group" -> "报名抽签 · 分 ${card.groupCount} 组"
            else -> "报名抽签 · 抽 ${card.drawCount} 人"
        }
    }
    val canHostFinalizeSignup = !isBlindBox && isHost && !card.finalized &&
        card.participantCount >= if (card.subMode == "group") 2 else 1
    val canHostRevealBlindBox = isBlindBox && isHost && !card.finalized && card.hasHostSeedLocal

    Column(verticalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.widthIn(min = 210.dp)) {
        Text(text = "抓阄 · ${card.title}", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
        Text(text = modeLabel, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.reteColors.brandText)
        if (card.description.isNotBlank()) {
            Text(card.description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Text(
            text = if (isBlindBox) {
                "已抽 ${card.drawnUserIds.size}/${card.poolSize}"
            } else {
                val cap = card.maxParticipants?.let { "/$it" }.orEmpty()
                "已报名 ${card.participantCount}$cap 人"
            },
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        card.myLotText?.let { lot ->
            Surface(shape = RoundedCornerShape(8.dp), color = MaterialTheme.colorScheme.primaryContainer) {
                Text(
                    text = "我的签位：$lot",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.reteColors.brandText,
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                )
            }
        }
        if (card.finalized) {
            if (isBlindBox && card.drawsByUser.isNotEmpty()) {
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    card.drawsByUser.entries.take(8).forEach { (uid, entry) ->
                        val who = if (uid == selfUid) "我" else peersById[uid]?.let { it.remark.ifBlank { it.displayName } } ?: uid.take(6)
                        val lot = entry.lotText ?: "已抽签"
                        Text(
                            text = "$who：$lot",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurface,
                        )
                    }
                }
            } else if (!isBlindBox && card.finalizedParticipants.isNotEmpty()) {
                val names = card.finalizedParticipants.map { uid ->
                    if (uid == selfUid) "我" else peersById[uid]?.let { it.remark.ifBlank { it.displayName } } ?: uid.take(6)
                }
                Text(
                    text = "已开奖（${names.size} 人参与：${names.take(6).joinToString("、")}${if (names.size > 6) " 等" else ""}）",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.reteColors.statusOnlineText,
                )
            } else if (card.myLotText == null) {
                Text(
                    text = "已开奖",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        } else {
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (!alreadyActed) {
                    val canDrawSelf = !isBlindBox || !isHost || card.hasHostSeedLocal
                    if (canDrawSelf) {
                        Button(
                            enabled = !busy,
                            onClick = onAction,
                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                            modifier = Modifier.height(32.dp),
                        ) {
                            Text(
                                text = when {
                                    busy -> "提交中…"
                                    isBlindBox -> "抽取一签"
                                    else -> "参与抽签"
                                },
                                style = MaterialTheme.typography.labelSmall,
                                maxLines = 1,
                            )
                        }
                    }
                } else if (!isBlindBox) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.CheckCircle,
                            contentDescription = null,
                            tint = MaterialTheme.reteColors.statusOnlineText,
                            modifier = Modifier.size(14.dp),
                        )
                        Text(
                            text = "已报名",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.reteColors.statusOnlineText,
                        )
                    }
                }

                if (canHostFinalizeSignup || canHostRevealBlindBox) {
                    OutlinedButton(
                        enabled = !busy,
                        onClick = onHostDraw,
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                        modifier = Modifier.height(32.dp),
                    ) {
                        Text(
                            text = if (isBlindBox) "公布盲盒" else "立即开奖",
                            style = MaterialTheme.typography.labelSmall,
                            maxLines = 1,
                        )
                    }
                }
            }
            if (isBlindBox && isHost && !card.hasHostSeedLocal) {
                Text(
                    text = "请在发起设备揭晓盲盒",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

@Composable
private fun ChatComposerBar(
    text: String,
    sending: Boolean,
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
            .windowInsetsPadding(WindowInsets.navigationBars.union(WindowInsets.ime)),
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
                    IconButton(onClick = onClearReply, modifier = Modifier.size(28.dp)) {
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
                val canSend = text.isNotBlank() && !sending
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = if (canSend) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceVariant,
                    modifier = Modifier
                        .size(44.dp)
                        .clickable(enabled = canSend, onClick = onSend),
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        if (sending) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(18.dp),
                                strokeWidth = 2.dp,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        } else {
                            Icon(
                                imageVector = Icons.AutoMirrored.Rounded.Send,
                                contentDescription = "发送",
                                tint = if (canSend) {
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
}

@Composable
private fun SheetActionRow(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    label: String,
    isDestructive: Boolean = false,
    onClick: () -> Unit,
) {
    val tint = if (isDestructive) MaterialTheme.reteColors.statusBusyText else MaterialTheme.colorScheme.onSurface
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
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    Column(
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
        modifier = modifier.clickable(onClick = onClick),
    ) {
        Surface(
            shape = RoundedCornerShape(14.dp),
            color = MaterialTheme.colorScheme.primaryContainer,
            modifier = Modifier.size(54.dp),
        ) {
            Icon(
                imageVector = icon,
                contentDescription = label,
                tint = MaterialTheme.colorScheme.primary,
                modifier = Modifier.padding(14.dp),
            )
        }
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AckNoticeCreateSheet(
    convId: String,
    onDismiss: () -> Unit,
    onSent: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var title by remember { mutableStateOf("") }
    var body by remember { mutableStateOf("") }
    var sending by remember { mutableStateOf(false) }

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
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text("发起收到通知", style = MaterialTheme.typography.titleLarge)
            OutlinedTextField(
                value = title,
                onValueChange = { title = it.take(80) },
                enabled = !sending,
                label = { Text("通知标题（可选）") },
                placeholder = { Text("例如：周例会时间变更") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            OutlinedTextField(
                value = body,
                onValueChange = { body = it },
                enabled = !sending,
                label = { Text("通知正文") },
                placeholder = { Text("成员点击「我已收到」即可自动统计确认人数") },
                maxLines = 5,
                modifier = Modifier.fillMaxWidth(),
            )
            Button(
                enabled = !sending && body.isNotBlank(),
                onClick = {
                    sending = true
                    scope.launch {
                        ReteEngineHolder.sendAckNotice(
                            convId = convId,
                            title = title.trim().ifBlank { "重要通知" },
                            body = body.trim(),
                        ).onSuccess {
                            onSent()
                        }.onFailure { err ->
                            Toast.makeText(
                                context,
                                ErrorHumanizer.humanize(err, "发送通知失败，请重试"),
                                Toast.LENGTH_SHORT,
                            ).show()
                        }
                        sending = false
                    }
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(if (sending) "发送中…" else "发送通知")
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun PollCreateSheet(
    convId: String,
    onDismiss: () -> Unit,
    onSent: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var mode by remember { mutableStateOf(FfiPollMode.SINGLE) }
    var title by remember { mutableStateOf("") }
    var description by remember { mutableStateOf("") }
    var options by remember { mutableStateOf(listOf("", "")) }
    var sending by remember { mutableStateOf(false) }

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
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text("发起投票 / 接龙", style = MaterialTheme.typography.titleLarge)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                listOf(
                    FfiPollMode.SINGLE to "单选投票",
                    FfiPollMode.MULTI to "多选投票",
                    FfiPollMode.JIELONG to "自由接龙",
                ).forEach { (m, label) ->
                    FilterChip(
                        selected = mode == m,
                        onClick = { mode = m },
                        label = { Text(label) },
                        colors = FilterChipDefaults.filterChipColors(
                            selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                            selectedLabelColor = MaterialTheme.reteColors.brandText,
                        ),
                    )
                }
            }
            OutlinedTextField(
                value = title,
                onValueChange = { title = it.take(120) },
                enabled = !sending,
                label = { Text("主题") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            OutlinedTextField(
                value = description,
                onValueChange = { description = it.take(300) },
                enabled = !sending,
                label = { Text("补充说明（可选）") },
                maxLines = 2,
                modifier = Modifier.fillMaxWidth(),
            )
            if (mode != FfiPollMode.JIELONG) {
                options.forEachIndexed { idx, value ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        OutlinedTextField(
                            value = value,
                            onValueChange = { updated ->
                                options = options.toMutableList().also { it[idx] = updated.take(80) }
                            },
                            enabled = !sending,
                            label = { Text("选项 ${idx + 1}") },
                            singleLine = true,
                            modifier = Modifier.weight(1f),
                        )
                        if (options.size > 2) {
                            IconButton(
                                enabled = !sending,
                                onClick = {
                                    options = options.toMutableList().also { it.removeAt(idx) }
                                },
                            ) {
                                Icon(Icons.Rounded.Close, contentDescription = "删除选项", modifier = Modifier.size(18.dp))
                            }
                        }
                    }
                }
                if (options.size < 12) {
                    TextButton(
                        enabled = !sending,
                        onClick = { options = options + "" },
                    ) {
                        Text("+ 添加选项")
                    }
                }
            }
            val cleanedOpts = options.map { it.trim() }.filter { it.isNotEmpty() }
            val canSubmit = !sending && title.isNotBlank() && (
                mode == FfiPollMode.JIELONG || cleanedOpts.size >= 2
                )
            Button(
                enabled = canSubmit,
                onClick = {
                    sending = true
                    scope.launch {
                        ReteEngineHolder.sendPollCard(
                            convId = convId,
                            mode = mode,
                            title = title.trim(),
                            description = description.trim(),
                            options = if (mode == FfiPollMode.JIELONG) emptyList() else cleanedOpts,
                        ).onSuccess {
                            onSent()
                        }.onFailure { err ->
                            Toast.makeText(
                                context,
                                ErrorHumanizer.humanize(err, "发起失败，请重试"),
                                Toast.LENGTH_SHORT,
                            ).show()
                        }
                        sending = false
                    }
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(if (sending) "发起中…" else if (mode == FfiPollMode.JIELONG) "发起接龙" else "发起投票")
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun RaffleCreateSheet(
    convId: String,
    onDismiss: () -> Unit,
    onSent: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var mode by remember { mutableStateOf("signup") } // "signup" | "blind_box"
    var subMode by remember { mutableStateOf(FfiRaffleSubMode.DRAW) }
    var revealMode by remember { mutableStateOf(FfiBlindBoxRevealMode.AFTER_ALL_DRAWN) }
    var title by remember { mutableStateOf("") }
    var description by remember { mutableStateOf("") }
    var drawCountText by remember { mutableStateOf("1") }
    var groupCountText by remember { mutableStateOf("2") }
    var maxParticipantsText by remember { mutableStateOf("") }
    var poolText by remember { mutableStateOf("") }
    var sending by remember { mutableStateOf(false) }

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
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text("发起互动抓阄", style = MaterialTheme.typography.titleLarge)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(
                    selected = mode == "signup",
                    onClick = { mode = "signup" },
                    label = { Text("报名抽签") },
                    colors = FilterChipDefaults.filterChipColors(
                        selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                        selectedLabelColor = MaterialTheme.reteColors.brandText,
                    ),
                )
                FilterChip(
                    selected = mode == "blind_box",
                    onClick = { mode = "blind_box" },
                    label = { Text("盲盒签筒") },
                    colors = FilterChipDefaults.filterChipColors(
                        selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                        selectedLabelColor = MaterialTheme.reteColors.brandText,
                    ),
                )
            }
            OutlinedTextField(
                value = title,
                onValueChange = { title = it.take(120) },
                enabled = !sending,
                label = { Text("抓阄主题") },
                placeholder = { Text(if (mode == "signup") "例如：本周值班抽签" else "例如：年终分组盲盒") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            OutlinedTextField(
                value = description,
                onValueChange = { description = it.take(300) },
                enabled = !sending,
                label = { Text("规则说明（可选）") },
                maxLines = 2,
                modifier = Modifier.fillMaxWidth(),
            )

            if (mode == "signup") {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf(
                        FfiRaffleSubMode.DRAW to "抽人",
                        FfiRaffleSubMode.ORDER to "随机排序",
                        FfiRaffleSubMode.GROUP to "平均分组",
                    ).forEach { (sm, label) ->
                        FilterChip(
                            selected = subMode == sm,
                            onClick = { subMode = sm },
                            label = { Text(label) },
                            colors = FilterChipDefaults.filterChipColors(
                                selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                                selectedLabelColor = MaterialTheme.reteColors.brandText,
                            ),
                        )
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    if (subMode == FfiRaffleSubMode.DRAW) {
                        OutlinedTextField(
                            value = drawCountText,
                            onValueChange = { drawCountText = it.filter(Char::isDigit).take(2) },
                            enabled = !sending,
                            label = { Text("抽取人数") },
                            singleLine = true,
                            modifier = Modifier.weight(1f),
                        )
                    } else if (subMode == FfiRaffleSubMode.GROUP) {
                        OutlinedTextField(
                            value = groupCountText,
                            onValueChange = { groupCountText = it.filter(Char::isDigit).take(2) },
                            enabled = !sending,
                            label = { Text("分组数量") },
                            singleLine = true,
                            modifier = Modifier.weight(1f),
                        )
                    }
                    OutlinedTextField(
                        value = maxParticipantsText,
                        onValueChange = { maxParticipantsText = it.filter(Char::isDigit).take(3) },
                        enabled = !sending,
                        label = { Text("人数上限（可选）") },
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                    )
                }
            } else {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilterChip(
                        selected = revealMode == FfiBlindBoxRevealMode.AFTER_ALL_DRAWN,
                        onClick = { revealMode = FfiBlindBoxRevealMode.AFTER_ALL_DRAWN },
                        label = { Text("抽完统一揭晓") },
                        colors = FilterChipDefaults.filterChipColors(
                            selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                            selectedLabelColor = MaterialTheme.reteColors.brandText,
                        ),
                    )
                    FilterChip(
                        selected = revealMode == FfiBlindBoxRevealMode.IMMEDIATE,
                        onClick = { revealMode = FfiBlindBoxRevealMode.IMMEDIATE },
                        label = { Text("即抽即看") },
                        colors = FilterChipDefaults.filterChipColors(
                            selectedContainerColor = MaterialTheme.colorScheme.primaryContainer,
                            selectedLabelColor = MaterialTheme.reteColors.brandText,
                        ),
                    )
                }
                OutlinedTextField(
                    value = poolText,
                    onValueChange = { poolText = it },
                    enabled = !sending,
                    label = { Text("签面池（每行一签，至少 2 签）") },
                    placeholder = { Text("一等奖\n二等奖\n三等奖") },
                    minLines = 3,
                    maxLines = 6,
                    modifier = Modifier.fillMaxWidth(),
                )
            }

            val poolItems = poolText.lines().map { it.trim() }.filter { it.isNotEmpty() }
            val canSubmit = !sending && title.isNotBlank() && (
                mode == "signup" || poolItems.size >= 2
                )
            Button(
                enabled = canSubmit,
                onClick = {
                    sending = true
                    scope.launch {
                        val res = if (mode == "signup") {
                            val drawCount = drawCountText.toUShortOrNull()?.coerceIn(1u, 64u) ?: 1u
                            val groupCount = groupCountText.toUShortOrNull()?.coerceIn(2u, 32u) ?: 2u
                            val maxParts = maxParticipantsText.toUShortOrNull()?.takeIf { it >= 2u }
                            ReteEngineHolder.sendSignupRaffleCard(
                                convId = convId,
                                title = title.trim(),
                                description = description.trim(),
                                subMode = subMode,
                                drawCount = drawCount,
                                groupCount = groupCount,
                                maxParticipants = maxParts,
                            )
                        } else {
                            ReteEngineHolder.sendBlindBoxRaffleCard(
                                convId = convId,
                                title = title.trim(),
                                description = description.trim(),
                                pool = poolItems,
                                revealMode = revealMode,
                            )
                        }
                        res.onSuccess {
                            onSent()
                        }.onFailure { err ->
                            Toast.makeText(
                                context,
                                ErrorHumanizer.humanize(err, "发起抓阄失败，请重试"),
                                Toast.LENGTH_SHORT,
                            ).show()
                        }
                        sending = false
                    }
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(if (sending) "发起中…" else "发起抓阄")
            }
        }
    }
}
