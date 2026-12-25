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

internal data class ResolvedMessageTransfer(
    val primary: FfiTransfer,
    val actionTransferId: String,
    val displayFileName: String,
    val displayTotalSize: Long,
    val displayTransferred: Long,
    val displayState: FfiTransferState,
    val localExists: Boolean,
    val isPrompted: Boolean,
    val isDismissed: Boolean,
    val itemCount: Int,
)

/**
 * Merges conversation-scoped transfer rows (unfiltered by `hidden_in_center`) with real-time
 * progress/state entries from Transfer Center (`liveTransfers`).
 */
internal fun mergeConversationTransfers(
    convTransfers: List<FfiTransfer>,
    liveTransfers: List<FfiTransfer>,
    convId: String,
): List<FfiTransfer> {
    val liveById = liveTransfers.associateBy { it.transferId }
    val merged = LinkedHashMap<String, FfiTransfer>(convTransfers.size + liveTransfers.size)
    for (base in convTransfers) {
        val live = liveById[base.transferId]
        merged[base.transferId] = if (live != null) {
            base.copy(
                transferred = live.transferred,
                totalSize = if (live.totalSize > 0uL) live.totalSize else base.totalSize,
                state = live.state,
                localPath = live.localPath.ifBlank { base.localPath },
                hasRemoteCopy = live.hasRemoteCopy || base.hasRemoteCopy,
                updatedAtMs = maxOf(base.updatedAtMs, live.updatedAtMs),
            )
        } else {
            base
        }
    }
    for (live in liveTransfers) {
        if (live.convId == convId && live.transferId !in merged) {
            merged[live.transferId] = live
        }
    }
    return merged.values.toList()
}

private fun aggregateTransferState(states: List<FfiTransferState>): FfiTransferState = when {
    states.any { it == FfiTransferState.TRANSFERRING } -> FfiTransferState.TRANSFERRING
    states.any { it == FfiTransferState.QUEUED } -> FfiTransferState.QUEUED
    states.any { it == FfiTransferState.PAUSED } -> FfiTransferState.PAUSED
    states.any { it == FfiTransferState.PENDING_MANUAL } -> FfiTransferState.PENDING_MANUAL
    states.any { it == FfiTransferState.FAILED } -> FfiTransferState.FAILED
    states.any { it == FfiTransferState.DONE } -> FfiTransferState.DONE
    else -> FfiTransferState.CANCELED
}

/**
 * Deterministically aggregates one or more `file_transfers` rows belonging to the same message
 * (e.g. group fanout across multiple recipients or a group folder with multiple files) into a
 * single chat bubble display view.
 */
