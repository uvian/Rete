package com.limes.android.core

import com.limes.android.ffi.FfiTransfer
import com.limes.android.ffi.FfiTransferDirection
import com.limes.android.ffi.FfiTransferState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class Session16ModelsAndAggregationTest {

    private fun makeTransfer(
        id: String,
        msgId: String = "m1",
        convId: String? = "grp:g1",
        direction: FfiTransferDirection = FfiTransferDirection.SEND,
        peerDid: String = "peer_1",
        fileName: String = "report.pdf",
        relPath: String = "",
        totalSize: ULong = 100uL,
        transferred: ULong = 0uL,
        state: FfiTransferState = FfiTransferState.QUEUED,
        localPath: String = "/cache/report.pdf",
        hasRemoteCopy: Boolean = false,
        updatedAtMs: Long = 1_000L,
    ): FfiTransfer = FfiTransfer(
        transferId = id,
        msgId = msgId,
        convId = convId,
        direction = direction,
        peerDid = peerDid,
        fileName = fileName,
        relPath = relPath,
        totalSize = totalSize,
        transferred = transferred,
        state = state,
        localPath = localPath,
        blake3Hash = null,
        hasRemoteCopy = hasRemoteCopy,
        updatedAtMs = updatedAtMs,
    )

    @Test
    fun cardParser_parsesSignupComputedOutcomeForDrawOrderAndGroup() {
        val drawJson = """
            {
              "kind": "raffle",
              "mode": "signup",
              "title": "年会抽奖",
              "description": "抽 2 人",
              "sub_mode": "draw",
              "draw_count": 2,
              "participants": {
                "u1": {"nonce_hex": "aa", "joined_at": 1},
                "u2": {"nonce_hex": "bb", "joined_at": 2},
                "u3": {"nonce_hex": "cc", "joined_at": 3}
              },
              "finalized": true,
              "finalized_participants": ["u1", "u2", "u3"],
              "computed_outcome": {
                "winners": ["u3", "u1"],
                "shuffled_uids": ["u3", "u1", "u2"],
                "groups": [],
                "verified": true,
                "combined_seed_short": "0123456789ab"
              }
            }
        """.trimIndent()
        val drawCard = CardParser.parse(drawJson, "u1") as CollabCard.Raffle
        assertTrue(drawCard.finalized)
        assertEquals("draw", drawCard.subMode)
        val drawOutcome = drawCard.computedOutcome
        assertNotNull(drawOutcome)
        assertEquals(listOf("u3", "u1"), drawOutcome!!.winners)
        assertEquals(listOf("u3", "u1", "u2"), drawOutcome.shuffledUids)
        assertTrue(drawOutcome.groups.isEmpty())
        assertTrue(drawOutcome.verified)
        assertEquals("0123456789ab", drawOutcome.seedShort)

        val orderJson = """
            {
              "kind": "raffle",
              "mode": "signup",
              "title": "汇报顺序",
              "sub_mode": "order",
              "finalized": true,
              "computed_outcome": {
                "winners": ["u2", "u1"],
                "shuffled_uids": ["u2", "u1"],
                "groups": [],
                "verified": true,
                "combined_seed_short": "abcdef123456"
              }
            }
        """.trimIndent()
        val orderCard = CardParser.parse(orderJson, "u1") as CollabCard.Raffle
        assertEquals("order", orderCard.subMode)
        assertEquals(listOf("u2", "u1"), orderCard.computedOutcome?.shuffledUids)
        assertEquals("abcdef123456", orderCard.computedOutcome?.seedShort)

        val groupJson = """
            {
              "kind": "raffle",
              "mode": "signup",
              "title": "自由分组",
              "sub_mode": "group",
              "group_count": 2,
              "finalized": true,
              "computed_outcome": {
                "winners": [],
                "shuffled_uids": ["u1", "u2", "u3", "u4"],
                "groups": [["u1", "u3"], ["u2", "u4"]],
                "verified": false,
                "combined_seed_short": "deadbeef0000"
              }
            }
        """.trimIndent()
        val groupCard = CardParser.parse(groupJson, "u1") as CollabCard.Raffle
        assertEquals("group", groupCard.subMode)
        assertEquals(listOf(listOf("u1", "u3"), listOf("u2", "u4")), groupCard.computedOutcome?.groups)
        assertFalse(groupCard.computedOutcome?.verified == true)
        assertEquals("deadbeef0000", groupCard.computedOutcome?.seedShort)

        val pendingJson = """{"kind":"raffle","mode":"signup","title":"报名中","finalized":false}"""
        val pendingCard = CardParser.parse(pendingJson, "u1") as CollabCard.Raffle
        assertFalse(pendingCard.finalized)
        assertNull(pendingCard.computedOutcome)
    }

    @Test
    fun groupFileMeta_parsesSingleAndFolderAndRejectsInvalidJson() {
        val singleJson = """
            {
              "limes_group_file": {
                "transfer_id": "t_grp_1",
                "file_name": "需求评审.pdf",
                "total_size": 4096,
                "chunk_size": 1024
              }
            }
        """.trimIndent()
        val single = GroupFileMeta.parse(singleJson)
        assertEquals(
            GroupFileMeta(
                transferId = "t_grp_1",
                fileName = "需求评审.pdf",
                totalSize = 4096L,
                entryCount = 0,
            ),
            single,
        )

        val folderJson = """
            {
              "limes_group_file": {
                "transfer_id": "t_folder_root",
                "file_name": "设计稿",
                "total_size": 10240,
                "chunk_size": 1024,
                "entries": [
                  {"transfer_id": "e1", "file_name": "a.png", "total_size": 4096, "chunk_size": 1024},
                  {"transfer_id": "e2", "file_name": "b.png", "total_size": 6144, "chunk_size": 1024}
                ]
              }
            }
        """.trimIndent()
        val folder = GroupFileMeta.parse(folderJson)
        assertEquals("t_folder_root", folder?.transferId)
        assertEquals("设计稿", folder?.fileName)
        assertEquals(10240L, folder?.totalSize)
        assertEquals(2, folder?.entryCount)

        assertNull(GroupFileMeta.parse(null))
        assertNull(GroupFileMeta.parse(""))
        assertNull(GroupFileMeta.parse("{not-json"))
        assertNull(GroupFileMeta.parse("""{"kind":"poll","title":"x"}"""))
        assertNull(GroupFileMeta.parse("""{"limes_group_file":{"transfer_id":"","file_name":"a"}}"""))
    }

    @Test
    fun mergeConversationTransfers_preservesHiddenAndOverlaysLiveState() {
        val hiddenDone = makeTransfer(
            id = "t_hidden",
            msgId = "m1",
            state = FfiTransferState.DONE,
            transferred = 100uL,
            localPath = "/cache/hidden.bin",
            hasRemoteCopy = false,
            updatedAtMs = 1_000L,
        )
        val activeBase = makeTransfer(
            id = "t_active",
            msgId = "m2",
            state = FfiTransferState.QUEUED,
            transferred = 10uL,
            localPath = "",
            updatedAtMs = 1_500L,
        )
        val activeLive = activeBase.copy(
            state = FfiTransferState.TRANSFERRING,
            transferred = 75uL,
            localPath = "/recv/active.bin",
            hasRemoteCopy = true,
            updatedAtMs = 2_000L,
        )
        val brandNewSameConv = makeTransfer(
            id = "t_new_same",
            msgId = "m3",
            convId = "grp:g1",
            state = FfiTransferState.QUEUED,
        )
        val otherConv = makeTransfer(
            id = "t_other",
            msgId = "m9",
            convId = "dm:u2",
            state = FfiTransferState.DONE,
        )

        val merged = mergeConversationTransfers(
            convTransfers = listOf(hiddenDone, activeBase),
            liveTransfers = listOf(activeLive, brandNewSameConv, otherConv),
            convId = "grp:g1",
        )
        val byId = merged.associateBy { it.transferId }
        assertEquals(setOf("t_hidden", "t_active", "t_new_same"), byId.keys)
        assertEquals(FfiTransferState.DONE, byId["t_hidden"]?.state)
        assertEquals(FfiTransferState.TRANSFERRING, byId["t_active"]?.state)
        assertEquals(75uL, byId["t_active"]?.transferred)
        assertEquals("/recv/active.bin", byId["t_active"]?.localPath)
        assertTrue(byId["t_active"]?.hasRemoteCopy == true)
    }

    @Test
    fun resolveMessageTransferView_aggregatesGroupFanoutFolderAndReceiver() {
        // 1. Sender single-file fanout across two recipients: size must NOT double.
        val meta = GroupFileMeta("t_fan_1", "spec.pdf", 100L, 0)
        val fan1 = makeTransfer(
            id = "t_fan_1",
            peerDid = "peer_a",
            totalSize = 100uL,
            transferred = 100uL,
            state = FfiTransferState.DONE,
            localPath = "/cache/spec.pdf",
        )
        val fan2 = makeTransfer(
            id = "t_fan_2",
            peerDid = "peer_b",
            totalSize = 100uL,
            transferred = 40uL,
            state = FfiTransferState.TRANSFERRING,
            localPath = "/cache/spec.pdf",
        )
        val fanView = resolveMessageTransferView(
            transfers = listOf(fan2, fan1),
            groupFileMeta = meta,
            isMine = true,
            localExistsById = mapOf("t_fan_1" to true, "t_fan_2" to true),
        )!!
        assertEquals("t_fan_1", fanView.primary.transferId)
        assertEquals("t_fan_2", fanView.actionTransferId)
        assertEquals(100L, fanView.displayTotalSize)
        assertEquals(70L, fanView.displayTransferred)
        assertEquals(FfiTransferState.TRANSFERRING, fanView.displayState)
        assertTrue(fanView.localExists)
        assertEquals(1, fanView.itemCount)

        // 2. Sender group folder with multiple distinct files: sum totalSize & transferred.
        val folderMeta = GroupFileMeta("t_f_root", "设计稿", 300L, 2)
        val f1 = makeTransfer(
            id = "t_f_1",
            fileName = "a.png",
            relPath = "设计稿/a.png",
            totalSize = 100uL,
            transferred = 100uL,
            state = FfiTransferState.DONE,
            localPath = "/cache/a.png",
        )
        val f2 = makeTransfer(
            id = "t_f_2",
            fileName = "b.png",
            relPath = "设计稿/b.png",
            totalSize = 200uL,
            transferred = 50uL,
            state = FfiTransferState.PAUSED,
            localPath = "/cache/b.png",
        )
        val folderView = resolveMessageTransferView(
            transfers = listOf(f1, f2),
            groupFileMeta = folderMeta,
            isMine = true,
            localExistsById = mapOf("t_f_1" to true, "t_f_2" to true),
        )!!
        assertEquals("设计稿", folderView.displayFileName)
        assertEquals("t_f_1", folderView.primary.transferId)
        assertEquals("t_f_2", folderView.actionTransferId)
        assertEquals(300L, folderView.displayTotalSize)
        assertEquals(150L, folderView.displayTransferred)
        assertEquals(FfiTransferState.PAUSED, folderView.displayState)
        assertEquals(2, folderView.itemCount)

        // 3. Receiver prefers RECV record over SEND record and preserves prompt flags.
        val sendRow = makeTransfer(
            id = "t_send_row",
            direction = FfiTransferDirection.SEND,
            state = FfiTransferState.DONE,
            localPath = "/sender/spec.pdf",
        )
        val recvRow = makeTransfer(
            id = "t_recv_row",
            direction = FfiTransferDirection.RECV,
            state = FfiTransferState.PENDING_MANUAL,
            localPath = "",
        )
        val recvView = resolveMessageTransferView(
            transfers = listOf(sendRow, recvRow),
            groupFileMeta = GroupFileMeta("t_send_row", "spec.pdf", 100L, 0),
            isMine = false,
            localExistsById = mapOf("t_send_row" to true, "t_recv_row" to false),
            promptedTransferIds = setOf("t_recv_row"),
        )!!
        assertEquals("t_recv_row", recvView.primary.transferId)
        assertEquals(FfiTransferState.PENDING_MANUAL, recvView.displayState)
        assertTrue(recvView.isPrompted)
        assertFalse(recvView.isDismissed)

        // 4. Sender falls back to another SEND row whose local copy exists when meta ID is missing on disk.
        val metaMissingLocal = makeTransfer(
            id = "t_meta_gone",
            direction = FfiTransferDirection.SEND,
            state = FfiTransferState.DONE,
            localPath = "/gone.pdf",
        )
        val altLocal = makeTransfer(
            id = "t_alt_ok",
            direction = FfiTransferDirection.SEND,
            state = FfiTransferState.DONE,
            localPath = "/present.pdf",
        )
        val fallbackView = resolveMessageTransferView(
            transfers = listOf(metaMissingLocal, altLocal),
            groupFileMeta = GroupFileMeta("t_meta_gone", "spec.pdf", 100L, 0),
            isMine = true,
            localExistsById = mapOf("t_meta_gone" to false, "t_alt_ok" to true),
        )!!
        assertEquals("t_alt_ok", fallbackView.primary.transferId)
        assertTrue(fallbackView.localExists)
    }

    @Test
    fun selectForwardableTransfer_requiresDoneAndExistingLocalFile() {
        val active = makeTransfer("t_active", state = FfiTransferState.TRANSFERRING, localPath = "/a")
        val doneMissing = makeTransfer("t_gone", state = FfiTransferState.DONE, localPath = "/missing")
        val doneRecv = makeTransfer(
            "t_recv_done",
            direction = FfiTransferDirection.RECV,
            state = FfiTransferState.DONE,
            localPath = "/recv/ok",
        )
        val doneSend = makeTransfer(
            "t_send_done",
            direction = FfiTransferDirection.SEND,
            state = FfiTransferState.DONE,
            localPath = "/send/ok",
        )

        val chosen = selectForwardableTransfer(
            transfers = listOf(active, doneMissing, doneRecv, doneSend),
            localExistsById = mapOf(
                "t_active" to true,
                "t_gone" to false,
                "t_recv_done" to true,
                "t_send_done" to true,
            ),
        )
        assertEquals("t_send_done", chosen?.transferId)

        val metaPreferred = selectForwardableTransfer(
            transfers = listOf(doneSend, doneRecv),
            localExistsById = mapOf("t_send_done" to true, "t_recv_done" to true),
            groupFileMeta = GroupFileMeta("t_recv_done", "spec.pdf", 100L, 0),
        )
        assertEquals("t_recv_done", metaPreferred?.transferId)

        assertNull(
            selectForwardableTransfer(
                transfers = listOf(active, doneMissing),
                localExistsById = mapOf("t_active" to true, "t_gone" to false),
            ),
        )
    }
}
