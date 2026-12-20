package com.limes.android.core

import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.Build
import android.util.Log
import com.limes.android.ffi.CoreEventListener
import com.limes.android.ffi.FfiAppLockResetResult
import com.limes.android.ffi.FfiAppLockStatus
import com.limes.android.ffi.FfiBlindBoxRevealMode
import com.limes.android.ffi.FfiBroadcastReport
import com.limes.android.ffi.FfiConversation
import com.limes.android.ffi.FfiCoreEvent
import com.limes.android.ffi.FfiDeviceAutoReceiveRule
import com.limes.android.ffi.FfiDraft
import com.limes.android.ffi.FfiException
import com.limes.android.ffi.FfiGroupDetail
import com.limes.android.ffi.FfiGroupReadStatus
import com.limes.android.ffi.FfiMediaItem
import com.limes.android.ffi.FfiMediaKindFilter
import com.limes.android.ffi.FfiMessage
import com.limes.android.ffi.FfiMessageReaction
import com.limes.android.ffi.FfiMultiDeviceFileMode
import com.limes.android.ffi.FfiMultiDeviceFilePolicy
import com.limes.android.ffi.FfiNetworkStatus
import com.limes.android.ffi.FfiNudgeAck
import com.limes.android.ffi.FfiOwnDevice
import com.limes.android.ffi.FfiPairingQrInfo
import com.limes.android.ffi.FfiPeerInfo
import com.limes.android.ffi.FfiPeerRoute
import com.limes.android.ffi.FfiPollMode
import com.limes.android.ffi.FfiPresenceStatus
import com.limes.android.ffi.FfiRaffleSubMode
import com.limes.android.ffi.FfiRemoteShareCabinet
import com.limes.android.ffi.FfiSelfProfile
import com.limes.android.ffi.FfiSendResult
import com.limes.android.ffi.FfiShareListResponse
import com.limes.android.ffi.FfiSharePullStart
import com.limes.android.ffi.FfiTransfer
import com.limes.android.ffi.FfiTransferCleanupScope
import com.limes.android.ffi.FfiTransferDirection
import com.limes.android.ffi.FfiTransferState
import com.limes.android.ffi.ReteMobileEngine
import com.limes.android.ffi.startEngine
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.io.File
import java.net.Inet4Address
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

enum class EnginePhase {
    Stopped,
    Starting,
    Running,
    Error,
}

data class IncomingClipboardItem(
    val id: Long,
    val senderDid: String,
    val senderDeviceName: String,
    val text: String,
    val sentAtMs: Long,
)

data class ReteUiState(
    val phase: EnginePhase = EnginePhase.Stopped,
    val errorMessage: String? = null,
    val profile: FfiSelfProfile? = null,
    val networkStatus: FfiNetworkStatus? = null,
    val peers: List<FfiPeerInfo> = emptyList(),
    val peerRoutes: List<FfiPeerRoute> = emptyList(),
    val conversations: List<FfiConversation> = emptyList(),
    val draftsByConv: Map<String, FfiDraft> = emptyMap(),
    val transfers: List<FfiTransfer> = emptyList(),
    val transferLocalExists: Map<String, Boolean> = emptyMap(),
    val promptedTransferIds: Set<String> = emptySet(),
    val dismissedTransferIds: Set<String> = emptySet(),
    val ownDevices: List<FfiOwnDevice> = emptyList(),
    val multiDevicePolicy: FfiMultiDeviceFilePolicy? = null,
    val remoteCabinets: List<FfiRemoteShareCabinet> = emptyList(),
    val wifiHintIp: String? = null,
    val wifiHintInterface: String? = null,
    val eventCount: Long = 0L,
    val defaultSaveDir: String = "",
    val accentHex: String = AppearancePrefs.DEFAULT_ACCENT_HEX,
    val themeMode: ThemeMode = AppearancePrefs.DEFAULT_THEME_MODE,
    val appLockEnabled: Boolean = false,
    val appLockCoreLocked: Boolean = false,
    val appLockBiometricUnlocked: Boolean = false,
    val appLockBiometricEnabled: Boolean = false,
    val appLockTimeoutSeconds: Int = AppLockPrefs.DEFAULT_TIMEOUT_SECONDS,
) {
    /** True when the UI must stay shielded and notifications must hide message previews. */
    val isAppLocked: Boolean
        get() = appLockEnabled && appLockCoreLocked && !appLockBiometricUnlocked
}

/**
 * Serializes and coalesces bursty state refreshes so concurrent UniFFI calls never pile up or
 * overwrite `_uiState` with older snapshots, while preserving immediate execution for terminal
 * events and explicit user actions.
 */
