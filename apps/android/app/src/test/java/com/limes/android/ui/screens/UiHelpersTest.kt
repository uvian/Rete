package com.limes.android.ui.screens

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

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
}
