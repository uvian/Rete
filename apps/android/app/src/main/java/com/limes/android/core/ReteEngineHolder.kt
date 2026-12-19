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
import com.limes.android.ffi.FfiConversation
import com.limes.android.ffi.FfiCoreEvent
import com.limes.android.ffi.FfiException
import com.limes.android.ffi.FfiGroupDetail
import com.limes.android.ffi.FfiGroupReadStatus
import com.limes.android.ffi.FfiMessage
import com.limes.android.ffi.FfiMessageReaction
import com.limes.android.ffi.FfiNetworkStatus
import com.limes.android.ffi.FfiNudgeAck
import com.limes.android.ffi.FfiOwnDevice
import com.limes.android.ffi.FfiPairingQrInfo
import com.limes.android.ffi.FfiPeerInfo
import com.limes.android.ffi.FfiPeerRoute
import com.limes.android.ffi.FfiPresenceStatus
import com.limes.android.ffi.FfiRemoteShareCabinet
import com.limes.android.ffi.FfiSelfProfile
import com.limes.android.ffi.FfiSendResult
import com.limes.android.ffi.FfiShareListResponse
import com.limes.android.ffi.FfiSharePullStart
import com.limes.android.ffi.FfiTransfer
import com.limes.android.ffi.ReteMobileEngine
import com.limes.android.ffi.startEngine
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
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
import java.io.File
import java.net.Inet4Address
import java.util.concurrent.ConcurrentHashMap

enum class EnginePhase {
    Stopped,
    Starting,
    Running,
    Error,
}