internal class CoalescedRefreshCoordinator(
    private val scope: CoroutineScope,
    private val snapshotDebounceMs: Long = 80L,
    private val conversationsDebounceMs: Long = 60L,
    private val transfersDebounceMs: Long = 150L,
    private val clockMs: () -> Long = { System.nanoTime() / 1_000_000L },
    private val runSnapshot: suspend () -> Unit,
    private val runConversations: suspend () -> Unit,
    private val runTransfers: suspend () -> Unit,
) {
    private val lock = Any()
    private val wake = Channel<Unit>(Channel.CONFLATED)

    private var workerActive = false
    private var snapshotDueMs = NO_DUE
    private var conversationsDueMs = NO_DUE
    private var transfersDueMs = NO_DUE
    private val snapshotWaiters = ArrayList<CompletableDeferred<Unit>>()
    private val conversationsWaiters = ArrayList<CompletableDeferred<Unit>>()
    private val transfersWaiters = ArrayList<CompletableDeferred<Unit>>()

    fun requestSnapshot(immediate: Boolean = false) {
        synchronized(lock) {
            snapshotDueMs = earlierDue(snapshotDueMs, clockMs() + if (immediate) 0L else snapshotDebounceMs)
            ensureWorkerLocked()
        }
        wake.trySend(Unit)
    }

    fun requestConversations(immediate: Boolean = false) {
        synchronized(lock) {
            conversationsDueMs = earlierDue(
                conversationsDueMs,
                clockMs() + if (immediate) 0L else conversationsDebounceMs,
            )
            ensureWorkerLocked()
        }
        wake.trySend(Unit)
    }

    fun requestTransfers(immediate: Boolean = false) {
        synchronized(lock) {
            transfersDueMs = earlierDue(transfersDueMs, clockMs() + if (immediate) 0L else transfersDebounceMs)
            ensureWorkerLocked()
        }
        wake.trySend(Unit)
    }

    suspend fun awaitSnapshotNow() {
        val waiter = CompletableDeferred<Unit>()
        synchronized(lock) {
            snapshotDueMs = earlierDue(snapshotDueMs, clockMs())
            snapshotWaiters.add(waiter)
            ensureWorkerLocked()
        }
        wake.trySend(Unit)
        waiter.await()
    }

    suspend fun awaitConversationsNow() {
        val waiter = CompletableDeferred<Unit>()
        synchronized(lock) {
            conversationsDueMs = earlierDue(conversationsDueMs, clockMs())
            conversationsWaiters.add(waiter)
            ensureWorkerLocked()
        }
        wake.trySend(Unit)
        waiter.await()
    }

    suspend fun awaitTransfersNow() {
        val waiter = CompletableDeferred<Unit>()
        synchronized(lock) {
            transfersDueMs = earlierDue(transfersDueMs, clockMs())
            transfersWaiters.add(waiter)
            ensureWorkerLocked()
        }
        wake.trySend(Unit)
        waiter.await()
    }

    fun reset() {
        val toComplete = synchronized(lock) {
            snapshotDueMs = NO_DUE
            conversationsDueMs = NO_DUE
            transfersDueMs = NO_DUE
            drainAllWaitersLocked()
        }
        toComplete.forEach { it.complete(Unit) }
    }

    private fun ensureWorkerLocked() {
        if (workerActive) return
        workerActive = true
        scope.launch { runLoop() }
    }

    private suspend fun runLoop() {
        while (true) {
            val task = synchronized(lock) {
                val now = clockMs()
                when {
                    snapshotDueMs != NO_DUE && snapshotDueMs <= now -> {
                        snapshotDueMs = NO_DUE
                        val waiters = ArrayList<CompletableDeferred<Unit>>(snapshotWaiters)
                        snapshotWaiters.clear()
                        // A full snapshot also refreshes conversations and transfers.
                        if (conversationsDueMs != NO_DUE && conversationsDueMs <= now) {
                            conversationsDueMs = NO_DUE
                            waiters.addAll(conversationsWaiters)
                            conversationsWaiters.clear()
                        }
                        if (transfersDueMs != NO_DUE && transfersDueMs <= now) {
                            transfersDueMs = NO_DUE
                            waiters.addAll(transfersWaiters)
                            transfersWaiters.clear()
                        }
                        ScheduledTask.Run(TaskKind.SNAPSHOT, waiters)
                    }

                    transfersDueMs != NO_DUE && transfersDueMs <= now -> {
                        transfersDueMs = NO_DUE
                        val waiters = ArrayList<CompletableDeferred<Unit>>(transfersWaiters)
                        transfersWaiters.clear()
                        ScheduledTask.Run(TaskKind.TRANSFERS, waiters)
                    }

                    conversationsDueMs != NO_DUE && conversationsDueMs <= now -> {
                        conversationsDueMs = NO_DUE
                        val waiters = ArrayList<CompletableDeferred<Unit>>(conversationsWaiters)
                        conversationsWaiters.clear()
                        ScheduledTask.Run(TaskKind.CONVERSATIONS, waiters)
                    }

                    else -> {
                        val nextDue = minOf(snapshotDueMs, conversationsDueMs, transfersDueMs)
                        if (nextDue == NO_DUE) {
                            workerActive = false
                            ScheduledTask.Stop
                        } else {
                            ScheduledTask.Wait((nextDue - now).coerceAtLeast(1L))
                        }
                    }
                }
            }

            when (task) {
                ScheduledTask.Stop -> return
                is ScheduledTask.Wait -> withTimeoutOrNull(task.delayMs) { wake.receive() }
                is ScheduledTask.Run -> {
                    try {
                        when (task.kind) {
                            TaskKind.SNAPSHOT -> runSnapshot()
                            TaskKind.CONVERSATIONS -> runConversations()
                            TaskKind.TRANSFERS -> runTransfers()
                        }
                    } finally {
                        task.waiters.forEach { it.complete(Unit) }
                    }
                }
            }
        }
    }

    private fun drainAllWaitersLocked(): List<CompletableDeferred<Unit>> {
        val all = ArrayList<CompletableDeferred<Unit>>(
            snapshotWaiters.size + conversationsWaiters.size + transfersWaiters.size,
        )
        all.addAll(snapshotWaiters)
        all.addAll(conversationsWaiters)
        all.addAll(transfersWaiters)
        snapshotWaiters.clear()
        conversationsWaiters.clear()
        transfersWaiters.clear()
        return all
    }

    private fun earlierDue(existing: Long, candidate: Long): Long =
        if (existing == NO_DUE || candidate < existing) candidate else existing

    private enum class TaskKind {
        SNAPSHOT,
        CONVERSATIONS,
        TRANSFERS,
    }

    private sealed interface ScheduledTask {
        data object Stop : ScheduledTask
        data class Wait(val delayMs: Long) : ScheduledTask
        data class Run(val kind: TaskKind, val waiters: List<CompletableDeferred<Unit>>) : ScheduledTask
    }

    private companion object {
        const val NO_DUE = Long.MAX_VALUE
    }
}

/**
 * Process-wide singleton hosting [ReteMobileEngine], bridging UniFFI [CoreEventListener] callbacks
 * to Compose-friendly StateFlow/SharedFlow streams, and feeding Android ConnectivityManager Wi-Fi
 * IPv4 hints into Rust (fallback for Android 11+ OEM ROMs that restrict `getifaddrs()`).
 *
 * Strictly zero sockets, crypto, or SQLite logic live in Kotlin.
 */
object ReteEngineHolder {
    private const val TAG = "ReteEngineHolder"

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val lifecycleMutex = Mutex()
    private val appLockEpoch = AtomicLong(0L)
    private val pendingCoreLock = AtomicBoolean(false)
    private val cachePrunedThisStart = AtomicBoolean(false)
    private val transfersLoadedFromCore = AtomicBoolean(false)

    private val refreshCoordinator = CoalescedRefreshCoordinator(
        scope = scope,
        runSnapshot = { refreshSnapshot() },
        runConversations = { refreshConversations() },
        runTransfers = { refreshTransfers() },
    )

    @Volatile
    private var engine: ReteMobileEngine? = null

    @Volatile
    private var connectivityManager: ConnectivityManager? = null

    @Volatile
    private var networkCallbackRegistered = false

    @Volatile
    private var defaultSaveDirPath: String = ""

    @Volatile
    private var appContextRef: Context? = null

    private val activeLanNetworks = ConcurrentHashMap<Network, LinkProperties>()
    private val draftRevisions = ConcurrentHashMap<String, AtomicLong>()
    private val clipboardIdSeq = AtomicLong(1L)
    private val clipboardItemsById = LinkedHashMap<Long, IncomingClipboardItem>()
    private val clipboardMapLock = Any()

    private val _isAppInForeground = MutableStateFlow(false)
    val isAppInForeground: StateFlow<Boolean> = _isAppInForeground.asStateFlow()

    private val _incomingClipboardBanner = MutableStateFlow<IncomingClipboardItem?>(null)
    val incomingClipboardBanner: StateFlow<IncomingClipboardItem?> = _incomingClipboardBanner.asStateFlow()

    private val _uiState = MutableStateFlow(ReteUiState())
    val uiState: StateFlow<ReteUiState> = _uiState.asStateFlow()

    private val _events = MutableSharedFlow<FfiCoreEvent>(extraBufferCapacity = 256)
    val events: SharedFlow<FfiCoreEvent> = _events.asSharedFlow()

    private val _userNotices = MutableSharedFlow<String>(extraBufferCapacity = 32)
    val userNotices: SharedFlow<String> = _userNotices.asSharedFlow()

