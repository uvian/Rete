package com.limes.android.core

import com.limes.android.ffi.FfiMessage
import com.limes.android.ffi.FfiMessageStatus
import com.limes.android.ffi.FfiMessageType
import com.limes.android.service.ReteForegroundService
import com.limes.android.ui.screens.UnreadMentionTarget
import com.limes.android.ui.screens.buildChatRoute
import com.limes.android.ui.screens.encodeRouteComponent
import com.limes.android.ui.screens.findUnreadMentionTarget
import com.limes.android.ui.screens.mergeOlderMessages
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class Session18MentionsAndPagingTest {

    private val selfUid = "11".repeat(32)
    private val peerA = "aa".repeat(32)
    private val peerB = "bb".repeat(32)
    private val zeroUid = "00".repeat(32)

    private fun makeMsg(
        id: String,
        senderUid: String = peerA,
        msgType: FfiMessageType = FfiMessageType.TEXT,
        content: String = "msg-$id",
        status: FfiMessageStatus = FfiMessageStatus.DELIVERED,
        createdAtMs: Long = 1_000L,
        extraJson: String? = null,
    ): FfiMessage = FfiMessage(
        msgId = id,
        convId = "grp:g1",
        senderUid = senderUid,
        senderDid = "cc".repeat(32),
        msgType = msgType,
        content = content,
        replyToId = null,
        status = status,
        createdAtMs = createdAtMs,
        extraJson = extraJson,
    )

    @Test
    fun mentionsMetaParsesAndEvaluatesMentionKindCorrectly() {
        assertNull(MentionsMeta.parse(null))
        assertNull(MentionsMeta.parse(""))
        assertNull(MentionsMeta.parse("{not-json"))
        assertNull(MentionsMeta.parse("""{"kind":"poll","title":"hi"}"""))
        assertNull(MentionsMeta.parse("""{"limes_mentions":{"user_ids":["bad","$zeroUid"],"all":false}}"""))

        val parsed = MentionsMeta.parse(
            """{"limes_mentions":{"user_ids":["${selfUid.uppercase()}","$selfUid","$peerA","$zeroUid","short"],"all":true}}""",
        )
        assertNotNull(parsed)
        assertEquals(listOf(selfUid, peerA), parsed!!.userIds)
        assertTrue(parsed.all)

        // Direct @me takes precedence over @all.
        val meAndAll = """{"limes_mentions":{"user_ids":["$selfUid"],"all":true}}"""
        assertEquals("me", MentionsMeta.mentionKindFor(meAndAll, selfUid, peerA))
        // Self-sent message ALWAYS returns null.
        assertNull(MentionsMeta.mentionKindFor(meAndAll, selfUid, selfUid))
        assertNull(MentionsMeta.mentionKindFor(meAndAll, selfUid, selfUid.uppercase()))
        // @all only -> "all".
        val onlyAll = """{"limes_mentions":{"user_ids":["$peerB"],"all":true}}"""
        assertEquals("all", MentionsMeta.mentionKindFor(onlyAll, selfUid, peerA))
        // Mentioning only another peer -> null.
        val onlyOther = """{"limes_mentions":{"user_ids":["$peerB"],"all":false}}"""
        assertNull(MentionsMeta.mentionKindFor(onlyOther, selfUid, peerA))
        // Coexists with collab card fields.
        val cardWithMention = """{"kind":"poll","title":"午饭","limes_mentions":{"user_ids":["$selfUid"],"all":false}}"""
        assertEquals("me", MentionsMeta.mentionKindFor(cardWithMention, selfUid, peerA))
    }

    @Test
    fun mentionTriggerInsertionAndStalePruningHandleEdgeCases() {
        // Trigger at start, after whitespace, after CJK punctuation.
        assertEquals(MentionTrigger(0, 1, ""), MentionHelper.detectMentionTrigger("@"))
        assertEquals(MentionTrigger(0, 3, "林工"), MentionHelper.detectMentionTrigger("@林工"))
        assertEquals(MentionTrigger(3, 5, "a"), MentionHelper.detectMentionTrigger("你好 @a"))
        assertEquals(MentionTrigger(3, 6, "张三"), MentionHelper.detectMentionTrigger("通知：@张三"))
        // Cursor in middle of string.
        assertEquals(MentionTrigger(3, 5, "陈"), MentionHelper.detectMentionTrigger("请问 @陈 确认下", cursorIndex = 5))
        // Reject email addresses and after whitespace.
        assertNull(MentionHelper.detectMentionTrigger("a@b.com"))
        assertNull(MentionHelper.detectMentionTrigger("user_1@co"))
        assertNull(MentionHelper.detectMentionTrigger("@所有人 "))
        assertNull(MentionHelper.detectMentionTrigger("hello world"))

        // Apply @所有人 and member selection.
        val allSel = MentionHelper.applyMentionSelection(
            text = "请 @a",
            trigger = MentionTrigger(2, 4, "a"),
            candidate = MentionCandidate(userId = "", displayName = "所有人", isAll = true),
            currentMentionedUids = emptySet(),
            currentMentionAll = false,
        )
        assertEquals("请 @所有人 ", allSel.text)
        assertEquals(7, allSel.cursorIndex)
        assertTrue(allSel.mentionAll)
        assertTrue(allSel.mentionedUids.isEmpty())

        val peerSel = MentionHelper.applyMentionSelection(
            text = allSel.text + "@林",
            trigger = MentionTrigger(allSel.text.length, allSel.text.length + 2, "林"),
            candidate = MentionCandidate(userId = peerA, displayName = "林工"),
            currentMentionedUids = allSel.mentionedUids,
            currentMentionAll = allSel.mentionAll,
        )
        assertEquals("请 @所有人 @林工 ", peerSel.text)
        assertTrue(peerSel.mentionAll)
        assertEquals(setOf(peerA), peerSel.mentionedUids)

        // Avatar long-press insertion adds leading space only when needed.
        val avatarSel = MentionHelper.insertAvatarMention(
            text = "看下",
            cursorIndex = 2,
            userId = peerB,
            displayName = "陈思雨",
            currentMentionedUids = setOf(peerA),
            currentMentionAll = false,
        )
        assertEquals("看下 @陈思雨 ", avatarSel.text)
        assertEquals(setOf(peerA, peerB), avatarSel.mentionedUids)

        // Stale mention pruning removes manually deleted @所有人 / @昵称 and avoids prefix collisions.
        val nameMap = mapOf(peerA to "张三", peerB to "张三丰")
        val pruned = MentionHelper.filterActiveMentions(
            text = "请 @张三丰 看一下",
            mentionedUids = setOf(peerA, peerB),
            mentionAll = true,
            nameByUid = nameMap,
        )
        assertFalse(pruned.mentionAll)
        assertEquals(listOf(peerB), pruned.userIds)

        val kept = MentionHelper.filterActiveMentions(
            text = "@所有人 @张三，请核对",
            mentionedUids = setOf(peerA, peerB),
            mentionAll = true,
            nameByUid = nameMap,
        )
        assertTrue(kept.mentionAll)
        assertEquals(listOf(peerA), kept.userIds)
    }

    @Test
    fun mentionHighlightRangesSkipDirectChatAndEmailAddresses() {
        val text = "邮箱 a@b.com，@所有人 和 @张三丰 请通知@张三"
        // Direct chat never highlights.
        assertTrue(
            MentionHelper.findMentionHighlightRanges(
                text = text,
                isGroup = false,
                mentionsMeta = MentionsMeta(listOf(peerA), all = true),
                memberDisplayNames = listOf("b", "张三", "张三丰"),
            ).isEmpty(),
        )
        // Group chat without MentionsMeta highlights start/space-preceded @所有人 and member names only.
        val noMeta = MentionHelper.findMentionHighlightRanges(
            text = "@所有人 邮件 a@b.com 麻烦@张三 和 @张三丰",
            isGroup = true,
            mentionsMeta = null,
            memberDisplayNames = listOf("b", "张三", "张三丰"),
        ).map { "@所有人 邮件 a@b.com 麻烦@张三 和 @张三丰".substring(it) }
        assertEquals(listOf("@所有人", "@张三丰"), noMeta)

        // Group chat WITH MentionsMeta also highlights punctuation/CJK-preceded mentions while still skipping emails.
        val withMeta = MentionHelper.findMentionHighlightRanges(
            text = text,
            isGroup = true,
            mentionsMeta = MentionsMeta(listOf(peerA, peerB), all = true),
            memberDisplayNames = listOf("b", "张三", "张三丰"),
        ).map { text.substring(it) }
        assertEquals(listOf("@所有人", "@张三丰", "@张三"), withMeta)
    }

    @Test
    fun smartNotificationPolicyAndPreviewCoverSuppressionBypassRedactionAndCards() {
        // Active foreground conversation suppresses notification when unlocked.
        assertFalse(
            ReteForegroundService.shouldPostMessageNotification(
                isAppInForeground = true,
                activeChatConvId = "grp:g1",
                targetConvId = "grp:g1",
                isMutedConv = false,
                mentionKind = "me",
                isAppLocked = false,
                isDeviceLocked = false,
            ),
        )
        // If app lock or device lock is active, do NOT suppress.
        assertTrue(
            ReteForegroundService.shouldPostMessageNotification(
                isAppInForeground = true,
                activeChatConvId = "grp:g1",
                targetConvId = "grp:g1",
                isMutedConv = false,
                mentionKind = null,
                isAppLocked = true,
                isDeviceLocked = false,
            ),
        )
        assertTrue(
            ReteForegroundService.shouldPostMessageNotification(
                isAppInForeground = true,
                activeChatConvId = "grp:g1",
                targetConvId = "grp:g1",
                isMutedConv = false,
                mentionKind = null,
                isAppLocked = false,
                isDeviceLocked = true,
            ),
        )
        // Different conversation or background posts normally.
        assertTrue(
            ReteForegroundService.shouldPostMessageNotification(
                isAppInForeground = true,
                activeChatConvId = "dm:other",
                targetConvId = "grp:g1",
                isMutedConv = false,
                mentionKind = null,
                isAppLocked = false,
                isDeviceLocked = false,
            ),
        )
        // Muted conversation suppresses normal messages, allows @me / @all breakthrough.
        assertFalse(
            ReteForegroundService.shouldPostMessageNotification(
                isAppInForeground = false,
                activeChatConvId = null,
                targetConvId = "grp:g1",
                isMutedConv = true,
                mentionKind = null,
                isAppLocked = false,
                isDeviceLocked = false,
            ),
        )
        assertTrue(
            ReteForegroundService.shouldPostMessageNotification(
                isAppInForeground = false,
                activeChatConvId = null,
                targetConvId = "grp:g1",
                isMutedConv = true,
                mentionKind = "me",
                isAppLocked = false,
                isDeviceLocked = false,
            ),
        )
        assertTrue(
            ReteForegroundService.shouldPostMessageNotification(
                isAppInForeground = false,
                activeChatConvId = null,
                targetConvId = "grp:g1",
                isMutedConv = true,
                mentionKind = "all",
                isAppLocked = false,
                isDeviceLocked = false,
            ),
        )

        // Lock-screen / app-lock redaction baseline remains intact.
        assertTrue(
            ReteForegroundService.shouldRedactNotification(
                isAppLocked = true,
                appLockEnabled = true,
                isDeviceLocked = false,
            ),
        )
        assertTrue(
            ReteForegroundService.shouldRedactNotification(
                isAppLocked = false,
                appLockEnabled = true,
                isDeviceLocked = true,
            ),
        )

        // Collab cards + mention prefixes + burn placeholders.
        assertEquals(
            "[有人@我] 晚上评审",
            ReteForegroundService.resolveNotificationPreview(
                msgType = FfiMessageType.TEXT,
                content = "晚上评审",
                extraJson = null,
                mentionKind = "me",
            ),
        )
        assertEquals(
            "[@所有人] [收到通知] 放假安排",
            ReteForegroundService.resolveNotificationPreview(
                msgType = FfiMessageType.TEXT,
                content = "详情",
                extraJson = """{"kind":"ack_notice","title":"放假安排","limes_mentions":{"all":true}}""",
                mentionKind = "all",
            ),
        )
        assertEquals(
            "[投票] 周五聚餐",
            ReteForegroundService.resolveNotificationPreview(
                msgType = FfiMessageType.TEXT,
                content = "",
                extraJson = """{"kind":"poll","mode":"single","title":"周五聚餐"}""",
            ),
        )
        assertEquals(
            "[投票] 团建地点",
            ReteForegroundService.resolveNotificationPreview(
                msgType = FfiMessageType.TEXT,
                content = "",
                extraJson = """{"kind":"poll","mode":"multi","title":"团建地点"}""",
            ),
        )
        assertEquals(
            "[接龙] 值班表",
            ReteForegroundService.resolveNotificationPreview(
                msgType = FfiMessageType.TEXT,
                content = "",
                extraJson = """{"kind":"poll","mode":"jielong","title":"值班表"}""",
            ),
        )
        assertEquals(
            "[抓阄] 汇报顺序",
            ReteForegroundService.resolveNotificationPreview(
                msgType = FfiMessageType.TEXT,
                content = "",
                extraJson = """{"kind":"raffle","mode":"signup","title":"汇报顺序"}""",
            ),
        )
        assertEquals(
            "[表情]",
            ReteForegroundService.resolveNotificationPreview(
                msgType = FfiMessageType.TEXT,
                content = "",
                extraJson = """{"kind":"sticker","hash":"abcd"}""",
            ),
        )
        assertEquals(
            BurnMeta.TEXT_PLACEHOLDER,
            ReteForegroundService.resolveNotificationPreview(
                msgType = FfiMessageType.TEXT,
                content = "SECRET",
                extraJson = """{"limes_burn":{"ttl_secs":30,"burned":false}}""",
                mentionKind = "me",
            ),
        )
    }

    @Test
    fun mergeOlderMessagesDeduplicatesAndTracksHasMore() {
        val m1 = makeMsg("m1", createdAtMs = 100L)
        val m2 = makeMsg("m2", createdAtMs = 200L)
        val m3 = makeMsg("m3", createdAtMs = 300L)
        val m4 = makeMsg("m4", createdAtMs = 400L)

        val partial = mergeOlderMessages(
            existing = listOf(m3, m4),
            olderPage = listOf(m1, m2, m3),
            requestedPageSize = 3,
        )
        assertEquals(listOf("m1", "m2", "m3", "m4"), partial.merged.map { it.msgId })
        assertEquals(2, partial.addedCount)
        assertTrue(partial.hasMoreOlder)

        val shortPage = mergeOlderMessages(
            existing = listOf(m3, m4),
            olderPage = listOf(m2),
            requestedPageSize = 50,
        )
        assertEquals(listOf("m2", "m3", "m4"), shortPage.merged.map { it.msgId })
        assertEquals(1, shortPage.addedCount)
        assertFalse(shortPage.hasMoreOlder)

        val allDup = mergeOlderMessages(
            existing = listOf(m3, m4),
            olderPage = listOf(m3, m4),
            requestedPageSize = 2,
        )
        assertEquals(0, allDup.addedCount)
        assertFalse(allDup.hasMoreOlder)

        val empty = mergeOlderMessages(
            existing = listOf(m3),
            olderPage = emptyList(),
            requestedPageSize = 50,
        )
        assertEquals(0, empty.addedCount)
        assertFalse(empty.hasMoreOlder)
    }

    @Test
    fun findUnreadMentionTargetPrioritizesMeAndSkipsInvalidRows() {
        val meExtra = """{"limes_mentions":{"user_ids":["$selfUid"],"all":false}}"""
        val allExtra = """{"limes_mentions":{"user_ids":[],"all":true}}"""
        val list = listOf(
            makeMsg("m_me", senderUid = peerA, extraJson = meExtra, createdAtMs = 1L),
            makeMsg("m_all", senderUid = peerB, extraJson = allExtra, createdAtMs = 2L),
            makeMsg("m_plain", senderUid = peerA, extraJson = null, createdAtMs = 3L),
            makeMsg("m_self", senderUid = selfUid, extraJson = meExtra, createdAtMs = 4L),
            makeMsg("m_recalled", senderUid = peerA, status = FfiMessageStatus.RECALLED, extraJson = meExtra, createdAtMs = 5L),
            makeMsg("m_sys", senderUid = peerB, msgType = FfiMessageType.SYSTEM, extraJson = meExtra, createdAtMs = 6L),
        )
        assertNull(findUnreadMentionTarget(list, 0L, selfUid))
        assertNull(findUnreadMentionTarget(list, 1L, selfUid))
        assertEquals(UnreadMentionTarget("m_all", "all"), findUnreadMentionTarget(list, 2L, selfUid))
        assertEquals(UnreadMentionTarget("m_me", "me"), findUnreadMentionTarget(list, 3L, selfUid))
    }

    @Test
    fun buildChatRouteUsesRfc3986EncodingAndOptionalAnchorParams() {
        assertEquals("A%20B%2BC%25100", encodeRouteComponent("A B+C%100"))
        assertEquals(
            "chat/grp%3Ag1?title=%E7%BE%A4%E8%81%8A%20A%2BB",
            buildChatRoute("grp:g1", "群聊 A+B"),
        )
        assertEquals(
            "chat/dm%3Aabc?title=Alice&anchorMsgId=01JMSG%2B1&anchorTsMs=1700000000000",
            buildChatRoute("dm:abc", "Alice", anchorMsgId = "01JMSG+1", anchorTsMs = 1700000000000L),
        )
    }
}
