package com.limes.android.ui.screens

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.time.ZoneOffset

class UiHelpersTest {

    @Test
    fun parseManualPeerEndpoint_acceptsValidIpv4AndIpv6() {
        val withPort = parseManualPeerEndpoint("192.168.1.50:47682").getOrThrow()
        assertEquals("192.168.1.50", withPort.first)
        assertEquals(47682.toUShort(), withPort.second)

        val defaultPort = parseManualPeerEndpoint("10.0.0.8").getOrThrow()
        assertEquals("10.0.0.8", defaultPort.first)
        assertEquals(DEFAULT_PEER_PORT.toUShort(), defaultPort.second)

        val ipv6 = parseManualPeerEndpoint("[fe80::1]:50000").getOrThrow()
        assertEquals("fe80::1", ipv6.first)
        assertEquals(50000.toUShort(), ipv6.second)

        val ipv6Default = parseManualPeerEndpoint("[::1]").getOrThrow()
        assertEquals("::1", ipv6Default.first)
        assertEquals(DEFAULT_PEER_PORT.toUShort(), ipv6Default.second)
    }

    @Test
    fun parseManualPeerEndpoint_rejectsMalformedEndpoints() {
        val invalid = listOf(
            "",
            "   ",
            "abc:47682",
            "999.1.1.1:47682",
            "192.168.01.5:47682",
            "192.168.1:47682",
            "192.168.1.5:0",
            "192.168.1.5:65536",
            "192.168.1.5:port",
            "[fe80::1",
            "[not-ipv6]:47682",
            "192.168.1.5:123:456",
        )
        for (raw in invalid) {
            assertTrue("Should reject '$raw'", parseManualPeerEndpoint(raw).isFailure)
        }
    }

    @Test
    fun transferSpeedEstimator_computesSmoothedRateWithoutSpikes() {
        val est = TransferSpeedEstimator(minSampleWindowMs = 250L, staleAfterMs = 4_000L)

        // First sample establishes baseline without spiking.
        assertNull(est.record("t1", 1024 * 1024L, isActive = true, nowMs = 1_000L))
        // Too-short interval keeps previous null.
        assertNull(est.record("t1", 2 * 1024 * 1024L, isActive = true, nowMs = 1_100L))

        // 1 second elapsed, +2 MB -> ~2 MB/s.
        val rate1 = est.record("t1", 3 * 1024 * 1024L, isActive = true, nowMs = 2_000L)
        assertNotNull(rate1)
        assertEquals(2.0 * 1024 * 1024, rate1!!, 1024.0)

        // Next 1 second elapsed, +4 MB -> EMA = 0.65 * 2MB + 0.35 * 4MB = 2.7 MB/s.
        val rate2 = est.record("t1", 7 * 1024 * 1024L, isActive = true, nowMs = 3_000L)
        assertNotNull(rate2)
        assertEquals(2.7 * 1024 * 1024, rate2!!, 1024.0)

        // Backward byte jump resets baseline instead of returning negative speed.
        assertNull(est.record("t1", 512L, isActive = true, nowMs = 4_000L))

        // Stale window clears speed.
        val rate3 = est.record("t1", 1024L, isActive = true, nowMs = 4_500L)
        assertNotNull(rate3)
        assertNull(est.record("t1", 1024L, isActive = true, nowMs = 9_500L))

        // Becoming inactive drops sample immediately.
        assertNull(est.record("t1", 2048L, isActive = false, nowMs = 10_000L))
        assertNull(formatTransferSpeed(null))
        assertEquals("2.0 MB/s", formatTransferSpeed(2.0 * 1024 * 1024))
    }

    @Test
    fun formatDraftPreviewText_normalizesWhitespaceAndReplyOnly() {
        assertNull(formatDraftPreviewText("", null))
        assertNull(formatDraftPreviewText("   \n\t ", "   "))
        assertEquals(
            "下午三点开会 记得带图",
            formatDraftPreviewText("  下午三点开会\n\t记得带图  ", null),
        )
        assertEquals("[引用回复]", formatDraftPreviewText("   ", "msg_123"))
        assertEquals("收到", formatDraftPreviewText("收到", "msg_123"))
    }

    @Test
    fun calendarHelpers_computeMondayFirstGridAndMonthShifts() {
        // 2026-05-01 is Friday -> leading blanks = 4 (Mon..Thu), 31 days -> 35 cells (5 rows).
        val may = buildCalendarMonthGrid(2026, 5)
        assertEquals(2026, may.year)
        assertEquals(5, may.month)
        assertEquals(4, may.leadingBlanks)
        assertEquals(31, may.daysInMonth)
        assertEquals(35, may.totalCells)

        // 2024 is leap year: February has 29 days.
        assertEquals(29, buildCalendarMonthGrid(2024, 2).daysInMonth)
        assertEquals(28, buildCalendarMonthGrid(2026, 2).daysInMonth)

        assertEquals(2025 to 12, shiftYearMonth(2026, 1, -1))
        assertEquals(2027 to 1, shiftYearMonth(2026, 12, 1))

        val (startMs, endMs) = dayRangeEpochMs(2026, 5, 10, ZoneOffset.ofHours(8))
        assertEquals(86_400_000L, endMs - startMs)
        assertEquals(480, localTzOffsetMinutes(ZoneOffset.ofHours(8)))
    }

    @Test
    fun matchesTransferSearch_filtersByNameOrRelPathCaseInsensitively() {
        assertTrue(matchesTransferSearch("Report.PDF", "", ""))
        assertTrue(matchesTransferSearch("Report.PDF", "", "  pdf "))
        assertTrue(matchesTransferSearch("main.kt", "src/ui/Main.kt", "ui/main"))
        assertFalse(matchesTransferSearch("Report.PDF", "docs/2026", "video"))
    }
}
