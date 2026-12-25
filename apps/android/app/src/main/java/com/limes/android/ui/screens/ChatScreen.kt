package com.limes.android.ui.screens

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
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
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.limes.android.core.BurnMeta
import com.limes.android.core.CardParser
import com.limes.android.core.CollabCard
import com.limes.android.core.FileUriHelper
import com.limes.android.core.GroupFileMeta
import com.limes.android.core.MentionCandidate
import com.limes.android.core.MentionHelper
import com.limes.android.core.MentionsMeta
import com.limes.android.core.ReteEngineHolder
import com.limes.android.core.ReteUiState
import com.limes.android.core.applyLiveTransferProgress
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
import com.limes.android.ffi.FfiTransfer
import com.limes.android.ffi.FfiTransferState
import com.limes.android.ui.components.BurnImageViewerDialog
import com.limes.android.ui.components.ErrorHumanizer
import com.limes.android.ui.components.ImageViewerDialog
import com.limes.android.ui.components.formatDateDivider
import com.limes.android.ui.components.isSameCalendarDay
import com.limes.android.ui.screens.chat.AckNoticeCreateSheet
import com.limes.android.ui.screens.chat.ChatAttachmentSheet
import com.limes.android.ui.screens.chat.ChatComposerBar
import com.limes.android.ui.screens.chat.ChatFloatingJumpPills
import com.limes.android.ui.screens.chat.ChatMessageRow
import com.limes.android.ui.screens.chat.ChatTopBar
import com.limes.android.ui.screens.chat.ConversationMediaCalendarSheet
import com.limes.android.ui.screens.chat.DeleteMessageConfirmDialog
import com.limes.android.ui.screens.chat.ForwardMessageSheet
import com.limes.android.ui.screens.chat.ForwardPayload
import com.limes.android.ui.screens.chat.GroupInfoSheet
import com.limes.android.ui.screens.chat.GroupReadStatusSheet
import com.limes.android.ui.screens.chat.MentionUiCandidate
import com.limes.android.ui.screens.chat.MessageActionSheet
import com.limes.android.ui.screens.chat.PollCreateSheet
import com.limes.android.ui.screens.chat.RaffleCreateSheet
import com.limes.android.ui.screens.chat.messageContentType
import com.limes.android.ui.screens.contacts.NudgeSendDialog
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