data class ReteUiState(
    val phase: EnginePhase = EnginePhase.Stopped,
    val errorMessage: String? = null,
    val profile: FfiSelfProfile? = null,
    val networkStatus: FfiNetworkStatus? = null,
    val peers: List<FfiPeerInfo> = emptyList(),
    val peerRoutes: List<FfiPeerRoute> = emptyList(),
    val conversations: List<FfiConversation> = emptyList(),
    val transfers: List<FfiTransfer> = emptyList(),
    val remoteCabinets: List<FfiRemoteShareCabinet> = emptyList(),
    val wifiHintIp: String? = null,
    val wifiHintInterface: String? = null,
    val eventCount: Long = 0L,
    val defaultSaveDir: String = "",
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

    private val _uiState = MutableStateFlow(ReteUiState())
    val uiState: StateFlow<ReteUiState> = _uiState.asStateFlow()

    private val _events = MutableSharedFlow<FfiCoreEvent>(extraBufferCapacity = 256)
    val events: SharedFlow<FfiCoreEvent> = _events.asSharedFlow()

    private val _userNotices = MutableSharedFlow<String>(extraBufferCapacity = 32)
    val userNotices: SharedFlow<String> = _userNotices.asSharedFlow()

    private val listener = object : CoreEventListener {
        override fun onEvent(event: FfiCoreEvent) {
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
                -> scope.launch { refreshSnapshot() }

                is FfiCoreEvent.MessageReceived,
                is FfiCoreEvent.MessageStatusUpdated,
                is FfiCoreEvent.MessageRecalled,
                is FfiCoreEvent.ReadReceiptReceived,
                is FfiCoreEvent.CardUpdated,
                is FfiCoreEvent.SyncCompleted,
                -> scope.launch { refreshConversations() }

                is FfiCoreEvent.FileOfferPending,
                is FfiCoreEvent.FileTransferProgress,
                is FfiCoreEvent.FileTransferCompleted,
                is FfiCoreEvent.FileTransferFailed,
                is FfiCoreEvent.FileTransferRejected,
                -> {
                    if (event is FfiCoreEvent.FileTransferProgress) {
                        patchTransferProgress(
                            transferId = event.transferId,
                            transferred = event.transferredBytes,
                            total = event.totalBytes,
                        )
                    } else {
                        scope.launch { refreshTransfers() }
                    }
                    if (event is FfiCoreEvent.FileTransferRejected) {
                        _userNotices.tryEmit("文件传输被拒：${event.fileName}")
                    }
                }

                is FfiCoreEvent.ClipboardTextReceived -> {
                    _userNotices.tryEmit("收到来自其他设备的剪贴板内容")
                }

                is FfiCoreEvent.AppLockChanged -> {
                    appContextRef?.let { ctx -> AppLockPrefs.setCachedLockEnabled(ctx, event.enabled) }
                    _uiState.update { st ->
                        st.copy(
                            appLockEnabled = event.enabled,
                            appLockCoreLocked = event.locked,
                            appLockBiometricUnlocked = if (!event.enabled || event.locked) {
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
                pushActiveWifiHint()
            }
        }

        override fun onLinkPropertiesChanged(network: Network, linkProperties: LinkProperties) {
            activeLanNetworks[network] = linkProperties
            pushActiveWifiHint()
        }

        override fun onLost(network: Network) {
            activeLanNetworks.remove(network)
            pushActiveWifiHint()
        }
    }

    fun ensureStarted(context: Context) {
        val appContext = context.applicationContext
        appContextRef = appContext
        val bioEnabled = AppLockPrefs.isBiometricEnabled(appContext)
        val timeoutSecs = AppLockPrefs.getLockTimeoutSeconds(appContext)
        val cachedLockEnabled = AppLockPrefs.isCachedLockEnabled(appContext)
        if (defaultSaveDirPath.isEmpty()) {
            val saveDir = File(appContext.filesDir, "rete_data/files").apply { mkdirs() }
            defaultSaveDirPath = saveDir.absolutePath
            _uiState.update {
                it.copy(
                    defaultSaveDir = defaultSaveDirPath,
                    appLockBiometricEnabled = bioEnabled,
                    appLockTimeoutSeconds = timeoutSecs,
                    appLockEnabled = if (engine == null) cachedLockEnabled else it.appLockEnabled,
                    appLockCoreLocked = if (engine == null) cachedLockEnabled else it.appLockCoreLocked,
                )
            }
        } else {
            _uiState.update {
                it.copy(
                    appLockBiometricEnabled = bioEnabled,
                    appLockTimeoutSeconds = timeoutSecs,
                )
            }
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
                    refreshSnapshot()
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
            refreshSnapshot()
        }
    }

    fun refreshSnapshotAsync() {
        scope.launch { refreshSnapshot() }
    }

    fun refreshTransfersAsync() {
        scope.launch { refreshTransfers() }
    }

    fun refreshConversationsAsync() {
        scope.launch { refreshConversations() }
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
            refreshConversations()
            res
        }

    suspend fun sendFile(convId: String, filePath: String): Result<Unit> =
        ioCall {
            it.sendFile(convId, filePath)
            refreshConversations()
            refreshTransfers()
        }

    suspend fun sendNudge(
        targetUserId: String,
        convId: String?,
        message: String,
    ): Result<FfiNudgeAck> = ioCall { it.sendNudge(targetUserId, convId, message) }

    suspend fun markConversationRead(convId: String): Result<Unit> =
        ioCall {
            it.markConversationRead(convId)
            refreshConversations()
        }

    suspend fun recallMessage(msgId: String): Result<Boolean> =
        ioCall {
            val ok = it.recallMessage(msgId)
            refreshConversations()
            ok
        }

    suspend fun deleteMessage(msgId: String): Result<Boolean> =
        ioCall {
            val ok = it.deleteMessage(msgId)
            refreshConversations()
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

    suspend fun submitCardAck(msgId: String): Result<String> =
        ioCall { it.submitCardAck(msgId) }

    suspend fun submitCardVote(msgId: String, optionIds: List<String>): Result<String> =
        ioCall { it.submitCardVote(msgId, optionIds) }

    suspend fun submitCardJielong(msgId: String, text: String): Result<String> =
        ioCall { it.submitCardJielong(msgId, text) }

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

    suspend fun setPresence(presence: FfiPresenceStatus): Result<Unit> =
        ioCall {
            it.setPresence(presence)
            refreshSnapshot()
        }

    suspend fun listOwnDevices(): Result<List<FfiOwnDevice>> =
        ioCall { it.listOwnDevices() }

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
            it.lockApp()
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
        AppLockPrefs.setLastBackgroundAtMs(context, System.currentTimeMillis())
    }

    fun onAppReturnedToForeground(context: Context) {
        val state = _uiState.value
        if (!state.appLockEnabled) {
            AppLockPrefs.setLastBackgroundAtMs(context, 0L)
            return
        }
        val lastBg = AppLockPrefs.getLastBackgroundAtMs(context)
        if (lastBg <= 0L) return
        AppLockPrefs.setLastBackgroundAtMs(context, 0L)
        val elapsedMs = (System.currentTimeMillis() - lastBg).coerceAtLeast(0L)
        val timeoutMs = state.appLockTimeoutSeconds.toLong() * 1000L
        if (elapsedMs >= timeoutMs) {
            _uiState.update {
                it.copy(
                    appLockCoreLocked = true,
                    appLockBiometricUnlocked = false,
                )
            }
            scope.launch {
                runCatching { engine?.lockApp() }
            }
        }
    }

    private fun syncAppLockStatus(status: FfiAppLockStatus, clearBiometricFlag: Boolean = false) {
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
                unregisterNetworkCallback()
                val active = engine
                engine = null
                try {
                    active?.clearEventListener()
                    active?.shutdown()
                } catch (t: Throwable) {
                    Log.w(TAG, "Error during engine shutdown", t)
                }
                _uiState.update { ReteUiState(phase = EnginePhase.Stopped) }
            }
        }
    }

    private suspend fun refreshSnapshot() {
        val active = engine ?: return
        runCatching {
            val profile = active.getSelfProfile()
            val net = active.getNetworkStatus()
            val peers = active.listPeers(includeBlocked = true)
            val routes = active.listPeerRoutes()
            val convs = active.listConversations()
            val transfers = active.listTransfers()
            val cabinets = active.listRemoteShareCabinets()
            val lockStatus = active.getAppLockStatus()
            appContextRef?.let { ctx -> AppLockPrefs.setCachedLockEnabled(ctx, lockStatus.enabled) }
            _uiState.update {
                it.copy(
                    profile = profile,
                    networkStatus = net,
                    peers = peers,
                    peerRoutes = routes,
                    conversations = convs,
                    transfers = transfers,
                    remoteCabinets = cabinets,
                    appLockEnabled = lockStatus.enabled,
                    appLockCoreLocked = lockStatus.locked,
                    appLockBiometricUnlocked = if (!lockStatus.enabled || !lockStatus.locked) {
                        false
                    } else {
                        it.appLockBiometricUnlocked
                    },
                )
            }
        }.onFailure { err ->
            Log.w(TAG, "Failed refreshing engine snapshot", err)
        }
    }

    private fun refreshConversations() {
        val active = engine ?: return
        runCatching { active.listConversations() }
            .onSuccess { convs -> _uiState.update { it.copy(conversations = convs) } }
    }

    private fun refreshTransfers() {
        val active = engine ?: return
        runCatching { active.listTransfers() }
            .onSuccess { list -> _uiState.update { it.copy(transfers = list) } }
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
                        state = if (tr.state == com.limes.android.ffi.FfiTransferState.QUEUED) {
                            com.limes.android.ffi.FfiTransferState.TRANSFERRING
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
            scope.launch { refreshTransfers() }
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
            runCatching { engine?.updateAndroidWifiHint("", "", "") }
            _uiState.update { it.copy(wifiHintIp = null, wifiHintInterface = null) }
            engine?.notifyNetworkChanged()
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
