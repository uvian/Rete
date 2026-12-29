package com.limes.android.core

import com.limes.android.MainActivity
import com.limes.android.ffi.FfiMessageType
import com.limes.android.service.ReteForegroundService
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class Session17BurnMessageTest {

    @Test
    fun burnMetaParsesAllStatesAndRejectsInvalidPayloads() {
        assertNull(BurnMeta.parse(null))
        assertNull(BurnMeta.parse(""))
        assertNull(BurnMeta.parse("""{"kind":"poll","title":"hi"}"""))
        assertNull(BurnMeta.parse("""{"limes_burn":{"ttl_secs":2,"burned":false}}"""))
        assertNull(BurnMeta.parse("""{"limes_burn":{"ttl_secs":4000,"burned":false}}"""))
        assertNull(BurnMeta.parse("{malformed"))

        val custom3s = BurnMeta.parse(
            """{"limes_burn":{"ttl_secs":3,"revealed_at_ms":null,"expires_at_ms":null,"burned":false}}""",
        )
        assertNotNull(custom3s)
        assertEquals(3, custom3s!!.ttlSecs)

        val custom45s = BurnMeta.parse(
            """{"limes_burn":{"ttl_secs":45,"revealed_at_ms":null,"expires_at_ms":null,"burned":false}}""",
        )
        assertNotNull(custom45s)
        assertEquals(45, custom45s!!.ttlSecs)

        val unrevealedText = BurnMeta.parse(
            """{"limes_burn":{"ttl_secs":30,"revealed_at_ms":null,"expires_at_ms":null,"burned":false}}""",
        )
        assertNotNull(unrevealedText)
        assertEquals(30, unrevealedText!!.ttlSecs)
        assertNull(unrevealedText.revealedAtMs)
        assertNull(unrevealedText.expiresAtMs)
        assertFalse(unrevealedText.burned)
        assertFalse(unrevealedText.isImage)
        assertNull(unrevealedText.mediaMime)
        assertNull(unrevealedText.mediaSize)

        val revealedImage = BurnMeta.parse(
            """{"limes_burn":{"ttl_secs":60,"revealed_at_ms":1000,"expires_at_ms":61000,"burned":false,"media_mime":"image/jpeg","media_size":12345}}""",
        )
        assertNotNull(revealedImage)
        assertEquals(60, revealedImage!!.ttlSecs)
        assertEquals(1000L, revealedImage.revealedAtMs)
        assertEquals(61000L, revealedImage.expiresAtMs)
        assertTrue(revealedImage.isImage)
        assertEquals("image/jpeg", revealedImage.mediaMime)
        assertEquals(12345L, revealedImage.mediaSize)

        val burned = BurnMeta.parse(
            """{"limes_burn":{"ttl_secs":10,"revealed_at_ms":1000,"expires_at_ms":11000,"burned":true}}""",
        )
        assertNotNull(burned)
        assertTrue(burned!!.burned)
        assertTrue(burned.isEffectivelyBurnedAt(500L))
    }

    @Test
    fun remainingSecondsAndExpirationHandleSubSecondAndBoundaryTicks() {
        val unrevealed = BurnMeta(
            ttlSecs = 30,
            revealedAtMs = null,
            expiresAtMs = null,
            burned = false,
            mediaMime = null,
            mediaSize = null,
        )
        assertFalse(unrevealed.isEffectivelyBurnedAt(999_999L))
        assertEquals(30, unrevealed.remainingSecondsAt(999_999L))

        val active = BurnMeta(
            ttlSecs = 30,
            revealedAtMs = 1_000L,
            expiresAtMs = 31_000L,
            burned = false,
            mediaMime = null,
            mediaSize = null,
        )
        assertFalse(active.isEffectivelyBurnedAt(30_999L))
        assertEquals(30, active.remainingSecondsAt(1_000L))
        assertEquals(30, active.remainingSecondsAt(1_001L))
        assertEquals(1, active.remainingSecondsAt(30_001L))
        assertEquals(1, active.remainingSecondsAt(30_999L))
        assertTrue(active.isEffectivelyBurnedAt(31_000L))
        assertEquals(0, active.remainingSecondsAt(31_000L))
        assertTrue(active.isEffectivelyBurnedAt(40_000L))
        assertEquals(0, active.remainingSecondsAt(40_000L))

        assertEquals(listOf(3, 5, 10, 30, 60, 300), BurnMeta.TTL_OPTIONS_SECONDS)
        assertEquals(3, BurnMeta.TTL_MIN_SECS)
        assertEquals("3秒", BurnMeta.formatTtlLabel(3))
        assertEquals("5秒", BurnMeta.formatTtlLabel(5))
        assertEquals("10秒", BurnMeta.formatTtlLabel(10))
        assertEquals("30秒", BurnMeta.formatTtlLabel(30))
        assertEquals("45秒", BurnMeta.formatTtlLabel(45))
        assertEquals("1分钟", BurnMeta.formatTtlLabel(60))
        assertEquals("1分30秒", BurnMeta.formatTtlLabel(90))
        assertEquals("5分钟", BurnMeta.formatTtlLabel(300))
        assertEquals("60分钟", BurnMeta.formatTtlLabel(3600))

        assertTrue(BurnMeta.canRecallAt(createdAtMs = 10_000L, nowMs = 10_000L))
        assertTrue(BurnMeta.canRecallAt(createdAtMs = 10_000L, nowMs = 130_000L))
        assertFalse(BurnMeta.canRecallAt(createdAtMs = 10_000L, nowMs = 130_001L))
        assertFalse(BurnMeta.canRecallAt(createdAtMs = 10_000L, nowMs = 9_999L))
    }

    @Test
    fun notificationPreviewMasksBurnTextImageAndDestroyedPayloads() {
        val unrevealedJson = """{"limes_burn":{"ttl_secs":30,"revealed_at_ms":null,"expires_at_ms":null,"burned":false}}"""
        val burnedJson = """{"limes_burn":{"ttl_secs":30,"revealed_at_ms":1000,"expires_at_ms":31000,"burned":true}}"""
        val expiredJson = """{"limes_burn":{"ttl_secs":10,"revealed_at_ms":1000,"expires_at_ms":11000,"burned":false}}"""

        assertEquals(
            BurnMeta.TEXT_PLACEHOLDER,
            ReteForegroundService.resolveNotificationPreview(
                msgType = FfiMessageType.TEXT,
                content = "TOP_SECRET_PLAINTEXT",
                extraJson = unrevealedJson,
                nowMs = 5_000L,
            ),
        )
        assertEquals(
            BurnMeta.IMAGE_PLACEHOLDER,
            ReteForegroundService.resolveNotificationPreview(
                msgType = FfiMessageType.IMAGE,
                content = "secret.jpg",
                extraJson = unrevealedJson,
                nowMs = 5_000L,
            ),
        )
        assertEquals(
            BurnMeta.DESTROYED_PLACEHOLDER,
            ReteForegroundService.resolveNotificationPreview(
                msgType = FfiMessageType.TEXT,
                content = "STALE",
                extraJson = burnedJson,
                nowMs = 5_000L,
            ),
        )
        assertEquals(
            BurnMeta.DESTROYED_PLACEHOLDER,
            ReteForegroundService.resolveNotificationPreview(
                msgType = FfiMessageType.IMAGE,
                content = "STALE",
                extraJson = expiredJson,
                nowMs = 20_000L,
            ),
        )
        // Malformed extra_json carrying the burn marker must still never leak plaintext.
        assertEquals(
            BurnMeta.TEXT_PLACEHOLDER,
            ReteForegroundService.resolveNotificationPreview(
                msgType = FfiMessageType.TEXT,
                content = "DO_NOT_LEAK",
                extraJson = """{"limes_burn":{"broken":true}}""",
                nowMs = 5_000L,
            ),
        )
        // Regular non-burn messages behave normally.
        assertEquals(
            "普通文本",
            ReteForegroundService.resolveNotificationPreview(FfiMessageType.TEXT, "普通文本", null),
        )
        assertEquals(
            "[图片]",
            ReteForegroundService.resolveNotificationPreview(FfiMessageType.IMAGE, "a.png", null),
        )
        assertEquals(
            "[文件] doc.pdf",
            ReteForegroundService.resolveNotificationPreview(FfiMessageType.FILE, "doc.pdf", null),
        )
    }

    @Test
    fun compositeSecureFlagActivatesForEitherAppLockOrBurnSession() {
        assertFalse(MainActivity.shouldEnableWindowSecureFlag(appLockEnabled = false, burnSecureActive = false))
        assertTrue(MainActivity.shouldEnableWindowSecureFlag(appLockEnabled = true, burnSecureActive = false))
        assertTrue(MainActivity.shouldEnableWindowSecureFlag(appLockEnabled = false, burnSecureActive = true))
        assertTrue(MainActivity.shouldEnableWindowSecureFlag(appLockEnabled = true, burnSecureActive = true))
    }

    @Test
    fun hasVisibleBurnSecretProtectsSenderUnrevealedAndRevealedButSkipsDestroyedOrReceiverUnrevealed() {
        val unrevealed = """{"limes_burn":{"ttl_secs":30,"revealed_at_ms":null,"expires_at_ms":null,"burned":false}}"""
        val revealed = """{"limes_burn":{"ttl_secs":30,"revealed_at_ms":1000,"expires_at_ms":31000,"burned":false}}"""
        val burned = """{"limes_burn":{"ttl_secs":30,"revealed_at_ms":1000,"expires_at_ms":31000,"burned":true}}"""

        // Sender's own unrevealed message displays plaintext -> MUST activate FLAG_SECURE.
        assertTrue(BurnMeta.hasVisibleBurnSecret(unrevealed, senderUid = "AA", selfUid = "aa", nowMs = 5_000L))
        // Receiver's unrevealed message is masked -> MUST NOT spuriously activate FLAG_SECURE.
        assertFalse(BurnMeta.hasVisibleBurnSecret(unrevealed, senderUid = "bb", selfUid = "aa", nowMs = 5_000L))
        // Revealed and unexpired -> MUST activate for both sender and receiver.
        assertTrue(BurnMeta.hasVisibleBurnSecret(revealed, senderUid = "aa", selfUid = "aa", nowMs = 5_000L))
        assertTrue(BurnMeta.hasVisibleBurnSecret(revealed, senderUid = "bb", selfUid = "aa", nowMs = 5_000L))
        // Expired or burned -> MUST NOT activate.
        assertFalse(BurnMeta.hasVisibleBurnSecret(revealed, senderUid = "aa", selfUid = "aa", nowMs = 31_000L))
        assertFalse(BurnMeta.hasVisibleBurnSecret(revealed, senderUid = "bb", selfUid = "aa", nowMs = 31_000L))
        assertFalse(BurnMeta.hasVisibleBurnSecret(burned, senderUid = "aa", selfUid = "aa", nowMs = 5_000L))
        // Empty selfUid or non-burn / malformed JSON -> MUST NOT activate.
        assertFalse(BurnMeta.hasVisibleBurnSecret(unrevealed, senderUid = "", selfUid = "", nowMs = 5_000L))
        assertFalse(BurnMeta.hasVisibleBurnSecret(null, senderUid = "aa", selfUid = "aa", nowMs = 5_000L))
        assertFalse(BurnMeta.hasVisibleBurnSecret("""{"kind":"poll"}""", senderUid = "aa", selfUid = "aa", nowMs = 5_000L))
    }
}