    private val listener = object : CoreEventListener {
        override fun onEvent(event: FfiCoreEvent) {
            if (event is FfiCoreEvent.ClipboardTextReceived) {
                recordIncomingClipboard(event.senderDid, event.text, event.sentAtMs.toLong())
            }
            _events.tryEmit(event)
            _uiState.update { it.copy(eventCount = it.eventCount + 1L) }
            when (event) {
                is FfiCoreEvent.PeerChanged,
                is FfiCoreEvent.PeerProfileUpdated,
                is FfiCoreEvent.NetworkHealed,
                is FfiCoreEvent.SelfProfileUpdated,
                is FfiCoreEvent.PresenceChanged,
                is FfiCoreEvent.DevicePaired,
                is FfiCoreEvent.DeviceRevoked,
                is FfiCoreEvent.GroupUpdated,
                is FfiCoreEvent.GroupAnnouncementUpdated,
                is FfiCoreEvent.ShareCabinetsUpdated,
                -> refreshCoordinator.requestSnapshot(immediate = false)

                is FfiCoreEvent.MessageReceived,
                is FfiCoreEvent.MessageStatusUpdated,
                is FfiCoreEvent.MessageRecalled,
                is FfiCoreEvent.ReadReceiptReceived,
                is FfiCoreEvent.CardUpdated,
                is FfiCoreEvent.SyncCompleted,
                -> refreshCoordinator.requestConversations(immediate = false)

                is FfiCoreEvent.FileOfferPending,
                is FfiCoreEvent.FileOfferDismissed,
                is FfiCoreEvent.FileTransferProgress,
                is FfiCoreEvent.FileTransferCompleted,
                is FfiCoreEvent.FileTransferFailed,
                is FfiCoreEvent.FileTransferRejected,
                -> {
                    when (event) {
                        is FfiCoreEvent.FileTransferProgress -> {
                            patchTransferProgress(
                                transferId = event.transferId,
                                transferred = event.transferredBytes,
                                total = event.totalBytes,
                            )
                        }

                        is FfiCoreEvent.FileOfferPending -> {
                            if (event.shouldPrompt) {
                                _uiState.update { st ->
                                    st.copy(
                                        promptedTransferIds = st.promptedTransferIds + event.transferId,
                                        dismissedTransferIds = st.dismissedTransferIds - event.transferId,
                                    )
                                }
                            }
                            refreshCoordinator.requestTransfers(immediate = true)
                            refreshCoordinator.requestConversations(immediate = true)
                        }

                        is FfiCoreEvent.FileOfferDismissed -> {
                            _uiState.update { st ->
                                st.copy(
                                    promptedTransferIds = st.promptedTransferIds - event.transferId,
                                    dismissedTransferIds = st.dismissedTransferIds + event.transferId,
                                )
                            }
                            refreshCoordinator.requestTransfers(immediate = true)
                            refreshCoordinator.requestConversations(immediate = true)
                        }

                        else -> {
                            val terminalId = when (event) {
                                is FfiCoreEvent.FileTransferCompleted -> event.transferId
                                is FfiCoreEvent.FileTransferFailed -> event.transferId
                                is FfiCoreEvent.FileTransferRejected -> event.transferId
                                else -> null
                            }
                            if (terminalId != null) {
                                _uiState.update { st ->
                                    st.copy(
                                        promptedTransferIds = st.promptedTransferIds - terminalId,
                                        dismissedTransferIds = st.dismissedTransferIds - terminalId,
                                    )
                                }
                            }
                            // Terminal transfer events bypass debounce for immediate UI feedback.
                            refreshCoordinator.requestTransfers(immediate = true)
                            if (event is FfiCoreEvent.FileTransferCompleted) {
                                refreshCoordinator.requestConversations(immediate = true)
                            }
                        }
                    }
                    if (event is FfiCoreEvent.FileTransferRejected) {
                        _userNotices.tryEmit("文件传输被拒：${event.fileName}")
                    }
                }

                is FfiCoreEvent.MultiDeviceFilePolicyUpdated -> {
                    _uiState.update { st -> st.copy(multiDevicePolicy = event.policy) }
                    refreshCoordinator.requestSnapshot(immediate = false)
                }

                is FfiCoreEvent.ClipboardTextReceived -> Unit

                is FfiCoreEvent.AppLockChanged -> {
                    appLockEpoch.incrementAndGet()
                    if (event.locked) {
                        pendingCoreLock.set(false)
                    }
                    appContextRef?.let { ctx -> AppLockPrefs.setCachedLockEnabled(ctx, event.enabled) }
                    _uiState.update { st ->
                        st.copy(
                            appLockEnabled = event.enabled,
                            appLockCoreLocked = event.locked || (event.enabled && pendingCoreLock.get()),
                            appLockBiometricUnlocked = if (!event.enabled || event.locked || pendingCoreLock.get()) {
                                false
                            } else {
                                st.appLockBiometricUnlocked
                            },
                        )
                    }
                }

                else -> Unit
            }
        }
    }

