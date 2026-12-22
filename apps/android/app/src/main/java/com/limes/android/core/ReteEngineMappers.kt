package com.limes.android.core

import android.net.ConnectivityManager
import android.net.LinkAddress
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import com.limes.android.ffi.FfiDraft
import com.limes.android.ffi.FfiException
import com.limes.android.ffi.FfiPeerRoute
import com.limes.android.ffi.FfiTransfer
import com.limes.android.ffi.FfiTransferDirection
import com.limes.android.ffi.FfiTransferState
import java.net.Inet4Address
import java.util.concurrent.atomic.AtomicLong

/** Pure DTO mapping, cache protection, draft merge, and network-hint helpers for [ReteEngineHolder]. */
internal data class TransferProgressPatchResult(
    val transfers: List<FfiTransfer>,
    val found: Boolean,
)

internal data class LanIpv4Hint(
    val ifaceName: String,
    val ip: String,
    val netmask: String,
)

internal fun humanizeFfiError(t: Throwable): String {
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

internal fun FfiTransferState.toOutgoingCacheState(): OutgoingCacheTransferState = when (this) {
    FfiTransferState.PENDING_MANUAL -> OutgoingCacheTransferState.PENDING_MANUAL
    FfiTransferState.QUEUED -> OutgoingCacheTransferState.QUEUED
    FfiTransferState.TRANSFERRING -> OutgoingCacheTransferState.TRANSFERRING
    FfiTransferState.PAUSED -> OutgoingCacheTransferState.PAUSED
    FfiTransferState.DONE -> OutgoingCacheTransferState.DONE
    FfiTransferState.FAILED -> OutgoingCacheTransferState.FAILED
    FfiTransferState.CANCELED -> OutgoingCacheTransferState.CANCELED
}

internal fun mapTransfersToOutgoingSnapshots(
    transfers: List<FfiTransfer>,
): List<OutgoingTransferSnapshot> = transfers.map { tr ->
    OutgoingTransferSnapshot(
        isSend = tr.direction == FfiTransferDirection.SEND,
        localPath = tr.localPath,
        state = tr.state.toOutgoingCacheState(),
        hasRemoteCopy = tr.hasRemoteCopy,
        updatedAtMs = tr.updatedAtMs,
    )
}

internal fun collectProtectedPathsForTransfers(
    transfers: List<FfiTransfer>,
    nowMs: Long = System.currentTimeMillis(),
): Set<String> = FileUriHelper.collectProtectedOutgoingPaths(
    transfers = mapTransfersToOutgoingSnapshots(transfers),
    nowMs = nowMs,
)

internal fun buildTransferLocalExistsMap(
    transfers: List<FfiTransfer>,
): Map<String, Boolean> = transfers.associate { tr ->
    tr.transferId to FileUriHelper.localFileExists(tr.localPath)
}

internal fun applyTransferProgressPatch(
    transfers: List<FfiTransfer>,
    transferId: String,
    transferred: ULong,
    total: ULong,
): TransferProgressPatchResult {
    var found = false
    val updated = transfers.map { tr ->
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
    return TransferProgressPatchResult(transfers = updated, found = found)
}

internal fun normalizeReplyToId(replyToId: String?): String? =
    replyToId?.trim()?.takeIf { it.isNotEmpty() }

internal fun buildUpdatedDraftsMap(
    current: Map<String, FfiDraft>,
    convId: String,
    content: String,
    cleanReply: String?,
    nowMs: Long,
): Map<String, FfiDraft> {
    val isEmpty = content.trim().isEmpty() && cleanReply == null
    return if (isEmpty) {
        current - convId
    } else {
        current + (
            convId to FfiDraft(
                convId = convId,
                content = content,
                replyToId = cleanReply,
                updatedAtMs = nowMs,
            )
            )
    }
}

internal fun mergeDraftMapsByRevision(
    current: Map<String, FfiDraft>,
    loaded: Map<String, FfiDraft>,
    revSnapshot: Map<String, Long>,
    currentRevisions: Map<String, AtomicLong>,
): Map<String, FfiDraft> {
    val merged = HashMap<String, FfiDraft>(loaded)
    for ((cid, revRef) in currentRevisions) {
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

internal fun resolveInitialClipboardSenderName(
    peerRoutes: List<FfiPeerRoute>,
    senderDid: String,
): String = peerRoutes
    .firstOrNull { it.deviceId == senderDid }
    ?.deviceName
    ?.takeIf { it.isNotBlank() }
    ?: "我的电脑"

internal fun selectActiveLanLinkProperties(
    cm: ConnectivityManager,
    activeLanNetworks: Map<Network, LinkProperties>,
): LinkProperties? = activeLanNetworks.entries.firstOrNull { (net, _) ->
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

internal fun findLanIpv4LinkAddress(lp: LinkProperties): LinkAddress? =
    lp.linkAddresses.firstOrNull { addr ->
        val ip = addr.address
        ip is Inet4Address && !ip.isLoopbackAddress && !ip.isLinkLocalAddress
    }

internal fun buildLanIpv4Hint(interfaceName: String?, ipv4: LinkAddress): LanIpv4Hint? {
    val ipStr = ipv4.address.hostAddress ?: return null
    val netmaskStr = prefixLengthToNetmask(ipv4.prefixLength)
    val ifaceName = interfaceName ?: "wlan0"
    return LanIpv4Hint(ifaceName = ifaceName, ip = ipStr, netmask = netmaskStr)
}

internal fun prefixLengthToNetmask(prefixLength: Int): String {
    val clamped = prefixLength.coerceIn(1, 32)
    val mask = (-1L shl (32 - clamped)) and 0xFFFFFFFFL
    return "${(mask shr 24) and 0xFF}.${(mask shr 16) and 0xFF}.${(mask shr 8) and 0xFF}.${mask and 0xFF}"
}