private const val INITIAL_PAGE_SIZE = 60
private const val OLDER_PAGE_SIZE = 50
private const val HEADER_ITEM_COUNT = 1
private const val SEARCH_HISTORY_LABEL = "搜索消息"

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
    anchorMsgId: String? = null,
    anchorTsMs: Long = -1L,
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

    val progressById by ReteEngineHolder.transferProgressById.collectAsStateWithLifecycle()
    val mergedTransfers = remember(convTransfers, uiState.transfers, progressById, convId) {
        applyLiveTransferProgress(
            mergeConversationTransfers(convTransfers, uiState.transfers, convId),
            progressById,
        )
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

    // Track currently open conversation for foreground smart notification suppression.
    DisposableEffect(convId) {
        ReteEngineHolder.setActiveChatConvId(convId)
        onDispose {
            ReteEngineHolder.clearActiveChatConvId(convId)
        }
    }

    val initialConvSnapshot = remember(convId) {
        uiState.conversations.firstOrNull { it.convId == convId }
    }
    val initialUnreadCount = initialConvSnapshot?.unreadCount ?: 0L
    val initialUnreadMentionType = if (isGroup && initialUnreadCount > 0L) {
        initialConvSnapshot?.unreadMentionType
    } else {
        null
    }

    var composerValue by remember(convId) { mutableStateOf(TextFieldValue("")) }
    val inputText = composerValue.text
    var mentionedUids by remember(convId) { mutableStateOf<Set<String>>(emptySet()) }
    var mentionAll by remember(convId) { mutableStateOf(false) }
    var insertedMentionNames by remember(convId) { mutableStateOf<Map<String, String>>(emptyMap()) }
    var sendingText by remember(convId) { mutableStateOf(false) }
    var burnModeEnabled by remember(convId) { mutableStateOf(false) }
    var burnTtlSecs by remember(convId) { mutableIntStateOf(BurnMeta.DEFAULT_TTL_SECONDS) }
    var burnInputValue by remember(convId) { mutableStateOf(TextFieldValue("")) }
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

    var initialLoaded by remember(convId) { mutableStateOf(false) }
    var initialScrollDone by remember(convId) { mutableStateOf(false) }
    var anchorHandled by remember(convId, anchorMsgId, anchorTsMs) { mutableStateOf(false) }
    var hasMoreOlder by remember(convId) { mutableStateOf(false) }
    var loadingOlder by remember(convId) { mutableStateOf(false) }
    var pendingUnreadMention by remember(convId) { mutableStateOf<UnreadMentionTarget?>(null) }
    var unreadMentionEvaluated by remember(convId) { mutableStateOf(false) }
    var lastObservedMsgId by remember(convId) { mutableStateOf<String?>(null) }
    var unreadWhileScrolledUp by remember(convId) { mutableIntStateOf(0) }
    var highlightedMsgId by remember(convId) { mutableStateOf<String?>(null) }
    var pendingCardMsgIds by remember(convId) { mutableStateOf<Set<String>>(emptySet()) }
    var busyTransferIds by remember(convId) { mutableStateOf<Set<String>>(emptySet()) }
    var pickingFile by remember(convId) { mutableStateOf(false) }

    fun setNormalInput(text: String, cursor: Int = text.length) {
        val safeCursor = cursor.coerceIn(0, text.length)
        composerValue = TextFieldValue(text = text, selection = TextRange(safeCursor))
    }

    val groupMemberNameByUid = remember(isGroup, groupDetail, peersById) {
        if (!isGroup) {
            emptyMap()
        } else {
            buildMap {
                groupDetail?.memberUserIds.orEmpty().forEach { uid ->
                    val peer = peersById[uid]
                    val name = peer?.remark?.ifBlank { peer.displayName }?.ifBlank { null }
                        ?: uid.take(8)
                    put(uid, name)
                }
            }
        }
    }
    val groupMentionNamesForHighlight = remember(isGroup, groupMemberNameByUid, peersById) {
        if (!isGroup) {
            emptyList()
        } else {
            buildSet {
                addAll(groupMemberNameByUid.values)
                peersById.values.forEach { p ->
                    val name = p.remark.ifBlank { p.displayName }.trim()
                    if (name.isNotEmpty()) add(name)
                }
            }.toList()
        }
    }
    val activeMentionTrigger = remember(isGroup, burnModeEnabled, composerValue) {
        if (!isGroup || burnModeEnabled) {
            null
        } else {
            val sel = composerValue.selection
            if (sel.collapsed) {
                MentionHelper.detectMentionTrigger(composerValue.text, sel.start)
            } else {
                null
            }
        }
    }
    val mentionCandidates = remember(isGroup, activeMentionTrigger, groupDetail, peersById, selfUid) {
        val trigger = activeMentionTrigger ?: return@remember emptyList()
        if (!isGroup) return@remember emptyList()
        val q = trigger.query.trim()
        buildList {
            if (q.isEmpty() ||
                MentionsMeta.ALL_LABEL.contains(q, ignoreCase = true) ||
                "all".contains(q, ignoreCase = true)
            ) {
                add(
                    MentionUiCandidate(
                        candidate = MentionCandidate(
                            userId = "",
                            displayName = MentionsMeta.ALL_LABEL,
                            isAll = true,
                        ),
                        subtitle = "提醒群内所有成员",
                    ),
                )
            }
            groupDetail?.memberUserIds.orEmpty()
                .filter { !it.equals(selfUid, ignoreCase = true) }
                .forEach { uid ->
                    val peer = peersById[uid]
                    val displayName = peer?.remark?.ifBlank { peer.displayName }?.ifBlank { null }
                        ?: uid.take(8)
                    val matched = q.isEmpty() ||
                        displayName.contains(q, ignoreCase = true) ||
                        peer?.displayName?.contains(q, ignoreCase = true) == true ||
                        peer?.department?.contains(q, ignoreCase = true) == true
                    if (matched) {
                        add(
                            MentionUiCandidate(
                                candidate = MentionCandidate(
                                    userId = uid,
                                    displayName = displayName,
                                    isAll = false,
                                ),
                                subtitle = peer?.department?.takeIf { it.isNotBlank() },
                                avatarHash = peer?.avatarHash,
                                isOnline = peer?.isOnline == true,
                            ),
                        )
                    }
                }
        }
    }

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
                setNormalInput(loaded.content)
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
            groupReadCountByMsgId = ReteEngineHolder.loadGroupReadCounts(groupId, myGroupMsgIds)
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
            // Keep jumped calendar / search window intact while refreshing group meta if needed.
            if (groupId != null) {
                groupDetail = ReteEngineHolder.loadGroupDetail(groupId)
            }
            if (markRead) {
                unreadWhileScrolledUp += 1
            }
            return
        }
        val baseLimit = if (!initialLoaded && initialUnreadCount > INITIAL_PAGE_SIZE) {
            (initialUnreadCount.toInt() + 20).coerceAtMost(200)
        } else {
            INITIAL_PAGE_SIZE
        }
        val targetLimit = maxOf(baseLimit, messages.size).coerceAtMost(500)
        val loaded = ReteEngineHolder.loadMessages(convId, targetLimit.toUInt())
        if (!initialLoaded) {
            hasMoreOlder = loaded.size >= targetLimit
            messages = loaded
        } else if (loaded.isNotEmpty()) {
            val cutoffTs = loaded.first().createdAtMs
            val loadedIds = loaded.mapTo(HashSet(loaded.size)) { it.msgId }
            val preservedOlder = messages.filter { it.createdAtMs < cutoffTs && it.msgId !in loadedIds }
            messages = preservedOlder + loaded
        } else {
            messages = loaded
        }
        burnNowMs = System.currentTimeMillis()
        hydrateReactionsAndReads(loaded)
        if (!unreadMentionEvaluated) {
            unreadMentionEvaluated = true
            if (isGroup && initialUnreadMentionType != null) {
                pendingUnreadMention = findUnreadMentionTarget(
                    messagesOldestFirst = loaded,
                    unreadCount = initialUnreadCount,
                    selfUid = selfUid,
                )
            }
        }
        if (!initialLoaded) {
            initialLoaded = true
        }
        if (markRead) {
            ReteEngineHolder.markConversationRead(convId)
        }
    }

    fun returnToLatestMessages() {
        historyBrowseLabel = null
        scope.launch {
            val loaded = ReteEngineHolder.loadMessages(convId, INITIAL_PAGE_SIZE.toUInt())
            messages = loaded
            hasMoreOlder = loaded.size >= INITIAL_PAGE_SIZE
            hydrateReactionsAndReads(loaded)
            if (loaded.isNotEmpty()) {
                lastObservedMsgId = loaded.last().msgId
                listState.scrollToItem(loaded.lastIndex + HEADER_ITEM_COUNT)
            }
            unreadWhileScrolledUp = 0
            ReteEngineHolder.markConversationRead(convId)
        }
    }

    fun jumpToCalendarDate(year: Int, month: Int, day: Int) {
        scope.launch {
            val (dayStartMs, dayEndMs) = dayRangeEpochMs(year, month, day)
            val firstHits = ReteEngineHolder.loadMessagesAround(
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
            val around = ReteEngineHolder.loadMessagesAround(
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
            hasMoreOlder = false
            hydrateReactionsAndReads(around)
            historyBrowseLabel = "${year}年${month}月${day}日"
            unreadWhileScrolledUp = 0
            val targetIdx = around.indexOfFirst { it.msgId == firstMsg.msgId }.coerceAtLeast(0)
            lastObservedMsgId = around.last().msgId
            listState.scrollToItem(targetIdx + HEADER_ITEM_COUNT)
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
                is FfiCoreEvent.MessageReceived -> if (ev.message.convId == convId) {
                    if (isGroup && !isNearBottom) {
                        val kind = MentionsMeta.mentionKindFor(ev.message.extraJson, selfUid, ev.message.senderUid)
                        if (kind == "me" || (kind == "all" && pendingUnreadMention?.kind != "me")) {
                            pendingUnreadMention = UnreadMentionTarget(ev.message.msgId, kind)
                        }
                    }
                    requestReload(markRead = true)
                }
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
                -> requestReload(markRead = false)
                else -> Unit
            }
        }
    }

    // Jump cleanly to FTS search hit once initial page finishes loading.
    LaunchedEffect(convId, anchorMsgId, anchorTsMs, initialLoaded) {
        val targetId = anchorMsgId?.takeIf { it.isNotBlank() } ?: return@LaunchedEffect
        if (!initialLoaded || anchorHandled) return@LaunchedEffect
        anchorHandled = true
        val existingIdx = messages.indexOfFirst { it.msgId == targetId }
        if (existingIdx >= 0) {
            initialScrollDone = true
            if (messages.isNotEmpty()) lastObservedMsgId = messages.last().msgId
            unreadWhileScrolledUp = 0
            listState.scrollToItem(existingIdx + HEADER_ITEM_COUNT)
            highlightedMsgId = targetId
            return@LaunchedEffect
        }
        if (anchorTsMs > 0L) {
            val around = ReteEngineHolder.loadMessagesAround(
                convId = convId,
                anchorTsMs = anchorTsMs,
                beforeLimit = 30u,
                afterLimit = 30u,
            ).getOrDefault(emptyList())
            if (around.isNotEmpty()) {
                messages = around
                hasMoreOlder = false
                hydrateReactionsAndReads(around)
                historyBrowseLabel = SEARCH_HISTORY_LABEL
                unreadWhileScrolledUp = 0
                initialScrollDone = true
                lastObservedMsgId = around.last().msgId
                val aroundIdx = around.indexOfFirst { it.msgId == targetId }.coerceAtLeast(0)
                listState.scrollToItem(aroundIdx + HEADER_ITEM_COUNT)
                highlightedMsgId = targetId
                return@LaunchedEffect
            }
        }
        Toast.makeText(context, "原消息已删除或不在当前记录中", Toast.LENGTH_SHORT).show()
    }

    // Smart auto-scroll: snap on initial load, smooth scroll on own send or when already near bottom,
    // and never yank users reading history or browsing a jumped calendar/search window!
    LaunchedEffect(messages.lastOrNull()?.msgId, messages.size, initialLoaded, anchorHandled) {
        if (!initialLoaded || messages.isEmpty()) return@LaunchedEffect
        if (!anchorMsgId.isNullOrBlank() && !anchorHandled) return@LaunchedEffect
        val lastMsg = messages.last()
        val prevId = lastObservedMsgId
        if (!initialScrollDone) {
            listState.scrollToItem(messages.lastIndex + HEADER_ITEM_COUNT)
            initialScrollDone = true
            lastObservedMsgId = lastMsg.msgId
            unreadWhileScrolledUp = 0
            return@LaunchedEffect
        }
        if (isViewingHistory || lastMsg.msgId == prevId) return@LaunchedEffect
        lastObservedMsgId = lastMsg.msgId
        if (lastMsg.senderUid == selfUid || isNearBottom) {
            listState.animateScrollToItem(messages.lastIndex + HEADER_ITEM_COUNT)
            unreadWhileScrolledUp = 0
        } else {
            unreadWhileScrolledUp += 1
        }
    }

    // Upward pagination using `before_seq` cursor while preserving reading anchor position.
    LaunchedEffect(convId, initialScrollDone, isViewingHistory, hasMoreOlder) {
        if (!initialScrollDone || isViewingHistory || !hasMoreOlder) return@LaunchedEffect
        snapshotFlow { listState.firstVisibleItemIndex }
            .collect { firstIdx ->
                if (firstIdx <= 2 && !loadingOlder && hasMoreOlder && !isViewingHistory && messages.isNotEmpty()) {
                    val oldestTs = messages.first().createdAtMs
                    val prevIndex = listState.firstVisibleItemIndex
                    val prevOffset = listState.firstVisibleItemScrollOffset
                    val anchorIndex = prevIndex.coerceAtLeast(HEADER_ITEM_COUNT)
                    val anchorOffset = if (prevIndex >= HEADER_ITEM_COUNT) prevOffset else 0
                    loadingOlder = true
                    try {
                        val older = ReteEngineHolder.loadMessages(
                            convId = convId,
                            limit = OLDER_PAGE_SIZE.toUInt(),
                            beforeSeq = oldestTs,
                        )
                        if (isViewingHistory) return@collect
                        val mergeResult = mergeOlderMessages(
                            existing = messages,
                            olderPage = older,
                            requestedPageSize = OLDER_PAGE_SIZE,
                        )
                        hasMoreOlder = mergeResult.hasMoreOlder
                        if (mergeResult.addedCount > 0) {
                            messages = mergeResult.merged
                            listState.scrollToItem(anchorIndex + mergeResult.addedCount, anchorOffset)
                            val olderRxns = ReteEngineHolder.loadReactions(older.map { it.msgId })
                                .filter { !it.removed }
                                .groupBy { it.msgId }
                            if (olderRxns.isNotEmpty()) {
                                reactionsByMsgId = reactionsByMsgId + olderRxns
                            }
                        }
                    } finally {
                        loadingOlder = false
                    }
                }
            }
    }

    // Hide unread `@` floating pill automatically once the mentioned message enters viewport.
    LaunchedEffect(pendingUnreadMention?.msgId, initialScrollDone) {
        val targetId = pendingUnreadMention?.msgId ?: return@LaunchedEffect
        if (!initialScrollDone) return@LaunchedEffect
        snapshotFlow { listState.layoutInfo.visibleItemsInfo.map { it.key } }
            .collect { visibleKeys ->
                if (targetId in visibleKeys) {
                    pendingUnreadMention = null
                }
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
            listState.animateScrollToItem(messages.lastIndex + HEADER_ITEM_COUNT)
        }
        prevImeBottomPx = imeBottomPx
    }

    // Clear temporary highlight after jumping to a quoted/anchored message.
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
            listState.animateScrollToItem(targetIndex + HEADER_ITEM_COUNT)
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
            ChatTopBar(
                headerTitle = headerTitle,
                isSelfChat = isSelfChat,
                isGroup = isGroup,
                groupMemberCount = groupDetail?.memberUserIds?.size,
                groupDetailLoaded = groupDetail != null,
                activePeer = activePeer,
                announcement = groupDetail?.announcement.orEmpty(),
                announcementExpanded = announcementExpanded,
                historyBrowseLabel = historyBrowseLabel,
                isSearchHistoryWindow = historyBrowseLabel == SEARCH_HISTORY_LABEL,
                pickingFile = pickingFile,
                onBack = onBack,
                onToggleAnnouncementExpanded = { announcementExpanded = !announcementExpanded },
                onOpenNudgeDialog = { showNudgeDialog = true },
                onOpenMediaCalendar = { showMediaCalendarSheet = true },
                onOpenGroupInfo = { showGroupInfoSheet = true },
                onReturnToLatest = ::returnToLatestMessages,
            )
        },
        bottomBar = {
            val activeBurnComposer = burnSupported && burnModeEnabled
            ChatComposerBar(
                textValue = if (activeBurnComposer) burnInputValue else composerValue,
                sending = sendingText,
                onTextValueChange = { updated ->
                    if (activeBurnComposer) {
                        burnInputValue = updated
                    } else {
                        userEditedDraft = true
                        composerValue = updated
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
                showMentionPicker = isGroup && !activeBurnComposer && activeMentionTrigger != null && mentionCandidates.isNotEmpty(),
                mentionCandidates = mentionCandidates,
                onSelectMention = { candidate ->
                    val trigger = activeMentionTrigger ?: return@ChatComposerBar
                    val applied = MentionHelper.applyMentionSelection(
                        text = composerValue.text,
                        trigger = trigger,
                        candidate = candidate,
                        currentMentionedUids = mentionedUids,
                        currentMentionAll = mentionAll,
                    )
                    userEditedDraft = true
                    mentionedUids = applied.mentionedUids
                    mentionAll = applied.mentionAll
                    if (!candidate.isAll && candidate.userId.isNotBlank()) {
                        insertedMentionNames = insertedMentionNames + (candidate.userId to candidate.displayName)
                    }
                    setNormalInput(applied.text, applied.cursorIndex)
                },
                onSend = {
                    if (activeBurnComposer) {
                        val targetUid = peerUid ?: return@ChatComposerBar
                        val trimmed = burnInputValue.text.trim()
                        if (trimmed.isEmpty() || sendingText) return@ChatComposerBar
                        val draftBackup = burnInputValue
                        val ttl = burnTtlSecs.toUInt()
                        burnInputValue = TextFieldValue("")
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
                                    if (burnInputValue.text.isEmpty()) burnInputValue = draftBackup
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
                    val draftBackup = composerValue
                    val replyBackup = replyTarget
                    val pendingReplyBackup = pendingReplyId
                    val replyId = replyBackup?.msgId ?: pendingReplyBackup
                    val mentionedUidsBackup = mentionedUids
                    val mentionAllBackup = mentionAll
                    val insertedNamesBackup = insertedMentionNames
                    val filteredMentions = if (isGroup) {
                        MentionHelper.filterActiveMentions(
                            text = trimmed,
                            mentionedUids = mentionedUids,
                            mentionAll = mentionAll,
                            nameByUid = groupMemberNameByUid + insertedMentionNames,
                        )
                    } else {
                        null
                    }
                    userEditedDraft = true
                    setNormalInput("")
                    replyTarget = null
                    pendingReplyId = null
                    mentionedUids = emptySet()
                    mentionAll = false
                    insertedMentionNames = emptyMap()
                    sendingText = true
                    scope.launch {
                        val sendRes = if (isGroup && groupId != null && filteredMentions != null) {
                            ReteEngineHolder.sendGroupText(
                                groupId = groupId,
                                text = trimmed,
                                replyToId = replyId,
                                mentions = filteredMentions.userIds,
                                mentionAll = filteredMentions.mentionAll,
                            )
                        } else {
                            ReteEngineHolder.sendText(convId, trimmed, replyId)
                        }
                        sendRes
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
                                // Restore draft & mention metadata on failure so user never loses typed text.
                                if (inputText.isEmpty()) composerValue = draftBackup
                                if (replyTarget == null) replyTarget = replyBackup
                                if (pendingReplyId == null) pendingReplyId = pendingReplyBackup
                                if (mentionedUids.isEmpty()) mentionedUids = mentionedUidsBackup
                                if (!mentionAll) mentionAll = mentionAllBackup
                                if (insertedMentionNames.isEmpty()) insertedMentionNames = insertedNamesBackup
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
                item(key = "history_header", contentType = "history_header") {
                    when {
                        loadingOlder -> {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(vertical = 8.dp),
                                horizontalArrangement = Arrangement.Center,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                CircularProgressIndicator(
                                    modifier = Modifier.size(16.dp),
                                    strokeWidth = 2.dp,
                                    color = MaterialTheme.colorScheme.primary,
                                )
                                Spacer(modifier = Modifier.width(8.dp))
                                Text(
                                    text = "正在加载历史消息…",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                        !hasMoreOlder && messages.isNotEmpty() && !isViewingHistory -> {
                            Box(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(vertical = 6.dp),
                                contentAlignment = Alignment.Center,
                            ) {
                                Text(
                                    text = "已显示全部历史消息",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.78f),
                                )
                            }
                        }
                    }
                }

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
                            groupMemberNames = groupMentionNamesForHighlight,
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
                                    setNormalInput(msg.content)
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
                            onLongPressAvatar = if (isGroup && !isMine) {
                                {
                                    val cursor = if (composerValue.selection.collapsed) {
                                        composerValue.selection.start
                                    } else {
                                        composerValue.selection.end
                                    }
                                    val inserted = MentionHelper.insertAvatarMention(
                                        text = composerValue.text,
                                        cursorIndex = cursor,
                                        userId = msg.senderUid,
                                        displayName = senderName,
                                        currentMentionedUids = mentionedUids,
                                        currentMentionAll = mentionAll,
                                    )
                                    userEditedDraft = true
                                    mentionedUids = inserted.mentionedUids
                                    mentionAll = inserted.mentionAll
                                    insertedMentionNames = insertedMentionNames + (msg.senderUid to senderName)
                                    setNormalInput(inserted.text, inserted.cursorIndex)
                                }
                            } else {
                                null
                            },
                        )
                    }
                }
            }

            // Bottom-end stacked floating pills so unread `@` jump never overlaps return-to-bottom.
            val activeUnreadMention = pendingUnreadMention?.takeIf { target ->
                initialScrollDone && !isViewingHistory && target.msgId in messageIndexById
            }
            ChatFloatingJumpPills(
                activeUnreadMention = activeUnreadMention,
                showScrollToBottom = (!isNearBottom || isViewingHistory) && messages.isNotEmpty(),
                isViewingHistory = isViewingHistory,
                unreadWhileScrolledUp = unreadWhileScrolledUp,
                onJumpToMention = { targetMsgId ->
                    pendingUnreadMention = null
                    jumpToMessage(targetMsgId)
                },
                onScrollToBottom = {
                    if (isViewingHistory) {
                        returnToLatestMessages()
                    } else {
                        scope.launch {
                            listState.animateScrollToItem(messages.lastIndex + HEADER_ITEM_COUNT)
                            unreadWhileScrolledUp = 0
                        }
                    }
                },
                modifier = Modifier.align(Alignment.BottomEnd),
            )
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
                    setNormalInput(target.content)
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
