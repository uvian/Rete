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
import com.limes.android.ffi.FfiConversation
import com.limes.android.ffi.FfiCoreEvent
import com.limes.android.ffi.FfiNetworkStatus
import com.limes.android.ffi.FfiPeerInfo
import com.limes.android.ffi.FfiSelfProfile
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
    val conversations: List<FfiConversation> = emptyList(),
    val transfers: List<FfiTransfer> = emptyList(),
    val wifiHintIp: String? = null,
    val wifiHintInterface: String? = null,
    val eventCount: Long = 0L,
)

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

    private val activeLanNetworks = ConcurrentHashMap<Network, LinkProperties>()

    private val _uiState = MutableStateFlow(ReteUiState())
    val uiState: StateFlow<ReteUiState> = _uiState.asStateFlow()

    private val _events = MutableSharedFlow<FfiCoreEvent>(extraBufferCapacity = 128)
    val events: SharedFlow<FfiCoreEvent> = _events.asSharedFlow()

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
                -> scope.launch { refreshSnapshot() }

                is FfiCoreEvent.MessageReceived,
                is FfiCoreEvent.MessageStatusUpdated,
                is FfiCoreEvent.MessageRecalled,
                is FfiCoreEvent.ReadReceiptReceived,
                -> scope.launch { refreshConversations() }

                is FfiCoreEvent.FileOfferPending,
                is FfiCoreEvent.FileTransferProgress,
                is FfiCoreEvent.FileTransferCompleted,
                is FfiCoreEvent.FileTransferFailed,
                is FfiCoreEvent.FileTransferRejected,
                -> scope.launch { refreshTransfers() }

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
                    _uiState.update { it.copy(phase = EnginePhase.Running, errorMessage = null) }
                    Log.i(TAG, "ReteMobileEngine started at ${dataDir.absolutePath}")
                } catch (t: Throwable) {
                    Log.e(TAG, "Failed to start ReteMobileEngine", t)
                    _uiState.update {
                        it.copy(
                            phase = EnginePhase.Error,
                            errorMessage = t.message ?: t::class.java.simpleName,
                        )
                    }
                }
            }
        }
    }

    fun currentEngine(): ReteMobileEngine? = engine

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
            val convs = active.listConversations()
            val transfers = active.listTransfers()
            _uiState.update {
                it.copy(
                    profile = profile,
                    networkStatus = net,
                    peers = peers,
                    conversations = convs,
                    transfers = transfers,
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