internal fun resolveMessageTransferView(
    transfers: List<FfiTransfer>,
    groupFileMeta: GroupFileMeta?,
    isMine: Boolean,
    localExistsById: Map<String, Boolean>,
    promptedTransferIds: Set<String> = emptySet(),
    dismissedTransferIds: Set<String> = emptySet(),
): ResolvedMessageTransfer? {
    if (transfers.isEmpty()) return null

    val sendRows = transfers.filter { it.direction == FfiTransferDirection.SEND }
    val recvRows = transfers.filter { it.direction == FfiTransferDirection.RECV }
    val pool = if (isMine) {
        if (sendRows.isNotEmpty()) sendRows else transfers
    } else {
        if (recvRows.isNotEmpty()) recvRows else transfers
    }

    val distinctFileKeys = pool.map { "${it.relPath}|${it.fileName}" }.toSet()
    val isMultiFile = (groupFileMeta?.entryCount ?: 0) > 1 || distinctFileKeys.size > 1
    val metaTid = groupFileMeta?.transferId

    val primary = if (isMine) {
        val metaLocal = metaTid?.let { tid ->
            pool.firstOrNull {
                it.transferId == tid && it.localPath.isNotBlank() && localExistsById[it.transferId] == true
            }
        }
        metaLocal
            ?: pool.firstOrNull {
                it.direction == FfiTransferDirection.SEND &&
                    it.localPath.isNotBlank() &&
                    localExistsById[it.transferId] == true
            }
            ?: metaTid?.let { tid -> pool.firstOrNull { it.transferId == tid } }
            ?: pool.firstOrNull { it.direction == FfiTransferDirection.SEND && it.localPath.isNotBlank() }
            ?: pool.firstOrNull { it.direction == FfiTransferDirection.SEND }
            ?: pool.first()
    } else {
        val metaMatch = if (!isMultiFile && metaTid != null) {
            pool.firstOrNull { it.transferId == metaTid }
        } else {
            null
        }
        metaMatch
            ?: pool.firstOrNull { it.state == FfiTransferState.TRANSFERRING }
            ?: pool.firstOrNull { it.state == FfiTransferState.QUEUED }
            ?: pool.firstOrNull { it.state == FfiTransferState.PAUSED }
            ?: pool.firstOrNull { it.state == FfiTransferState.PENDING_MANUAL }
            ?: pool.firstOrNull {
                it.state == FfiTransferState.DONE && localExistsById[it.transferId] == true
            }
            ?: pool.firstOrNull { it.state == FfiTransferState.FAILED }
            ?: pool.firstOrNull { it.state == FfiTransferState.DONE }
            ?: pool.first()
    }

    val displayState = if (pool.size == 1) {
        primary.state
    } else {
        aggregateTransferState(pool.map { it.state })
    }

    val actionTransferId = when (displayState) {
        FfiTransferState.TRANSFERRING,
        FfiTransferState.QUEUED,
        FfiTransferState.PAUSED,
        FfiTransferState.PENDING_MANUAL,
        FfiTransferState.FAILED,
        -> pool.firstOrNull { it.state == displayState }?.transferId ?: primary.transferId
        else -> primary.transferId
    }

    val displayTotalSize = if (isMultiFile) {
        maxOf(
            pool.sumOf { it.totalSize.toLong().coerceAtLeast(0L) },
            groupFileMeta?.totalSize ?: 0L,
        )
    } else {
        maxOf(
            pool.maxOf { it.totalSize.toLong().coerceAtLeast(0L) },
            groupFileMeta?.totalSize ?: 0L,
        )
    }

    val displayTransferred = if (isMultiFile) {
        pool.sumOf { row ->
            val rowTotal = row.totalSize.toLong().coerceAtLeast(0L)
            val rowDone = row.transferred.toLong().coerceAtLeast(0L)
            if (rowTotal > 0L) rowDone.coerceAtMost(rowTotal) else rowDone
        }.let { sum -> if (displayTotalSize > 0L) sum.coerceAtMost(displayTotalSize) else sum }
    } else if (pool.size == 1) {
        primary.transferred.toLong().coerceAtLeast(0L)
    } else if (displayState == FfiTransferState.DONE) {
        displayTotalSize
    } else {
        val avg = pool.sumOf { it.transferred.toLong().coerceAtLeast(0L) } / pool.size.toLong()
        if (displayTotalSize > 0L) avg.coerceAtMost(displayTotalSize) else avg
    }

    val displayFileName = if (isMultiFile && !groupFileMeta?.fileName.isNullOrBlank()) {
        groupFileMeta!!.fileName
    } else {
        primary.fileName
    }
    val itemCount = if (isMultiFile) {
        maxOf(groupFileMeta?.entryCount ?: 0, distinctFileKeys.size).coerceAtLeast(1)
    } else {
        1
    }
    val isPrompted = pool.any { it.transferId in promptedTransferIds }
    val isDismissed = !isPrompted && primary.transferId in dismissedTransferIds

    return ResolvedMessageTransfer(
        primary = primary,
        actionTransferId = actionTransferId,
        displayFileName = displayFileName,
        displayTotalSize = displayTotalSize,
        displayTransferred = displayTransferred,
        displayState = displayState,
        localExists = localExistsById[primary.transferId] == true,
        isPrompted = isPrompted,
        isDismissed = isDismissed,
        itemCount = itemCount,
    )
}

/**
 * Selects a forwardable transfer from all transfer rows linked to a message: must be `DONE` with a
 * non-empty `localPath` that exists on disk.
 */
internal fun selectForwardableTransfer(
    transfers: List<FfiTransfer>,
    localExistsById: Map<String, Boolean>,
    groupFileMeta: GroupFileMeta? = null,
): FfiTransfer? {
    val candidates = transfers.filter { tr ->
        tr.state == FfiTransferState.DONE &&
            tr.localPath.isNotBlank() &&
            localExistsById[tr.transferId] == true
    }
    if (candidates.isEmpty()) return null
    groupFileMeta?.transferId?.let { metaTid ->
        candidates.firstOrNull { it.transferId == metaTid }?.let { return it }
    }
    return candidates.firstOrNull { it.direction == FfiTransferDirection.SEND }
        ?: candidates.first()
}

/**
 * Overlays high-frequency in-memory transfer progress snapshots onto a discrete transfer snapshot
 * without forcing app-wide [ReteUiState] recompositions.
 */
internal fun applyLiveTransferProgress(
    transfers: List<FfiTransfer>,
    progressById: Map<String, TransferProgressSnapshot>,
): List<FfiTransfer> {
    if (transfers.isEmpty() || progressById.isEmpty()) return transfers
    var changed = false
    val updated = transfers.map { tr ->
        val snap = progressById[tr.transferId] ?: return@map tr
        if (tr.state == FfiTransferState.DONE ||
            tr.state == FfiTransferState.FAILED ||
            tr.state == FfiTransferState.CANCELED
        ) {
            return@map tr
        }
        val nextTotal = if (snap.totalSize > 0uL) snap.totalSize else tr.totalSize
        val nextState = if (tr.state == FfiTransferState.QUEUED && snap.transferred > 0uL) {
            FfiTransferState.TRANSFERRING
        } else {
            tr.state
        }
        if (tr.transferred == snap.transferred &&
            tr.totalSize == nextTotal &&
            tr.state == nextState
        ) {
            tr
        } else {
            changed = true
            tr.copy(
                transferred = snap.transferred,
                totalSize = nextTotal,
                state = nextState,
            )
        }
    }
    return if (changed) updated else transfers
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
