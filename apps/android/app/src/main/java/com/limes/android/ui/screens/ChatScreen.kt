package com.limes.android.ui.screens

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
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
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.ManageSearch
import androidx.compose.material.icons.rounded.Campaign
import androidx.compose.material.icons.rounded.Groups
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.NotificationsActive
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.limes.android.core.BurnMeta
import com.limes.android.core.CardParser
import com.limes.android.core.CollabCard
import com.limes.android.core.FileUriHelper
import com.limes.android.core.GroupFileMeta
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.core.mergeConversationTransfers
import com.limes.android.core.resolveMessageTransferView
import com.limes.android.core.selectForwardableTransfer
import com.limes.android.ffi.FfiCoreEvent
import com.limes.android.ffi.FfiGroupDetail
import com.limes.android.ffi.FfiGroupReadStatus
import com.limes.android.ffi.FfiMessage
import com.limes.android.ffi.FfiMessageReaction
import com.limes.android.ffi.FfiMessageStatus
import com.limes.android.ffi.FfiMessageType
import com.limes.android.ffi.FfiRouteKind
import com.limes.android.ffi.FfiTransfer
import com.limes.android.ffi.FfiTransferState
import com.limes.android.ui.components.BurnImageViewerDialog
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.ImageViewerDialog
import com.limes.android.ui.components.RouteChip
import com.limes.android.ui.components.formatDateDivider
import com.limes.android.ui.components.isSameCalendarDay
import com.limes.android.ui.components.presenceLabel
import com.limes.android.ui.screens.chat.AckNoticeCreateSheet
import com.limes.android.ui.screens.chat.ChatAttachmentSheet
import com.limes.android.ui.screens.chat.ChatComposerBar
import com.limes.android.ui.screens.chat.ChatMessageRow
import com.limes.android.ui.screens.chat.DeleteMessageConfirmDialog
import com.limes.android.ui.screens.chat.GroupReadStatusSheet
import com.limes.android.ui.screens.chat.MessageActionSheet
import com.limes.android.ui.screens.chat.PollCreateSheet
import com.limes.android.ui.screens.chat.RaffleCreateSheet
import com.limes.android.ui.screens.chat.messageContentType
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