    private val networkCallback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            connectivityManager?.getLinkProperties(network)?.let { lp ->
                activeLanNetworks[network] = lp
                scope.launch { pushActiveWifiHint() }
            }
        }

        override fun onLinkPropertiesChanged(network: Network, linkProperties: LinkProperties) {
            activeLanNetworks[network] = linkProperties
            scope.launch { pushActiveWifiHint() }
        }

        override fun onLost(network: Network) {
            activeLanNetworks.remove(network)
            scope.launch { pushActiveWifiHint() }
        }
    }

    fun ensureStarted(context: Context) {
        val appContext = context.applicationContext
        appContextRef = appContext
        val bioEnabled = AppLockPrefs.isBiometricEnabled(appContext)
        val timeoutSecs = AppLockPrefs.getLockTimeoutSeconds(appContext)
        val cachedLockEnabled = AppLockPrefs.isCachedLockEnabled(appContext)
        val savedAccentHex = AppearancePrefs.getAccentHex(appContext)
        val savedThemeMode = AppearancePrefs.getThemeMode(appContext)
        if (defaultSaveDirPath.isEmpty()) {
            val saveDir = File(appContext.filesDir, "rete_data/files").apply { mkdirs() }
            defaultSaveDirPath = saveDir.absolutePath
        }
        _uiState.update {
            it.copy(
                defaultSaveDir = defaultSaveDirPath,
                accentHex = savedAccentHex,
                themeMode = savedThemeMode,
                appLockBiometricEnabled = bioEnabled,
                appLockTimeoutSeconds = timeoutSecs,
                // Always restore cached lock state while engine is null to prevent cold/restart flashes.
                appLockEnabled = if (engine == null) cachedLockEnabled else it.appLockEnabled,
                appLockCoreLocked = if (engine == null) cachedLockEnabled else it.appLockCoreLocked,
                appLockBiometricUnlocked = if (engine == null && cachedLockEnabled) false else it.appLockBiometricUnlocked,
            )
        }
        if (engine != null && _uiState.value.phase == EnginePhase.Running) {
            registerNetworkCallback(appContext)
            return
        }
        scope.launch {
            lifecycleMutex.withLock {
                if (engine != null) {
                    return@withLock
                }
                cachePrunedThisStart.set(false)
                transfersLoadedFromCore.set(false)
                _uiState.update { it.copy(phase = EnginePhase.Starting, errorMessage = null) }
                try {
                    val dataDir = File(appContext.filesDir, "rete_data").apply { mkdirs() }
                    val filesDir = File(dataDir, "files").apply { mkdirs() }
                    defaultSaveDirPath = filesDir.absolutePath
                    val deviceName = "${Build.MANUFACTURER} ${Build.MODEL}".trim().ifEmpty { "Android" }
                    val created = startEngine(
                        dataDir = dataDir.absolutePath,
                        deviceName = deviceName,
                    )
                    created.setEventListener(listener)
                    engine = created
                    registerNetworkCallback(appContext)
                    pushActiveWifiHint()
                    refreshCoordinator.awaitSnapshotNow()
                    if (transfersLoadedFromCore.get() && cachePrunedThisStart.compareAndSet(false, true)) {
                        pruneOutgoingCacheSafely(appContext)
                    }
                    _uiState.update {
                        it.copy(
                            phase = EnginePhase.Running,
                            errorMessage = null,
                            defaultSaveDir = defaultSaveDirPath,
                        )
                    }
                    Log.i(TAG, "ReteMobileEngine started at ${dataDir.absolutePath}")
                } catch (t: Throwable) {
                    Log.e(TAG, "Failed to start ReteMobileEngine", t)
                    _uiState.update {
                        it.copy(
                            phase = EnginePhase.Error,
                            errorMessage = humanizeError(t),
                        )
                    }
                }
            }
        }
    }

    fun currentEngine(): ReteMobileEngine? = engine

    fun emitNotice(message: String) {
        _userNotices.tryEmit(message)
    }

    fun triggerNetworkRefresh() {
        scope.launch {
            pushActiveWifiHint()
            engine?.notifyNetworkChanged()
            refreshCoordinator.awaitSnapshotNow()
        }
    }

    fun refreshSnapshotAsync() {
        refreshCoordinator.requestSnapshot(immediate = true)
    }

    fun refreshTransfersAsync() {
        refreshCoordinator.requestTransfers(immediate = true)
    }

    fun refreshConversationsAsync() {
        refreshCoordinator.requestConversations(immediate = true)
    }

    // -----------------------------------------------------------------------
    // Typed Suspend Wrappers for Compose Screens
    // -----------------------------------------------------------------------

    suspend fun loadMessages(convId: String, limit: UInt = 150u): List<FfiMessage> =
        withContext(Dispatchers.IO) {
            val active = engine ?: return@withContext emptyList()
            runCatching { active.getMessages(convId, limit, null) }.getOrDefault(emptyList())
        }

    suspend fun loadReactions(msgIds: List<String>): List<FfiMessageReaction> =
        withContext(Dispatchers.IO) {
            val active = engine ?: return@withContext emptyList()
            if (msgIds.isEmpty()) return@withContext emptyList()
            runCatching { active.listMessageReactions(msgIds) }.getOrDefault(emptyList())
        }

    suspend fun loadGroupDetail(groupId: String): FfiGroupDetail? =
        withContext(Dispatchers.IO) {
            val active = engine ?: return@withContext null
            runCatching { active.getGroupDetail(groupId) }.getOrNull()
        }

    suspend fun loadGroupReadStatus(groupId: String, msgId: String): Result<FfiGroupReadStatus> =
        ioCall { it.getGroupMessageReadStatus(groupId, msgId) }

    suspend fun sendText(convId: String, text: String, replyToId: String?): Result<FfiSendResult> =
        ioCall {
            val res = it.sendText(convId, text, replyToId)
            refreshCoordinator.awaitConversationsNow()
            res
        }

    suspend fun sendFile(convId: String, filePath: String): Result<Unit> =
        ioCall {
            it.sendFile(convId, filePath)
            refreshCoordinator.awaitConversationsNow()
            refreshCoordinator.awaitTransfersNow()
        }

    suspend fun sendNudge(
        targetUserId: String,
        convId: String?,
        message: String,
    ): Result<FfiNudgeAck> = ioCall { it.sendNudge(targetUserId, convId, message) }

    suspend fun markConversationRead(convId: String): Result<Unit> =
        ioCall {
            it.markConversationRead(convId)
            refreshCoordinator.awaitConversationsNow()
        }

    suspend fun recallMessage(msgId: String): Result<Boolean> =
        ioCall {
            val ok = it.recallMessage(msgId)
            refreshCoordinator.awaitConversationsNow()
            ok
        }

    suspend fun deleteMessage(msgId: String): Result<Boolean> =
        ioCall {
            val ok = it.deleteMessage(msgId)
            refreshCoordinator.awaitConversationsNow()
            ok
        }

    suspend fun toggleReaction(msgId: String, emoji: String): Result<FfiMessageReaction> =
        ioCall { it.toggleReaction(msgId, emoji) }

    suspend fun searchMessages(query: String): List<FfiMessage> =
        withContext(Dispatchers.IO) {
            val active = engine ?: return@withContext emptyList()
            if (query.isBlank()) return@withContext emptyList()
            runCatching { active.searchMessages(query.trim(), null, 80u) }.getOrDefault(emptyList())
        }

    suspend fun acceptIncomingFile(transferId: String, saveDir: String? = null): Result<Unit> =
        ioCall {
            it.acceptIncomingFile(transferId, saveDir ?: defaultSaveDirPath.ifBlank { null })
            refreshTransfers()
        }

    suspend fun rejectIncomingFile(transferId: String): Result<Unit> =
        ioCall {
            it.rejectIncomingFile(transferId)
            refreshTransfers()
        }

    suspend fun pauseTransfer(transferId: String): Result<Boolean> =
        ioCall {
            val ok = it.pauseTransfer(transferId)
            refreshTransfers()
            ok
        }

    suspend fun resumeTransfer(transferId: String): Result<Boolean> =
        ioCall {
            val ok = it.resumeTransfer(transferId)
            refreshTransfers()
            ok
        }

    suspend fun cancelTransfer(transferId: String): Result<Boolean> =
        ioCall {
            val ok = it.cancelTransfer(transferId)
            refreshTransfers()
            ok
        }

    suspend fun deleteTransferRecord(transferId: String): Result<Boolean> =
        ioCall {
            val ok = it.deleteTransferRecord(transferId)
            refreshTransfers()
            ok
        }

    suspend fun clearTransferRecords(scope: FfiTransferCleanupScope): Result<UInt> =
        ioCall {
            val removed = it.clearTransferRecords(scope)
            refreshTransfers()
            removed
        }

    // -----------------------------------------------------------------------
    // Drafts, Conversation Governance, Groups, Media Wall & Calendar Jump
    // -----------------------------------------------------------------------

    suspend fun loadDraft(convId: String): FfiDraft? =
        withContext(Dispatchers.IO) {
            val active = engine ?: return@withContext _uiState.value.draftsByConv[convId]
            runCatching { active.getDraft(convId) }.getOrNull()
        }

    private fun nextDraftRevision(convId: String): Long =
        draftRevisions.computeIfAbsent(convId) { AtomicLong(0L) }.incrementAndGet()

    private fun currentDraftRevision(convId: String): Long =
        draftRevisions[convId]?.get() ?: 0L

    private fun applyLocalDraftSnapshot(
        convId: String,
        content: String,
        replyToId: String?,
        rev: Long,
    ) {
        val cleanReply = replyToId?.trim()?.takeIf { it.isNotEmpty() }
        val isEmpty = content.trim().isEmpty() && cleanReply == null
        val nowMs = System.currentTimeMillis()
        _uiState.update { st ->
            if (currentDraftRevision(convId) != rev) return@update st
            val next = if (isEmpty) {
                st.draftsByConv - convId
            } else {
                st.draftsByConv + (
                    convId to FfiDraft(
                        convId = convId,
                        content = content,
                        replyToId = cleanReply,
                        updatedAtMs = nowMs,
                    )
                    )
            }
            st.copy(draftsByConv = next)
        }
    }

    suspend fun saveDraft(
        convId: String,
        content: String,
        replyToId: String?,
    ): Result<Unit> {
        val cleanReply = replyToId?.trim()?.takeIf { it.isNotEmpty() }
        val rev = nextDraftRevision(convId)
        val hadConvRow = _uiState.value.conversations.any { it.convId == convId }
        val isNonEmpty = content.trim().isNotEmpty() || cleanReply != null
        applyLocalDraftSnapshot(convId, content, cleanReply, rev)
        return ioCall { active ->
            active.saveDraft(convId, content, cleanReply)
            if (!hadConvRow && isNonEmpty) {
                refreshConversations()
            }
        }
    }

    /**
     * Updates the in-memory `draftsByConv` map synchronously (for instant list preview on exit)
     * and persists the draft asynchronously on the holder's IO scope so `onDispose` never blocks
     * the main thread or drops unsaved text when a screen scope is cancelled.
     */
    fun saveDraftFireAndForget(
        convId: String,
        content: String,
        replyToId: String?,
    ) {
        val cleanReply = replyToId?.trim()?.takeIf { it.isNotEmpty() }
        val rev = nextDraftRevision(convId)
        val hadConvRow = _uiState.value.conversations.any { it.convId == convId }
        val isNonEmpty = content.trim().isNotEmpty() || cleanReply != null
        applyLocalDraftSnapshot(convId, content, cleanReply, rev)
        scope.launch {
            val active = engine ?: return@launch
            if (currentDraftRevision(convId) != rev) return@launch
            runCatching {
                active.saveDraft(convId, content, cleanReply)
                if (!hadConvRow && isNonEmpty) {
                    refreshConversations()
                }
            }.onFailure { err ->
                Log.w(TAG, "Failed persisting draft for $convId", err)
            }
        }
    }

    suspend fun deleteDraft(convId: String): Result<Boolean> {
        val rev = nextDraftRevision(convId)
        applyLocalDraftSnapshot(convId, "", null, rev)
        return ioCall { active ->
            active.deleteDraft(convId)
        }
    }

    suspend fun setConversationPinned(convId: String, pinned: Boolean): Result<Boolean> =
        ioCall {
            val ok = it.setConversationPinned(convId, pinned)
            refreshConversations()
            ok
        }

    suspend fun setConversationMuted(convId: String, muted: Boolean): Result<Boolean> =
        ioCall {
            val ok = it.setConversationMuted(convId, muted)
            refreshConversations()
            ok
        }

    suspend fun createGroup(name: String, memberUserIds: List<String>): Result<FfiGroupDetail> =
        ioCall {
            val detail = it.createGroup(name, memberUserIds)
            refreshSnapshot()
            detail
        }

    suspend fun updateGroupMembers(
        groupId: String,
        addUserIds: List<String> = emptyList(),
        removeUserIds: List<String> = emptyList(),
        newName: String? = null,
    ): Result<FfiGroupDetail> = ioCall {
        val detail = it.updateGroupMembers(groupId, addUserIds, removeUserIds, newName)
        refreshSnapshot()
        detail
    }

    suspend fun publishGroupAnnouncement(
        groupId: String,
        announcement: String,
    ): Result<FfiGroupDetail> = ioCall {
        val detail = it.publishGroupAnnouncement(groupId, announcement)
        refreshSnapshot()
        detail
    }

    suspend fun queryConversationMedia(
        convId: String,
        kindFilter: FfiMediaKindFilter,
        limit: UInt = 100u,
        offset: UInt = 0u,
    ): Result<List<FfiMediaItem>> = ioCall {
        it.queryConversationMedia(convId, kindFilter, limit, offset)
    }

    suspend fun listActiveDatesInMonth(
        convId: String,
        year: Int,
        month: Int,
        tzOffsetMinutes: Int,
    ): Result<List<UInt>> = ioCall {
        it.listActiveDatesInMonth(convId, year, month.toUInt(), tzOffsetMinutes)
    }

    suspend fun getMessagesAround(
        convId: String,
        anchorTsMs: Long,
        beforeLimit: UInt,
        afterLimit: UInt,
    ): Result<List<FfiMessage>> = ioCall {
        it.getMessagesAround(convId, anchorTsMs, beforeLimit, afterLimit)
    }

    suspend fun submitCardAck(msgId: String): Result<String> =
        ioCall { it.submitCardAck(msgId) }

    suspend fun submitCardVote(msgId: String, optionIds: List<String>): Result<String> =
        ioCall { it.submitCardVote(msgId, optionIds) }

    suspend fun submitCardJielong(msgId: String, text: String): Result<String> =
        ioCall { it.submitCardJielong(msgId, text) }

    suspend fun sendAckNotice(
        convId: String,
        title: String,
        body: String,
        replyToId: String? = null,
    ): Result<FfiSendResult> = ioCall {
        val res = it.sendAckNotice(convId, title, body, replyToId)
        refreshCoordinator.awaitConversationsNow()
        res
    }

    suspend fun sendPollCard(
        convId: String,
        mode: FfiPollMode,
        title: String,
        description: String,
        options: List<String>,
        replyToId: String? = null,
    ): Result<FfiSendResult> = ioCall {
        val res = it.sendPollCard(convId, mode, title, description, options, replyToId)
        refreshCoordinator.awaitConversationsNow()
        res
    }

    suspend fun sendSignupRaffleCard(
        convId: String,
        title: String,
        description: String,
        subMode: FfiRaffleSubMode,
        drawCount: UShort,
        groupCount: UShort,
        maxParticipants: UShort? = null,
        replyToId: String? = null,
    ): Result<FfiSendResult> = ioCall {
        val res = it.sendSignupRaffleCard(
            convId,
            title,
            description,
            subMode,
            drawCount,
            groupCount,
            maxParticipants,
            replyToId,
        )
        refreshCoordinator.awaitConversationsNow()
        res
    }

    suspend fun sendBlindBoxRaffleCard(
        convId: String,
        title: String,
        description: String,
        pool: List<String>,
        revealMode: FfiBlindBoxRevealMode,
        replyToId: String? = null,
    ): Result<FfiSendResult> = ioCall {
        val res = it.sendBlindBoxRaffleCard(convId, title, description, pool, revealMode, replyToId)
        refreshCoordinator.awaitConversationsNow()
        res
    }

    suspend fun finalizeSignupRaffle(msgId: String): Result<String> =
        ioCall { it.finalizeSignupRaffle(msgId) }

    suspend fun revealBlindBoxRaffle(msgId: String): Result<String> =
        ioCall { it.revealBlindBoxRaffle(msgId) }

    suspend fun broadcastTextMessage(
        targetUserIds: List<String>,
        text: String,
    ): Result<FfiBroadcastReport> = ioCall {
        val report = it.broadcastTextMessage(targetUserIds, text)
        refreshCoordinator.awaitConversationsNow()
        report
    }

    suspend fun broadcastFile(
        targetUserIds: List<String>,
        filePath: String,
    ): Result<FfiBroadcastReport> = ioCall {
        val report = it.broadcastFile(targetUserIds, filePath)
        refreshCoordinator.awaitConversationsNow()
        refreshCoordinator.awaitTransfersNow()
        report
    }

    suspend fun joinSignupRaffle(msgId: String): Result<String> =
        ioCall { it.joinSignupRaffle(msgId) }

    suspend fun drawBlindBoxLot(msgId: String): Result<String> =
        ioCall { it.drawBlindBoxLot(msgId) }

    suspend fun resolveCasFilePath(hashHex: String): String? =
        withContext(Dispatchers.IO) {
            val active = engine ?: return@withContext null
            runCatching { active.resolveCasFilePath(hashHex) }.getOrNull()
        }

    suspend fun addManualPeer(ip: String, port: UShort): Result<FfiPeerRoute> =
        ioCall {
            val res = it.addManualPeer(ip.trim(), port)
            refreshSnapshot()
            res
        }

    suspend fun setNetworkId(networkId: String): Result<Unit> =
        ioCall {
            it.setNetworkId(networkId.trim())
            refreshSnapshot()
        }

    suspend fun setPeerRemark(userId: String, remark: String): Result<Boolean> =
        ioCall {
            val ok = it.setPeerRemark(userId, remark.trim())
            refreshSnapshot()
            ok
        }

    suspend fun setPeerBlocked(userId: String, blocked: Boolean): Result<Unit> =
        ioCall {
            it.setPeerBlocked(userId, blocked)
            refreshSnapshot()
        }

    suspend fun updateProfile(
        displayName: String?,
        department: String?,
        statusText: String?,
        offlineNotice: String?,
    ): Result<Unit> = ioCall {
        it.updateProfile(displayName, department, statusText, offlineNotice, null)
        refreshSnapshot()
    }

    suspend fun updateAvatar(avatarBytes: ByteArray): Result<Unit> = ioCall {
        it.updateAvatar(avatarBytes)
        refreshSnapshot()
    }

    suspend fun clearAvatar(): Result<Unit> = ioCall {
        it.clearAvatar()
        refreshSnapshot()
    }

    fun setAccentHex(context: Context, hex: String): String {
        val normalized = AppearancePrefs.setAccentHex(context, hex)
        _uiState.update { it.copy(accentHex = normalized) }
        return normalized
    }

    fun resetAccentHex(context: Context): String {
        val normalized = AppearancePrefs.resetAccentHex(context)
        _uiState.update { it.copy(accentHex = normalized) }
        return normalized
    }

    fun setThemeMode(context: Context, mode: ThemeMode): ThemeMode {
        val saved = AppearancePrefs.setThemeMode(context, mode)
        _uiState.update { it.copy(themeMode = saved) }
        return saved
    }

    fun dismissClipboardBanner(id: Long? = null) {
        _incomingClipboardBanner.update { current ->
            if (id == null || current?.id == id) null else current
        }
    }

    fun findClipboardItem(id: Long): IncomingClipboardItem? = synchronized(clipboardMapLock) {
        clipboardItemsById[id]
    }

    fun latestClipboardIdFor(senderDid: String, text: String, sentAtMs: Long): Long? =
        synchronized(clipboardMapLock) {
            clipboardItemsById.values.lastOrNull {
                it.senderDid == senderDid && it.sentAtMs == sentAtMs && it.text == text
            }?.id
        }

    private fun recordIncomingClipboard(senderDid: String, text: String, sentAtMs: Long) {
        val id = clipboardIdSeq.getAndIncrement()
        val initialName = _uiState.value.peerRoutes
            .firstOrNull { it.deviceId == senderDid }
            ?.deviceName
            ?.takeIf { it.isNotBlank() }
            ?: "我的电脑"
        val item = IncomingClipboardItem(
            id = id,
            senderDid = senderDid,
            senderDeviceName = initialName,
            text = text,
            sentAtMs = sentAtMs,
        )
        synchronized(clipboardMapLock) {
            clipboardItemsById[id] = item
            while (clipboardItemsById.size > 16) {
                val eldest = clipboardItemsById.keys.firstOrNull() ?: break
                clipboardItemsById.remove(eldest)
            }
        }
        if (_isAppInForeground.value) {
            _incomingClipboardBanner.value = item
        }
        // Best-effort resolve authoritative device name from own_devices in background.
        val active = engine
        if (active != null) {
            scope.launch {
                val resolvedName = runCatching {
                    active.listOwnDevices().firstOrNull { it.deviceId == senderDid }?.deviceName
                }.getOrNull()?.takeIf { it.isNotBlank() } ?: return@launch
                val updated = item.copy(senderDeviceName = resolvedName)
                synchronized(clipboardMapLock) {
                    if (clipboardItemsById.containsKey(id)) {
                        clipboardItemsById[id] = updated
                    }
                }
                _incomingClipboardBanner.update { cur ->
                    if (cur?.id == id) updated else cur
                }
            }
        }
    }

    suspend fun setPresence(presence: FfiPresenceStatus): Result<Unit> =
        ioCall {
            it.setPresence(presence)
            refreshSnapshot()
        }

    suspend fun listOwnDevices(): Result<List<FfiOwnDevice>> =
        ioCall {
            val list = it.listOwnDevices()
            _uiState.update { st -> st.copy(ownDevices = list) }
            list
        }

    suspend fun getMultiDeviceFilePolicy(): Result<FfiMultiDeviceFilePolicy> =
        ioCall {
            val policy = it.getMultiDeviceFilePolicy()
            _uiState.update { st -> st.copy(multiDevicePolicy = policy) }
            policy
        }

    suspend fun updateMultiDeviceFilePolicy(
        mode: FfiMultiDeviceFileMode,
        primaryDeviceId: String?,
        perDeviceAutoReceive: List<FfiDeviceAutoReceiveRule>,
    ): Result<FfiMultiDeviceFilePolicy> =
        ioCall {
            val updated = it.updateMultiDeviceFilePolicy(
                mode = mode,
                primaryDeviceId = primaryDeviceId,
                perDeviceAutoReceive = perDeviceAutoReceive,
            )
            _uiState.update { st -> st.copy(multiDevicePolicy = updated) }
            updated
        }

    suspend fun revokeDevice(deviceId: String): Result<Boolean> =
        ioCall {
            val ok = it.revokeDevice(deviceId)
            refreshSnapshot()
            ok
        }

    suspend fun pushClipboardText(text: String): Result<UInt> =
        ioCall { it.pushClipboardText(text) }

    suspend fun parsePairingQr(payload: String): Result<FfiPairingQrInfo> =
        ioCall { it.parsePairingQr(payload) }

    suspend fun confirmPairingPayload(payload: String): Result<String> =
        ioCall {
            val res = it.confirmPairing(payload)
            refreshSnapshot()
            "已绑定至 ${res.displayName}（${res.deviceName}），正在后台同步"
        }

    // -----------------------------------------------------------------------
    // App Lock (Argon2id PIN in lm-core + local biometric UI unlock preference)
    // -----------------------------------------------------------------------

    suspend fun getAppLockStatus(): Result<FfiAppLockStatus> =
        ioCall {
            val status = it.getAppLockStatus()
            syncAppLockStatus(status)
            status
        }

    suspend fun setAppLockPin(pin: String): Result<String> =
        ioCall {
            val recoveryCode = it.setAppLockPin(pin)
            syncAppLockStatus(it.getAppLockStatus())
            recoveryCode
        }

    suspend fun verifyAppLockPin(pin: String): Result<Boolean> =
        ioCall {
            val ok = it.verifyAppLockPin(pin)
            if (ok) {
                syncAppLockStatus(it.getAppLockStatus(), clearBiometricFlag = true)
            }
            ok
        }

    suspend fun lockApp(): Result<Unit> =
        ioCall {
            appLockEpoch.incrementAndGet()
            pendingCoreLock.set(true)
            it.lockApp()
            pendingCoreLock.set(false)
            appContextRef?.let { ctx -> AppLockPrefs.setCachedLockEnabled(ctx, true) }
            _uiState.update { st ->
                st.copy(
                    appLockEnabled = true,
                    appLockCoreLocked = true,
                    appLockBiometricUnlocked = false,
                )
            }
        }

    suspend fun disableAppLockPin(pin: String): Result<Boolean> =
        ioCall {
            val ok = it.disableAppLockPin(pin)
            if (ok) {
                appLockEpoch.incrementAndGet()
                pendingCoreLock.set(false)
                appContextRef?.let { ctx ->
                    AppLockPrefs.setCachedLockEnabled(ctx, false)
                    AppLockPrefs.setBiometricEnabled(ctx, false)
                }
                _uiState.update { st ->
                    st.copy(
                        appLockEnabled = false,
                        appLockCoreLocked = false,
                        appLockBiometricUnlocked = false,
                        appLockBiometricEnabled = false,
                    )
                }
            }
            ok
        }

    suspend fun resetAppLockWithRecovery(
        recoveryCode: String,
        newPin: String?,
    ): Result<FfiAppLockResetResult> = ioCall {
        val result = it.resetAppLockWithRecovery(recoveryCode.trim(), newPin?.takeIf { p -> p.isNotEmpty() })
        if (result.valid) {
            val status = it.getAppLockStatus()
            syncAppLockStatus(status, clearBiometricFlag = true)
            if (!status.enabled) {
                appContextRef?.let { ctx -> AppLockPrefs.setBiometricEnabled(ctx, false) }
                _uiState.update { st -> st.copy(appLockBiometricEnabled = false) }
            }
        }
        result
    }

    /**
     * Marks the local UI overlay unlocked after a verified system [androidx.biometric.BiometricPrompt]
     * callback. Never persisted across process restart; `lm-core` PIN lock remains authoritative.
     */
    fun unlockLocallyWithBiometric() {
        _uiState.update { st ->
            if (st.appLockEnabled && st.appLockBiometricEnabled) {
                st.copy(appLockBiometricUnlocked = true)
            } else {
                st
            }
        }
    }

    fun setBiometricEnabled(context: Context, enabled: Boolean) {
        AppLockPrefs.setBiometricEnabled(context, enabled)
        _uiState.update { it.copy(appLockBiometricEnabled = enabled) }
    }

    fun setLockTimeoutSeconds(context: Context, seconds: Int) {
        AppLockPrefs.setLockTimeoutSeconds(context, seconds)
        _uiState.update { it.copy(appLockTimeoutSeconds = seconds) }
    }

    fun onAppEnteredBackground(context: Context) {
        _isAppInForeground.value = false
        AppLockPrefs.setLastBackgroundAtMs(context, System.currentTimeMillis())
    }

    fun onAppReturnedToForeground(context: Context) {
        _isAppInForeground.value = true
        val state = _uiState.value
        if (!state.appLockEnabled) {
            AppLockPrefs.setLastBackgroundAtMs(context, 0L)
            return
        }
        val lastBg = AppLockPrefs.getLastBackgroundAtMs(context)
        if (lastBg <= 0L) return
        AppLockPrefs.setLastBackgroundAtMs(context, 0L)
        if (AppLockPrefs.shouldLockAfterBackground(lastBg, System.currentTimeMillis(), state.appLockTimeoutSeconds)) {
            appLockEpoch.incrementAndGet()
            pendingCoreLock.set(true)
            _uiState.update {
                it.copy(
                    appLockCoreLocked = true,
                    appLockBiometricUnlocked = false,
                )
            }
            scope.launch {
                val active = engine ?: return@launch
                runCatching { active.lockApp() }
                pendingCoreLock.set(false)
            }
        }
    }

    private fun syncAppLockStatus(status: FfiAppLockStatus, clearBiometricFlag: Boolean = false) {
        appLockEpoch.incrementAndGet()
        if (!status.enabled || status.locked) {
            pendingCoreLock.set(false)
        }
        appContextRef?.let { ctx -> AppLockPrefs.setCachedLockEnabled(ctx, status.enabled) }
        _uiState.update { st ->
            st.copy(
                appLockEnabled = status.enabled,
                appLockCoreLocked = status.locked,
                appLockBiometricUnlocked = when {
                    clearBiometricFlag || !status.enabled || !status.locked -> false
                    else -> st.appLockBiometricUnlocked
                },
            )
        }
    }

    suspend fun discoverRemoteCabinets(): Result<List<FfiRemoteShareCabinet>> =
        ioCall {
            val list = it.discoverRemoteShareCabinets()
            _uiState.update { st -> st.copy(remoteCabinets = list) }
            list
        }

    suspend fun browseRemoteShare(
        peerDeviceId: String,
        shareId: String,
        relPath: String,
        passcode: String?,
    ): Result<FfiShareListResponse> =
        ioCall { it.browseRemoteShare(peerDeviceId, shareId, relPath, passcode) }

    suspend fun pullRemoteShare(
        peerDeviceId: String,
        shareId: String,
        relPath: String,
        passcode: String?,
    ): Result<FfiSharePullStart> =
        ioCall {
            val started = it.pullFromRemoteShare(peerDeviceId, shareId, relPath, passcode)
            refreshTransfers()
            started
        }

    private suspend fun <T> ioCall(block: suspend (ReteMobileEngine) -> T): Result<T> =
        withContext(Dispatchers.IO) {
            val active = engine
                ?: return@withContext Result.failure(IllegalStateException("引擎尚未就绪，请稍候重试"))
            runCatching { block(active) }.fold(
                onSuccess = { Result.success(it) },
                onFailure = { Result.failure(Exception(humanizeError(it))) },
            )
        }

    fun humanizeError(t: Throwable): String {
        val raw = t.message?.takeIf { it.isNotBlank() } ?: return "操作失败，请重试"
        return when (t) {
            is FfiException.NotRunning -> "后台引擎已停止"
            is FfiException.PeerUnavailable -> "对方当前不在线或已被屏蔽"
            is FfiException.RateLimited -> "操作过于频繁，请稍后再试"
            is FfiException.InvalidArgument -> raw.removePrefix("invalid argument: ").trim()
            is FfiException.Transfer -> raw.removePrefix("transfer error: ").trim()
            is FfiException.Pairing -> raw.removePrefix("pairing error: ").trim()
            is FfiException.Network -> raw.removePrefix("network error: ").trim()
            is FfiException.Storage -> raw.removePrefix("storage error: ").trim()
            is FfiException.AppLock -> raw.removePrefix("app lock error: ").trim()
            is FfiException.Internal -> raw.removePrefix("internal error: ").trim()
            else -> raw
        }.ifBlank { "操作失败，请重试" }
    }

    fun shutdown() {
        scope.launch {
            lifecycleMutex.withLock {
                refreshCoordinator.reset()
                draftRevisions.clear()
                unregisterNetworkCallback()
                val active = engine
                engine = null
                try {
                    active?.clearEventListener()
                    active?.shutdown()
                } catch (t: Throwable) {
                    Log.w(TAG, "Error during engine shutdown", t)
                }
                val ctx = appContextRef
                val cachedLockEnabled = ctx?.let { AppLockPrefs.isCachedLockEnabled(it) } ?: false
                val bioEnabled = ctx?.let { AppLockPrefs.isBiometricEnabled(it) } ?: false
                val timeoutSecs = ctx?.let { AppLockPrefs.getLockTimeoutSeconds(it) }
                    ?: AppLockPrefs.DEFAULT_TIMEOUT_SECONDS
                _uiState.update {
                    ReteUiState(
                        phase = EnginePhase.Stopped,
                        defaultSaveDir = defaultSaveDirPath,
                        accentHex = ctx?.let { AppearancePrefs.getAccentHex(it) }
                            ?: AppearancePrefs.DEFAULT_ACCENT_HEX,
                        themeMode = ctx?.let { AppearancePrefs.getThemeMode(it) }
                            ?: AppearancePrefs.DEFAULT_THEME_MODE,
                        appLockEnabled = cachedLockEnabled,
                        appLockCoreLocked = cachedLockEnabled,
                        appLockBiometricEnabled = bioEnabled,
                        appLockTimeoutSeconds = timeoutSecs,
                    )
                }
            }
        }
    }

    private fun pruneOutgoingCacheSafely(appContext: Context) {
        val snapshots = _uiState.value.transfers.map { tr ->
            OutgoingTransferSnapshot(
                isSend = tr.direction == FfiTransferDirection.SEND,
                localPath = tr.localPath,
                state = when (tr.state) {
                    FfiTransferState.PENDING_MANUAL -> OutgoingCacheTransferState.PENDING_MANUAL
                    FfiTransferState.QUEUED -> OutgoingCacheTransferState.QUEUED
                    FfiTransferState.TRANSFERRING -> OutgoingCacheTransferState.TRANSFERRING
                    FfiTransferState.PAUSED -> OutgoingCacheTransferState.PAUSED
                    FfiTransferState.DONE -> OutgoingCacheTransferState.DONE
                    FfiTransferState.FAILED -> OutgoingCacheTransferState.FAILED
                    FfiTransferState.CANCELED -> OutgoingCacheTransferState.CANCELED
                },
                hasRemoteCopy = tr.hasRemoteCopy,
                updatedAtMs = tr.updatedAtMs,
            )
        }
        val protectedPaths = FileUriHelper.collectProtectedOutgoingPaths(
            transfers = snapshots,
            nowMs = System.currentTimeMillis(),
        )
        val removed = FileUriHelper.pruneOutgoingCache(appContext, protectedPaths)
        if (removed > 0) {
            Log.i(TAG, "Pruned $removed expired/over-quota outgoing cache file(s)")
        }
    }

    private fun refreshSnapshot() {
        val active = engine ?: return
        runCatching {
            val epochBefore = appLockEpoch.get()
            val profile = active.getSelfProfile()
            val net = active.getNetworkStatus()
            val peers = active.listPeers(includeBlocked = true)
            val routes = active.listPeerRoutes()
            val convs = active.listConversations()
            val draftRevSnapshot = draftRevisions.mapValues { (_, v) -> v.get() }
            val drafts = active.listDrafts().associateBy { it.convId }
            val transfers = active.listTransfers()
            val localExistsMap = transfers.associate { tr ->
                tr.transferId to FileUriHelper.localFileExists(tr.localPath)
            }
            val ownDevices = runCatching { active.listOwnDevices() }.getOrElse { _uiState.value.ownDevices }
            val multiDevicePolicy = runCatching { active.getMultiDeviceFilePolicy() }.getOrElse {
                _uiState.value.multiDevicePolicy
            }
            transfersLoadedFromCore.set(true)
            val cabinets = active.listRemoteShareCabinets()
            val lockStatus = active.getAppLockStatus()
            val canApplyLockStatus = epochBefore == appLockEpoch.get() && !pendingCoreLock.get()
            if (canApplyLockStatus) {
                appContextRef?.let { ctx -> AppLockPrefs.setCachedLockEnabled(ctx, lockStatus.enabled) }
            }
            _uiState.update {
                it.copy(
                    profile = profile,
                    networkStatus = net,
                    peers = peers,
                    peerRoutes = routes,
                    conversations = convs,
                    draftsByConv = mergeDraftMaps(it.draftsByConv, drafts, draftRevSnapshot),
                    transfers = transfers,
                    transferLocalExists = localExistsMap,
                    ownDevices = ownDevices,
                    multiDevicePolicy = multiDevicePolicy,
                    remoteCabinets = cabinets,
                    appLockEnabled = if (canApplyLockStatus) lockStatus.enabled else it.appLockEnabled,
                    appLockCoreLocked = if (canApplyLockStatus) lockStatus.locked else it.appLockCoreLocked,
                    appLockBiometricUnlocked = when {
                        !canApplyLockStatus -> it.appLockBiometricUnlocked
                        !lockStatus.enabled || !lockStatus.locked -> false
                        else -> it.appLockBiometricUnlocked
                    },
                )
            }
        }.onFailure { err ->
            Log.w(TAG, "Failed refreshing engine snapshot", err)
        }
    }

    private fun mergeDraftMaps(
        current: Map<String, FfiDraft>,
        loaded: Map<String, FfiDraft>,
        revSnapshot: Map<String, Long>,
    ): Map<String, FfiDraft> {
        val merged = HashMap<String, FfiDraft>(loaded)
        for ((cid, revRef) in draftRevisions) {
            val snap = revSnapshot[cid] ?: 0L
            if (revRef.get() != snap) {
                // Keep optimistic in-memory entry when a newer local edit raced this DB read.
                val local = current[cid]
                if (local != null) {
                    merged[cid] = local
                } else {
                    merged.remove(cid)
                }
            }
        }
        return merged
    }

    private fun refreshConversations() {
        val active = engine ?: return
        runCatching {
            val convs = active.listConversations()
            val draftRevSnapshot = draftRevisions.mapValues { (_, v) -> v.get() }
            val drafts = active.listDrafts().associateBy { it.convId }
            convs to (drafts to draftRevSnapshot)
        }.onSuccess { (convs, draftPair) ->
            val (drafts, revSnapshot) = draftPair
            _uiState.update {
                it.copy(
                    conversations = convs,
                    draftsByConv = mergeDraftMaps(it.draftsByConv, drafts, revSnapshot),
                )
            }
        }
    }

    private fun refreshTransfers() {
        val active = engine ?: return
        runCatching {
            val list = active.listTransfers()
            val localExistsMap = list.associate { tr ->
                tr.transferId to FileUriHelper.localFileExists(tr.localPath)
            }
            list to localExistsMap
        }.onSuccess { (list, localExistsMap) ->
            transfersLoadedFromCore.set(true)
            _uiState.update {
                it.copy(
                    transfers = list,
                    transferLocalExists = localExistsMap,
                )
            }
        }
    }

    private fun patchTransferProgress(transferId: String, transferred: ULong, total: ULong) {
        var found = false
        _uiState.update { state ->
            val updated = state.transfers.map { tr ->
                if (tr.transferId == transferId) {
                    found = true
                    tr.copy(
                        transferred = transferred,
                        totalSize = if (total > 0uL) total else tr.totalSize,
                        state = if (tr.state == FfiTransferState.QUEUED) {
                            FfiTransferState.TRANSFERRING
                        } else {
                            tr.state
                        },
                    )
                } else {
                    tr
                }
            }
            state.copy(transfers = updated)
        }
        if (!found) {
            refreshCoordinator.requestTransfers(immediate = false)
        }
    }

    private fun registerNetworkCallback(appContext: Context) {
        if (networkCallbackRegistered) return
        val cm = appContext.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            ?: return
        connectivityManager = cm
        val request = NetworkRequest.Builder()
            .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
            .addTransportType(NetworkCapabilities.TRANSPORT_ETHERNET)
            .build()
        runCatching {
            cm.registerNetworkCallback(request, networkCallback)
            networkCallbackRegistered = true
        }.onFailure { err ->
            Log.w(TAG, "Could not register NetworkCallback", err)
        }
    }

    private fun unregisterNetworkCallback() {
        if (!networkCallbackRegistered) return
        runCatching {
            connectivityManager?.unregisterNetworkCallback(networkCallback)
        }
        networkCallbackRegistered = false
    }

    private fun pushActiveWifiHint() {
        val cm = connectivityManager ?: return
        val lp = activeLanNetworks.entries.firstOrNull { (net, _) ->
            val caps = cm.getNetworkCapabilities(net) ?: return@firstOrNull false
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
                caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)
        }?.value ?: cm.activeNetwork?.let { active ->
            val caps = cm.getNetworkCapabilities(active)
            if (caps != null && (
                    caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
                        caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)
                    )
            ) {
                cm.getLinkProperties(active)
            } else {
                null
            }
        }
        if (lp == null) {
            val active = engine
            if (active != null) {
                runCatching { active.updateAndroidWifiHint("", "", "") }
                runCatching { active.notifyNetworkChanged() }
            }
            _uiState.update { it.copy(wifiHintIp = null, wifiHintInterface = null) }
            return
        }
        applyLinkPropertiesHint(lp)
    }

    private fun applyLinkPropertiesHint(lp: LinkProperties) {
        val ipv4 = lp.linkAddresses.firstOrNull { addr ->
            val ip = addr.address
            ip is Inet4Address && !ip.isLoopbackAddress && !ip.isLinkLocalAddress
        }
        val active = engine ?: return
        if (ipv4 == null) {
            runCatching { active.updateAndroidWifiHint("", "", "") }
            _uiState.update { it.copy(wifiHintIp = null, wifiHintInterface = null) }
            return
        }
        val ipStr = ipv4.address.hostAddress ?: return
        val netmaskStr = prefixLengthToNetmask(ipv4.prefixLength)
        val ifaceName = lp.interfaceName ?: "wlan0"
        runCatching {
            active.updateAndroidWifiHint(ifaceName, ipStr, netmaskStr)
            active.notifyNetworkChanged()
        }.onFailure { err ->
            Log.w(TAG, "Failed injecting Wi-Fi hint ($ifaceName $ipStr/$netmaskStr)", err)
        }
        _uiState.update {
            it.copy(wifiHintIp = ipStr, wifiHintInterface = ifaceName)
        }
    }

    private fun prefixLengthToNetmask(prefixLength: Int): String {
        val clamped = prefixLength.coerceIn(1, 32)
        val mask = (-1L shl (32 - clamped)) and 0xFFFFFFFFL
        return "${(mask shr 24) and 0xFF}.${(mask shr 16) and 0xFF}.${(mask shr 8) and 0xFF}.${mask and 0xFF}"
    }
}
