package com.limes.android.core

import com.limes.android.ffi.FfiPeerInfo
import com.limes.android.ffi.FfiPresenceStatus
import com.limes.android.ffi.FfiRouteKind
import com.limes.android.ffi.FfiTransfer
import com.limes.android.ffi.FfiTransferDirection
import com.limes.android.ffi.FfiTransferState
import com.limes.android.ui.components.filterColleaguesByQuery
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class Session19PerfAndPickerTest {

    private fun makeTransfer(
        id: String,
        state: FfiTransferState,
        transferred: ULong,
        totalSize: ULong,
    ) = FfiTransfer(
        transferId = id,
        msgId = "msg-$id",
        convId = "dm:peer",
        direction = FfiTransferDirection.RECV,
        peerDid = "did-1",
        fileName = "$id.bin",
        relPath = "",
        totalSize = totalSize,
        transferred = transferred,
        state = state,
        localPath = "/tmp/$id.bin",
        blake3Hash = null,
        hasRemoteCopy = false,
        updatedAtMs = 1_000L,
    )

    private fun makePeer(
        uid: String,
        displayName: String,
        remark: String = "",
        department: String = "",
    ) = FfiPeerInfo(
        userId = uid,
        displayName = displayName,
        department = department,
        remark = remark,
        statusText = "",
        offlineNotice = "",
        avatarHash = null,
        isBlocked = false,
        isSelf = false,
        isOnline = true,
        presence = FfiPresenceStatus.ONLINE,
        routeKind = FfiRouteKind.DIRECT,
        routeLabel = "直连",
        onlineDeviceCount = 1u,
        updatedAtMs = 1_000L,
    )

    @Test
    fun applyLiveTransferProgress_emptyProgressReturnsSameListInstance() {
        val list = listOf(makeTransfer("t1", FfiTransferState.QUEUED, 0uL, 100uL))
        val result = applyLiveTransferProgress(list, emptyMap())
        assertSame(list, result)
    }

    @Test
    fun applyLiveTransferProgress_overridesProgressAndPromotesQueuedToTransferring() {
        val transfers = listOf(
            makeTransfer("queued-moving", FfiTransferState.QUEUED, 0uL, 100uL),
            makeTransfer("queued-zero", FfiTransferState.QUEUED, 0uL, 100uL),
            makeTransfer("active-keep-total", FfiTransferState.TRANSFERRING, 10uL, 500uL),
            makeTransfer("untouched", FfiTransferState.PAUSED, 25uL, 200uL),
            makeTransfer("done-immutable", FfiTransferState.DONE, 300uL, 300uL),
        )
        val progress = mapOf(
            "queued-moving" to TransferProgressSnapshot(transferred = 42uL, totalSize = 120uL),
            "queued-zero" to TransferProgressSnapshot(transferred = 0uL, totalSize = 100uL),
            "active-keep-total" to TransferProgressSnapshot(transferred = 250uL, totalSize = 0uL),
            "done-immutable" to TransferProgressSnapshot(transferred = 100uL, totalSize = 300uL),
        )

        val merged = applyLiveTransferProgress(transfers, progress).associateBy { it.transferId }

        val queuedMoving = merged.getValue("queued-moving")
        assertEquals(42uL, queuedMoving.transferred)
        assertEquals(120uL, queuedMoving.totalSize)
        assertEquals(FfiTransferState.TRANSFERRING, queuedMoving.state)

        val queuedZero = merged.getValue("queued-zero")
        assertEquals(0uL, queuedZero.transferred)
        assertEquals(FfiTransferState.QUEUED, queuedZero.state)

        val activeKeepTotal = merged.getValue("active-keep-total")
        assertEquals(250uL, activeKeepTotal.transferred)
        assertEquals(500uL, activeKeepTotal.totalSize)
        assertEquals(FfiTransferState.TRANSFERRING, activeKeepTotal.state)

        val untouched = merged.getValue("untouched")
        assertEquals(25uL, untouched.transferred)
        assertEquals(200uL, untouched.totalSize)
        assertEquals(FfiTransferState.PAUSED, untouched.state)

        val doneImmutable = merged.getValue("done-immutable")
        assertEquals(300uL, doneImmutable.transferred)
        assertEquals(FfiTransferState.DONE, doneImmutable.state)
    }

    @Test
    fun filterColleaguesByQuery_matchesNameRemarkAndDepartmentCaseInsensitively() {
        val colleagues = listOf(
            makePeer("u1", "Alice Zhang", remark = "张总监", department = "Product"),
            makePeer("u2", "Bob Li", remark = "", department = "Engineering"),
            makePeer("u3", "Carol Wang", remark = "设计Carol", department = "Design"),
        )

        assertEquals(colleagues, filterColleaguesByQuery(colleagues, ""))
        assertEquals(colleagues, filterColleaguesByQuery(colleagues, "   "))
        assertEquals(listOf("u1"), filterColleaguesByQuery(colleagues, "  alice ").map { it.userId })
        assertEquals(listOf("u1"), filterColleaguesByQuery(colleagues, "总监").map { it.userId })
        assertEquals(listOf("u2"), filterColleaguesByQuery(colleagues, "ENGINEER").map { it.userId })
        assertEquals(listOf("u3"), filterColleaguesByQuery(colleagues, "设计carol").map { it.userId })
        assertTrue(filterColleaguesByQuery(colleagues, "nonexistent").isEmpty())
    }
}