private class BurnImageViewerState(
    val msgId: String,
    val bytes: ByteArray,
    val burnMeta: BurnMeta,
    val isMine: Boolean,
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ChatScreen(
    convId: String,
    initialTitle: String,
    uiState: ReteUiState,
    onBack: () -> Unit,
    onBurnSecureActiveChanged: (Boolean) -> Unit = {},
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val listState = rememberLazyListState()
    val density = LocalDensity.current

    val isSelfChat = convId == SELF_CONV_ID
    val isGroup = convId.startsWith("grp:")
    val groupId = if (isGroup) convId.removePrefix("grp:") else null
    val peerUid = if (convId.startsWith("dm:")) convId.removePrefix("dm:") else null
    val burnSupported = !isSelfChat && !isGroup && peerUid != null
    val selfUid = uiState.profile?.userId.orEmpty()

    val peersById = remember(uiState.peers) { uiState.peers.associateBy { it.userId } }
    val activePeer = peerUid?.let { peersById[it] }
    val autoLimitBytes = remember(uiState.networkStatus) {
        (uiState.networkStatus?.androidAutoAcceptMaxMb ?: 20uL).toLong().coerceAtLeast(1L) * 1024L * 1024L
    }

    var messages by remember(convId) { mutableStateOf<List<FfiMessage>>(emptyList()) }
    var convTransfers by remember(convId) { mutableStateOf<List<FfiTransfer>>(emptyList()) }
    var convTransferLocalExists by remember(convId) { mutableStateOf<Map<String, Boolean>>(emptyMap()) }
    var reactionsByMsgId by remember(convId) { mutableStateOf<Map<String, List<FfiMessageReaction>>>(emptyMap()) }
    var groupReadCountByMsgId by remember(convId) { mutableStateOf<Map<String, Int>>(emptyMap()) }
    var groupDetail by remember(convId) { mutableStateOf<FfiGroupDetail?>(null) }

    val mergedTransfers = remember(convTransfers, uiState.transfers, convId) {
        mergeConversationTransfers(convTransfers, uiState.transfers, convId)
    }
    val transfersByMsgId = remember(mergedTransfers) {
        mergedTransfers.groupBy { it.msgId }
    }
    val transferLocalExistsById = remember(convTransferLocalExists, uiState.transferLocalExists, mergedTransfers) {
        buildMap {
            for (tr in mergedTransfers) {
                val tid = tr.transferId
                val liveExists = uiState.transferLocalExists[tid]
                put(tid, liveExists ?: (convTransferLocalExists[tid] == true))
            }
        }
    }

    var inputText by remember(convId) { mutableStateOf("") }
    var sendingText by remember(convId) { mutableStateOf(false) }
    var burnModeEnabled by remember(convId) { mutableStateOf(false) }
    var burnTtlSecs by remember(convId) { mutableIntStateOf(BurnMeta.DEFAULT_TTL_SECONDS) }
    var burnInputText by remember(convId) { mutableStateOf("") }
    var burnNowMs by remember(convId) { mutableLongStateOf(System.currentTimeMillis()) }
    var triggeredAutoBurnIds by remember(convId) { mutableStateOf<Set<String>>(emptySet()) }
    var busyBurnMsgIds by remember(convId) { mutableStateOf<Set<String>>(emptySet()) }
    var burnViewerState by remember(convId) { mutableStateOf<BurnImageViewerState?>(null) }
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

    fun closeBurnViewerAndWipe() {
        val current = burnViewerState
        if (current != null) {
            current.bytes.fill(0)
            burnViewerState = null
        }
    }

    val hasVisibleBurnSecret = remember(messages, burnNowMs, selfUid) {
        messages.any { m ->
            BurnMeta.hasVisibleBurnSecret(
                extraJson = m.extraJson,
                senderUid = m.senderUid,
                selfUid = selfUid,
                nowMs = burnNowMs,
            )
        }
    }
    val burnSecureActive = burnSupported && (
        burnModeEnabled || hasVisibleBurnSecret || burnViewerState != null
    )
    LaunchedEffect(burnSecureActive) {
        onBurnSecureActiveChanged(burnSecureActive)
    }

    val latestBurnViewer by rememberUpdatedState(burnViewerState)
    DisposableEffect(convId) {
        onDispose {
            onBurnSecureActiveChanged(false)
            latestBurnViewer?.bytes?.fill(0)
        }
    }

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

    // Debounced auto-save (~300ms) while editing normal draft or changing reply target.
    // Burn-after-reading drafts (`burnInputText`) stay strictly in memory and are NEVER saved.
    val effectiveReplyId = replyTarget?.msgId ?: pendingReplyId
    LaunchedEffect(convId, inputText, effectiveReplyId, draftHydrated, userEditedDraft, sendingText, burnModeEnabled) {
        if (!draftHydrated || !userEditedDraft || sendingText || burnModeEnabled) return@LaunchedEffect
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

    suspend fun refreshConvTransfers() {
        val rows = ReteEngineHolder.listTransfersForConversation(convId)
        val exists = withContext(Dispatchers.IO) {
            rows.associate { it.transferId to FileUriHelper.localFileExists(it.localPath) }
        }
        convTransfers = rows
        convTransferLocalExists = exists
    }

    suspend fun performReload(markRead: Boolean) {
        refreshConvTransfers()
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
        burnNowMs = System.currentTimeMillis()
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
                is FfiCoreEvent.BurnStateUpdated -> if (ev.convId == convId) {
                    val freshBurn = BurnMeta.parse(ev.extraJson)
                    messages = messages.map { m ->
                        if (m.msgId == ev.msgId) m.copy(extraJson = ev.extraJson) else m
                    }
                    burnViewerState?.let { currentViewer ->
                        if (currentViewer.msgId == ev.msgId && freshBurn != null) {
                            burnViewerState = BurnImageViewerState(
                                msgId = currentViewer.msgId,
                                bytes = currentViewer.bytes,
                                burnMeta = freshBurn,
                                isMine = currentViewer.isMine,
                            )
                        }
                    }
                    burnNowMs = System.currentTimeMillis()
                    requestReload(markRead = false)
                }
                is FfiCoreEvent.MessageBurned -> if (ev.convId == convId) {
                    messages = messages.map { m ->
                        if (m.msgId == ev.msgId) {
                            m.copy(
                                content = BurnMeta.DESTROYED_PLACEHOLDER,
                                extraJson = ev.extraJson,
                            )
                        } else {
                            m
                        }
                    }
                    if (burnViewerState?.msgId == ev.msgId) {
                        closeBurnViewerAndWipe()
                    }
                    burnNowMs = System.currentTimeMillis()
                    requestReload(markRead = false)
                }
                is FfiCoreEvent.GroupUpdated -> if (ev.groupId == groupId) requestReload(markRead = false)
                is FfiCoreEvent.GroupAnnouncementUpdated -> if (ev.groupId == groupId) requestReload(markRead = false)
                is FfiCoreEvent.SyncCompleted,
                is FfiCoreEvent.EventsLagged,
                -> requestReload(markRead = false)
                is FfiCoreEvent.FileOfferPending,
                is FfiCoreEvent.FileOfferDismissed,
                is FfiCoreEvent.FileTransferCompleted,
                is FfiCoreEvent.FileTransferFailed,
                is FfiCoreEvent.FileTransferRejected,
                -> {
                    ReteEngineHolder.refreshTransfersAsync()
                    requestReload(markRead = false)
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
                try {
                    refreshConvTransfers()
                } finally {
                    busyTransferIds = busyTransferIds - transferId
                }
            }
        }
    }

    fun runBurnNow(msgId: String, closeViewer: Boolean = false) {
        if (msgId in busyBurnMsgIds) return
        busyBurnMsgIds = busyBurnMsgIds + msgId
        triggeredAutoBurnIds = triggeredAutoBurnIds + msgId
        if (closeViewer || burnViewerState?.msgId == msgId) {
            closeBurnViewerAndWipe()
        }
        scope.launch {
            try {
                ReteEngineHolder.burnMessageNow(msgId)
                    .onSuccess { requestReload(markRead = false) }
                    .onFailure { err ->
                        Toast.makeText(
                            context,
                            ErrorHumanizer.humanize(err, "销毁失败，请重试"),
                            Toast.LENGTH_SHORT,
                        ).show()
                    }
            } finally {
                busyBurnMsgIds = busyBurnMsgIds - msgId
            }
        }
    }

    // 1-second live countdown ticker while revealed unburned burn messages or viewer are active.
    val needsBurnTicker = remember(messages, burnViewerState) {
        messages.any { m ->
            val b = BurnMeta.parse(m.extraJson)
            b != null && !b.burned && b.revealedAtMs != null
        } || (burnViewerState?.burnMeta?.let { !it.burned && it.revealedAtMs != null } == true)
    }
    LaunchedEffect(needsBurnTicker) {
        if (!needsBurnTicker) return@LaunchedEffect
        while (true) {
            val now = System.currentTimeMillis()
            burnNowMs = now
            val viewer = burnViewerState
            if (viewer != null && viewer.burnMeta.isEffectivelyBurnedAt(now)) {
                val expiredId = viewer.msgId
                closeBurnViewerAndWipe()
                if (expiredId !in triggeredAutoBurnIds) {
                    runBurnNow(expiredId, closeViewer = true)
                }
            }
            val expiredIds = messages.mapNotNull { m ->
                val b = BurnMeta.parse(m.extraJson) ?: return@mapNotNull null
                if (b.revealedAtMs != null && !b.burned && b.isEffectivelyBurnedAt(now) && m.msgId !in triggeredAutoBurnIds) {
                    m.msgId
                } else {
                    null
                }
            }
            expiredIds.forEach { expiredId ->
                runBurnNow(expiredId, closeViewer = false)
            }
            delay(1_000L)
        }
    }

    fun revealBurnText(msg: FfiMessage) {
        if (msg.msgId in busyBurnMsgIds) return
        busyBurnMsgIds = busyBurnMsgIds + msg.msgId
        scope.launch {
            try {
                ReteEngineHolder.revealBurnMessage(msg.msgId)
                    .onSuccess { res ->
                        messages = messages.map { m ->
                            if (m.msgId == msg.msgId) {
                                m.copy(content = res.content, extraJson = res.extraJson)
                            } else {
                                m
                            }
                        }
                        burnNowMs = System.currentTimeMillis()
                        requestReload(markRead = false)
                    }
                    .onFailure { err ->
                        Toast.makeText(
                            context,
                            ErrorHumanizer.humanize(err, "查看阅后即焚消息失败"),
                            Toast.LENGTH_SHORT,
                        ).show()
                    }
            } finally {
                busyBurnMsgIds = busyBurnMsgIds - msg.msgId
            }
        }
    }

    fun openBurnImage(msg: FfiMessage) {
        if (msg.msgId in busyBurnMsgIds) return
        val isMine = msg.senderUid == selfUid
        val currentMeta = BurnMeta.parse(msg.extraJson) ?: return
        val now = System.currentTimeMillis()
        if (currentMeta.isEffectivelyBurnedAt(now)) {
            Toast.makeText(context, "该阅后即焚图片已销毁", Toast.LENGTH_SHORT).show()
            runBurnNow(msg.msgId, closeViewer = true)
            return
        }
        busyBurnMsgIds = busyBurnMsgIds + msg.msgId
        scope.launch {
            try {
                var effectiveMeta = currentMeta
                if (!isMine && currentMeta.revealedAtMs == null) {
                    val revealRes = ReteEngineHolder.revealBurnMessage(msg.msgId)
                    val revealed = revealRes.getOrElse { err ->
                        Toast.makeText(
                            context,
                            ErrorHumanizer.humanize(err, "查看阅后即焚图片失败"),
                            Toast.LENGTH_SHORT,
                        ).show()
                        return@launch
                    }
                    messages = messages.map { m ->
                        if (m.msgId == msg.msgId) {
                            m.copy(content = revealed.content, extraJson = revealed.extraJson)
                        } else {
                            m
                        }
                    }
                    val parsed = BurnMeta.parse(revealed.extraJson)
                    if (parsed == null || parsed.isEffectivelyBurnedAt(System.currentTimeMillis())) {
                        Toast.makeText(context, "该阅后即焚图片已销毁", Toast.LENGTH_SHORT).show()
                        requestReload(markRead = false)
                        return@launch
                    }
                    effectiveMeta = parsed
                }
                val imgRes = ReteEngineHolder.readBurnImage(msg.msgId)
                imgRes.onSuccess { imgData ->
                    val latestMsg = messages.firstOrNull { it.msgId == msg.msgId }
                    val latestMeta = BurnMeta.parse(latestMsg?.extraJson) ?: effectiveMeta
                    if (latestMeta.isEffectivelyBurnedAt(System.currentTimeMillis())) {
                        imgData.bytes.fill(0)
                        Toast.makeText(context, "该阅后即焚图片已销毁", Toast.LENGTH_SHORT).show()
                    } else {
                        closeBurnViewerAndWipe()
                        burnNowMs = System.currentTimeMillis()
                        burnViewerState = BurnImageViewerState(
                            msgId = msg.msgId,
                            bytes = imgData.bytes,
                            burnMeta = latestMeta,
                            isMine = isMine,
                        )
                    }
                    requestReload(markRead = false)
                }.onFailure { err ->
                    Toast.makeText(
                        context,
                        ErrorHumanizer.humanize(err, "加载阅后即焚图片失败"),
                        Toast.LENGTH_SHORT,
                    ).show()
                    requestReload(markRead = false)
                }
            } finally {
                busyBurnMsgIds = busyBurnMsgIds - msg.msgId
            }
        }
    }

    // Android Photo Picker & SAF document picker -> safe copy to cache -> sendFile
    fun handlePickedBurnImageUri(uri: android.net.Uri) {
        val targetUid = peerUid ?: return
        if (pickingFile) return
        pickingFile = true
        val ttl = burnTtlSecs.toUInt()
        scope.launch {
            var stagingFile: File? = null
            try {
                val prepRes = withContext(Dispatchers.IO) {
                    FileUriHelper.prepareBurnImageTempFile(context, uri)
                }
                val file = prepRes.getOrElse { err ->
                    Toast.makeText(
                        context,
                        ErrorHumanizer.humanize(err, "处理阅后即焚图片失败"),
                        Toast.LENGTH_LONG,
                    ).show()
                    return@launch
                }
                stagingFile = file
                ReteEngineHolder.sendBurnImageMessage(targetUid, file.absolutePath, ttl, null)
                    .onSuccess { res ->
                        if (isViewingHistory) {
                            returnToLatestMessages()
                        } else {
                            requestReload(markRead = false)
                        }
                        if (res.queuedOffline) {
                            Toast.makeText(context, "对方离线，阅后即焚图片已暂存待送达", Toast.LENGTH_SHORT).show()
                        } else {
                            Toast.makeText(context, "已发送阅后即焚图片", Toast.LENGTH_SHORT).show()
                        }
                    }
                    .onFailure { err ->
                        Toast.makeText(
                            context,
                            ErrorHumanizer.humanize(err, "发送阅后即焚图片失败，请重试"),
                            Toast.LENGTH_LONG,
                        ).show()
                    }
            } finally {
                stagingFile?.let { f ->
                    withContext(NonCancellable + Dispatchers.IO) { runCatching { f.delete() } }
                }
                pickingFile = false
            }
        }
    }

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
    ) { uri ->
        uri?.let {
            if (burnSupported && burnModeEnabled) {
                handlePickedBurnImageUri(it)
            } else {
                handlePickedUri(it)
            }
        }
    }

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
            val activeBurnComposer = burnSupported && burnModeEnabled
            ChatComposerBar(
                text = if (activeBurnComposer) burnInputText else inputText,
                sending = sendingText,
                onTextChange = { updated ->
                    if (activeBurnComposer) {
                        burnInputText = updated
                    } else {
                        userEditedDraft = true
                        inputText = updated
                    }
                },
                replyTarget = if (activeBurnComposer) null else replyTarget,
                replySenderName = replyTarget?.let { r ->
                    if (r.senderUid == selfUid) "我" else peersById[r.senderUid]?.let { it.remark.ifBlank { it.displayName } } ?: "同事"
                },
                onClearReply = {
                    userEditedDraft = true
                    replyTarget = null
                    pendingReplyId = null
                },
                onOpenAttachments = { if (!pickingFile) showAttachmentSheet = true },
                burnSupported = burnSupported,
                burnModeEnabled = burnModeEnabled,
                burnTtlSecs = burnTtlSecs,
                onToggleBurnMode = {
                    val next = !burnModeEnabled
                    burnModeEnabled = next
                    if (next) {
                        replyTarget = null
                        pendingReplyId = null
                    }
                },
                onSelectBurnTtl = { ttl -> burnTtlSecs = ttl },
                onSend = {
                    if (activeBurnComposer) {
                        val targetUid = peerUid ?: return@ChatComposerBar
                        val trimmed = burnInputText.trim()
                        if (trimmed.isEmpty() || sendingText) return@ChatComposerBar
                        val draftBackup = burnInputText
                        val ttl = burnTtlSecs.toUInt()
                        burnInputText = ""
                        sendingText = true
                        scope.launch {
                            ReteEngineHolder.sendBurnTextMessage(targetUid, trimmed, ttl, null)
                                .onSuccess { res ->
                                    if (isViewingHistory) {
                                        returnToLatestMessages()
                                    } else {
                                        requestReload(markRead = false)
                                    }
                                    if (res.queuedOffline) {
                                        Toast.makeText(context, "对方离线，阅后即焚消息已暂存待送达", Toast.LENGTH_SHORT).show()
                                    }
                                }
                                .onFailure { err ->
                                    if (burnInputText.isEmpty()) burnInputText = draftBackup
                                    Toast.makeText(
                                        context,
                                        ErrorHumanizer.humanize(err, "发送阅后即焚消息失败，内容已保留"),
                                        Toast.LENGTH_LONG,
                                    ).show()
                                }
                            sendingText = false
                        }
                        return@ChatComposerBar
                    }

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
                        val groupFileMeta = remember(msg.extraJson) {
                            GroupFileMeta.parse(msg.extraJson)
                        }
                        val transferView = resolveMessageTransferView(
                            transfers = transfersByMsgId[msg.msgId].orEmpty(),
                            groupFileMeta = groupFileMeta,
                            isMine = isMine,
                            localExistsById = transferLocalExistsById,
                            promptedTransferIds = uiState.promptedTransferIds,
                            dismissedTransferIds = uiState.dismissedTransferIds,
                        )
                        val quoted = msg.replyToId?.let { messagesById[it] }
                        val quotedSenderName = quoted?.let { q ->
                            if (q.senderUid == selfUid) "我" else peersById[q.senderUid]?.let {
                                it.remark.ifBlank { it.displayName }
                            } ?: "同事"
                        }
                        val msgReactions = reactionsByMsgId[msg.msgId].orEmpty()
                        val groupTotal = groupDetail?.memberUserIds?.size?.minus(1)?.coerceAtLeast(0) ?: 0
                        val isTransferBusy = transferView != null && transferView.actionTransferId in busyTransferIds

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
                            transferView = transferView,
                            groupFileMeta = groupFileMeta,
                            autoLimitBytes = autoLimitBytes,
                            isTransferBusy = isTransferBusy,
                            isCardBusy = msg.msgId in pendingCardMsgIds,
                            quotedMessage = quoted,
                            quotedSenderName = quotedSenderName,
                            reactions = msgReactions,
                            onTapQuote = { msg.replyToId?.let(::jumpToMessage) },
                            onTapFailedRetry = {
                                if (!BurnMeta.hasBurnMarker(msg.extraJson) &&
                                    msg.msgType == FfiMessageType.TEXT &&
                                    msg.content.isNotBlank()
                                ) {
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
                                        requestReload(markRead = false)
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
                            onCardClosePoll = {
                                runCardAction(
                                    msgId = msg.msgId,
                                    action = { ReteEngineHolder.closePollCard(msg.msgId) },
                                    failFallback = "截止失败，请重试",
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
                            burnNowMs = burnNowMs,
                            isBurnBusy = msg.msgId in busyBurnMsgIds,
                            onRevealBurnText = { revealBurnText(msg) },
                            onOpenBurnImage = { openBurnImage(msg) },
                            onBurnNow = { runBurnNow(msg.msgId) },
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
        val actionNowMs = remember(target.msgId, burnNowMs) {
            maxOf(burnNowMs, System.currentTimeMillis())
        }
        MessageActionSheet(
            target = target,
            selfUid = selfUid,
            nowMs = actionNowMs,
            onDismiss = { actionTarget = null },
            onToggleReaction = { emoji ->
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
            onRetryEdit = {
                if (!BurnMeta.hasBurnMarker(target.extraJson)) {
                    userEditedDraft = true
                    inputText = target.content
                }
                actionTarget = null
            },
            onReply = {
                if (!BurnMeta.hasBurnMarker(target.extraJson)) {
                    userEditedDraft = true
                    replyTarget = target
                    pendingReplyId = null
                }
                actionTarget = null
            },
            onForward = {
                actionTarget = null
                if (BurnMeta.hasBurnMarker(target.extraJson)) {
                    Toast.makeText(context, "阅后即焚消息不可转发", Toast.LENGTH_SHORT).show()
                    return@MessageActionSheet
                }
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
                        val doneCandidates = transfersByMsgId[target.msgId].orEmpty()
                            .filter { it.state == FfiTransferState.DONE && it.localPath.isNotBlank() }
                        val groupMeta = GroupFileMeta.parse(target.extraJson)
                        scope.launch {
                            val existsMap = withContext(Dispatchers.IO) {
                                doneCandidates.associate { it.transferId to File(it.localPath).isFile }
                            }
                            val tr = selectForwardableTransfer(doneCandidates, existsMap, groupMeta)
                            if (tr != null) {
                                val displayName = tr.fileName.ifBlank { target.content }
                                val tag = if (target.msgType == FfiMessageType.IMAGE) "[图片]" else "[文件]"
                                forwardPayload = ForwardPayload(
                                    msg = target,
                                    localFilePath = tr.localPath,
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
            },
            onCopy = {
                actionTarget = null
                if (BurnMeta.hasBurnMarker(target.extraJson)) {
                    Toast.makeText(context, "阅后即焚消息不可复制", Toast.LENGTH_SHORT).show()
                    return@MessageActionSheet
                }
                val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                cm?.setPrimaryClip(ClipData.newPlainText("Rete", target.content))
                Toast.makeText(context, "已复制", Toast.LENGTH_SHORT).show()
            },
            onRecall = {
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
            },
            onBurnNow = {
                actionTarget = null
                runBurnNow(target.msgId)
            },
            onRequestDelete = {
                actionTarget = null
                deleteConfirmTarget = target
            },
        )
    }

    // Confirm local deletion to prevent accidental taps
    deleteConfirmTarget?.let { target ->
        DeleteMessageConfirmDialog(
            onDismiss = { deleteConfirmTarget = null },
            onConfirm = {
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
            },
        )
    }

    // Attachment & collaboration card picker sheet (4/8dp balanced grid)
    if (showAttachmentSheet) {
        ChatAttachmentSheet(
            burnModeOnly = burnSupported && burnModeEnabled,
            onDismiss = { showAttachmentSheet = false },
            onPickPhoto = {
                showAttachmentSheet = false
                photoPicker.launch(
                    PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                )
            },
            onPickFile = {
                showAttachmentSheet = false
                filePicker.launch(arrayOf("*/*"))
            },
            onOpenAckNotice = {
                showAttachmentSheet = false
                showAckNoticeSheet = true
            },
            onOpenPoll = {
                showAttachmentSheet = false
                showPollCreateSheet = true
            },
            onOpenRaffle = {
                showAttachmentSheet = false
                showRaffleCreateSheet = true
            },
        )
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
        GroupReadStatusSheet(
            status = status,
            peersById = peersById,
            onDismiss = { groupReadSheet = null },
        )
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

    burnViewerState?.let { state ->
        BurnImageViewerDialog(
            msgId = state.msgId,
            imageBytes = state.bytes,
            burnMeta = state.burnMeta,
            isMine = state.isMine,
            nowMs = burnNowMs,
            burning = state.msgId in busyBurnMsgIds,
            onBurnNow = { runBurnNow(state.msgId, closeViewer = true) },
            onDismiss = { closeBurnViewerAndWipe() },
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
