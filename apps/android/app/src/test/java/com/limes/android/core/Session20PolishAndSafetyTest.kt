package com.limes.android.core

import com.limes.android.ffi.FfiMessage
import com.limes.android.ffi.FfiMessageStatus
import com.limes.android.ffi.FfiMessageType
import com.limes.android.ffi.FfiTransfer
import com.limes.android.ffi.FfiTransferDirection
import com.limes.android.ffi.FfiTransferState
import com.limes.android.ui.components.GalleryImageItem
import com.limes.android.ui.screens.collectChatGalleryImages
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class Session20PolishAndSafetyTest {

    private fun makeMessage(
        msgId: String = "m1",
        msgType: FfiMessageType = FfiMessageType.TEXT,
        content: String = "",
        status: FfiMessageStatus = FfiMessageStatus.DELIVERED,
        createdAtMs: Long = 1_000L,
        extraJson: String? = null,
    ) = FfiMessage(
        msgId = msgId,
        convId = "dm:peer",
        senderUid = "peer-1",
        senderDid = "did-1",
        msgType = msgType,
        content = content,
        replyToId = null,
        status = status,
        createdAtMs = createdAtMs,
        extraJson = extraJson,
    )

    private fun makeTransfer(
        transferId: String,
        msgId: String,
        fileName: String,
        localPath: String,
        state: FfiTransferState = FfiTransferState.DONE,
        direction: FfiTransferDirection = FfiTransferDirection.RECV,
    ) = FfiTransfer(
        transferId = transferId,
        msgId = msgId,
        convId = "dm:peer",
        direction = direction,
        peerDid = "did-1",
        fileName = fileName,
        relPath = "",
        totalSize = 1024uL,
        transferred = if (state == FfiTransferState.DONE) 1024uL else 0uL,
        state = state,
        localPath = localPath,
        blake3Hash = null,
        hasRemoteCopy = true,
        updatedAtMs = 1_000L,
    )

    // -----------------------------------------------------------------------
    // formatReplyPreview
    // -----------------------------------------------------------------------

    @Test
    fun formatReplyPreview_plainTextFlattensNewlinesAndTruncates() {
        val multiLine = makeMessage(content = "  第一行\n\n第二行\t  第三行  ")
        assertEquals("第一行 第二行 第三行", formatReplyPreview(multiLine))

        val longText = makeMessage(content = "A".repeat(85))
        val preview = formatReplyPreview(longText)
        assertEquals(61, preview.length)
        assertTrue(preview.endsWith("…"))
        assertEquals("A".repeat(60) + "…", preview)
    }

    @Test
    fun formatReplyPreview_recalledMessage() {
        val recalled = makeMessage(
            content = "原内容不应泄露",
            status = FfiMessageStatus.RECALLED,
        )
        assertEquals("消息已撤回", formatReplyPreview(recalled))
    }

    @Test
    fun formatReplyPreview_burnMessagesCoverAllStates() {
        val nowMs = 10_000L

        val burnTextActive = makeMessage(
            content = "机密文字",
            extraJson = """{"limes_burn":{"ttl_secs":30,"burned":false}}""",
        )
        assertEquals("[阅后即焚消息]", formatReplyPreview(burnTextActive, nowMs))

        val burnImageActive = makeMessage(
            msgType = FfiMessageType.IMAGE,
            content = "secret.jpg",
            extraJson = """{"limes_burn":{"ttl_secs":30,"burned":false,"media_mime":"image/jpeg","media_size":512}}""",
        )
        assertEquals("[阅后即焚图片]", formatReplyPreview(burnImageActive, nowMs))

        val burnImageFlagOnly = makeMessage(
            msgType = FfiMessageType.TEXT,
            content = "secret",
            extraJson = """{"limes_burn":{"ttl_secs":60,"burned":false,"media_mime":"image/png"}}""",
        )
        assertEquals("[阅后即焚图片]", formatReplyPreview(burnImageFlagOnly, nowMs))

        val burnDestroyedFlag = makeMessage(
            content = "已销毁内容",
            extraJson = """{"limes_burn":{"ttl_secs":30,"burned":true}}""",
        )
        assertEquals("[阅后即焚消息已销毁]", formatReplyPreview(burnDestroyedFlag, nowMs))

        val burnExpiredByTime = makeMessage(
            content = "过期文字",
            extraJson = """{"limes_burn":{"ttl_secs":30,"revealed_at_ms":5000,"expires_at_ms":10000,"burned":false}}""",
        )
        assertEquals("[阅后即焚消息已销毁]", formatReplyPreview(burnExpiredByTime, nowMs))

        val burnRawMarkerText = makeMessage(
            content = "绝不能泄露",
            extraJson = """{"limes_burn":{"raw":"broken"}}""",
        )
        assertEquals("[阅后即焚消息]", formatReplyPreview(burnRawMarkerText, nowMs))

        val burnRawMarkerImage = makeMessage(
            msgType = FfiMessageType.IMAGE,
            content = "img.png",
            extraJson = """{"limes_burn":{"raw":"broken"}}""",
        )
        assertEquals("[阅后即焚图片]", formatReplyPreview(burnRawMarkerImage, nowMs))
    }

    @Test
    fun formatReplyPreview_collabCards() {
        val ack = makeMessage(
            content = "请阅知",
            extraJson = """{"kind":"ack_notice","title":"周例会调整","require_ack":true,"acks":{}}""",
        )
        assertEquals("[收到通知] 周例会调整", formatReplyPreview(ack))

        val poll = makeMessage(
            extraJson = """{"kind":"poll","mode":"single","title":"团建地点","options":[],"votes":{}}""",
        )
        assertEquals("[投票] 团建地点", formatReplyPreview(poll))

        val jielong = makeMessage(
            extraJson = """{"kind":"poll","mode":"jielong","title":"午餐报名","options":[],"entries":{}}""",
        )
        assertEquals("[接龙] 午餐报名", formatReplyPreview(jielong))

        val raffle = makeMessage(
            extraJson = """{"kind":"raffle","mode":"signup","title":"值日安排","participants":{}}""",
        )
        assertEquals("[抓阄] 值日安排", formatReplyPreview(raffle))

        val sticker = makeMessage(
            extraJson = """{"kind":"sticker","hash":"abcd1234","mime":"image/webp"}""",
        )
        assertEquals("[表情]", formatReplyPreview(sticker))
    }

    @Test
    fun formatReplyPreview_mediaAndFiles() {
        val img = makeMessage(msgType = FfiMessageType.IMAGE, content = "photo.png")
        assertEquals("[图片]", formatReplyPreview(img))

        val filePlain = makeMessage(msgType = FfiMessageType.FILE, content = "需求文档.pdf")
        assertEquals("[文件] 需求文档.pdf", formatReplyPreview(filePlain))

        val fileGroupMeta = makeMessage(
            msgType = FfiMessageType.FILE,
            content = "旧名称",
            extraJson = """{"limes_group_file":{"transfer_id":"t1","file_name":"最终方案.docx","total_size":1024,"entries":[]}}""",
        )
        assertEquals("[文件] 最终方案.docx", formatReplyPreview(fileGroupMeta))

        val folder = makeMessage(msgType = FfiMessageType.FOLDER, content = "设计稿归档")
        assertEquals("[文件夹] 设计稿归档", formatReplyPreview(folder))

        val fileBlank = makeMessage(msgType = FfiMessageType.FILE, content = "   ")
        assertEquals("[文件]", formatReplyPreview(fileBlank))
    }

    // -----------------------------------------------------------------------
    // hasEnoughCacheSpace
    // -----------------------------------------------------------------------

    @Test
    fun hasEnoughCacheSpace_unknownAndNonPositiveSizesRequireReserveOnly() {
        val reserve = DEFAULT_CACHE_FREE_RESERVE_BYTES
        assertTrue(hasEnoughCacheSpace(fileSizeBytes = null, availableBytes = reserve))
        assertFalse(hasEnoughCacheSpace(fileSizeBytes = null, availableBytes = reserve - 1L))
        assertTrue(hasEnoughCacheSpace(fileSizeBytes = 0L, availableBytes = reserve))
        assertFalse(hasEnoughCacheSpace(fileSizeBytes = 0L, availableBytes = reserve - 1L))
        assertTrue(hasEnoughCacheSpace(fileSizeBytes = -5L, availableBytes = reserve))
    }

    @Test
    fun hasEnoughCacheSpace_knownSizesAndBoundaries() {
        val tenMb = 10L * 1024L * 1024L
        val reserve = 64L * 1024L * 1024L
        assertTrue(hasEnoughCacheSpace(tenMb, tenMb + reserve + 1L, reserve))
        assertTrue(hasEnoughCacheSpace(tenMb, tenMb + reserve, reserve))
        assertFalse(hasEnoughCacheSpace(tenMb, tenMb + reserve - 1L, reserve))
        assertFalse(hasEnoughCacheSpace(tenMb, -1L, reserve))
    }

    @Test
    fun hasEnoughCacheSpace_preventsAdditionOverflow() {
        assertFalse(hasEnoughCacheSpace(Long.MAX_VALUE, Long.MAX_VALUE, DEFAULT_CACHE_FREE_RESERVE_BYTES))
        assertFalse(hasEnoughCacheSpace(Long.MAX_VALUE - 10L, Long.MAX_VALUE, 64L))
        assertTrue(hasEnoughCacheSpace(Long.MAX_VALUE - 64L, Long.MAX_VALUE, 64L))
    }

    // -----------------------------------------------------------------------
    // collectChatGalleryImages
    // -----------------------------------------------------------------------

    @Test
    fun collectChatGalleryImages_ordersChronologicallyAndFiltersBurnMissingAndRecalled() {
        val mLater = makeMessage(
            msgId = "m-later",
            msgType = FfiMessageType.IMAGE,
            content = "later.jpg",
            createdAtMs = 3_000L,
        )
        val mFirst = makeMessage(
            msgId = "m-first",
            msgType = FfiMessageType.IMAGE,
            content = "first.png",
            createdAtMs = 1_000L,
        )
        val mFileImg = makeMessage(
            msgId = "m-file-img",
            msgType = FfiMessageType.FILE,
            content = "diagram.webp",
            createdAtMs = 2_000L,
        )
        val mBurnMeta = makeMessage(
            msgId = "m-burn-meta",
            msgType = FfiMessageType.IMAGE,
            content = "burn1.jpg",
            createdAtMs = 1_500L,
            extraJson = """{"limes_burn":{"ttl_secs":30,"burned":false,"media_mime":"image/jpeg"}}""",
        )
        val mBurnMarker = makeMessage(
            msgId = "m-burn-marker",
            msgType = FfiMessageType.IMAGE,
            content = "burn2.jpg",
            createdAtMs = 1_600L,
            extraJson = """{"limes_burn":{"corrupted":true}}""",
        )
        val mMissingLocal = makeMessage(
            msgId = "m-missing",
            msgType = FfiMessageType.IMAGE,
            content = "gone.png",
            createdAtMs = 2_500L,
        )
        val mRecalled = makeMessage(
            msgId = "m-recalled",
            msgType = FfiMessageType.IMAGE,
            content = "recalled.png",
            status = FfiMessageStatus.RECALLED,
            createdAtMs = 2_700L,
        )
        val mNonImgFile = makeMessage(
            msgId = "m-pdf",
            msgType = FfiMessageType.FILE,
            content = "report.pdf",
            createdAtMs = 2_800L,
        )
        val mFileNotDone = makeMessage(
            msgId = "m-file-pending",
            msgType = FfiMessageType.FILE,
            content = "pending.jpg",
            createdAtMs = 2_900L,
        )

        val transfersByMsgId = mapOf(
            "m-later" to listOf(makeTransfer("t-later", "m-later", "later.jpg", "/cache/later.jpg")),
            "m-first" to listOf(makeTransfer("t-first", "m-first", "first.png", "/cache/first.png")),
            "m-file-img" to listOf(makeTransfer("t-file-img", "m-file-img", "diagram.webp", "/cache/diagram.webp")),
            "m-burn-meta" to listOf(makeTransfer("t-burn1", "m-burn-meta", "burn1.jpg", "/cache/burn1.jpg")),
            "m-burn-marker" to listOf(makeTransfer("t-burn2", "m-burn-marker", "burn2.jpg", "/cache/burn2.jpg")),
            "m-missing" to listOf(makeTransfer("t-missing", "m-missing", "gone.png", "/cache/gone.png")),
            "m-recalled" to listOf(makeTransfer("t-recalled", "m-recalled", "recalled.png", "/cache/recalled.png")),
            "m-pdf" to listOf(makeTransfer("t-pdf", "m-pdf", "report.pdf", "/cache/report.pdf")),
            "m-file-pending" to listOf(
                makeTransfer(
                    "t-pending",
                    "m-file-pending",
                    "pending.jpg",
                    "/cache/pending.jpg",
                    state = FfiTransferState.TRANSFERRING,
                ),
            ),
        )
        val localExists = mapOf(
            "t-later" to true,
            "t-first" to true,
            "t-file-img" to true,
            "t-burn1" to true,
            "t-burn2" to true,
            "t-missing" to false,
            "t-recalled" to true,
            "t-pdf" to true,
            "t-pending" to true,
        )

        val gallery = collectChatGalleryImages(
            messages = listOf(
                mLater,
                mBurnMeta,
                mMissingLocal,
                mFileImg,
                mRecalled,
                mBurnMarker,
                mNonImgFile,
                mFileNotDone,
                mFirst,
            ),
            transfersByMsgId = transfersByMsgId,
            localExistsById = localExists,
        )

        assertEquals(
            listOf(
                GalleryImageItem("/cache/first.png", "first.png"),
                GalleryImageItem("/cache/diagram.webp", "diagram.webp"),
                GalleryImageItem("/cache/later.jpg", "later.jpg"),
            ),
            gallery,
        )
    }
}
