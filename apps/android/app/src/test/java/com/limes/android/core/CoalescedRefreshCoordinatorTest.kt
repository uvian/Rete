package com.limes.android.core

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.atomic.AtomicInteger

class CoalescedRefreshCoordinatorTest {

    @Test
    fun coalescesBurstSnapshotAndConversationRequestsWithoutOverlap() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        try {
            val snapshotRuns = AtomicInteger(0)
            val convRuns = AtomicInteger(0)
            val activeRuns = AtomicInteger(0)
            val maxConcurrent = AtomicInteger(0)

            val coordinator = CoalescedRefreshCoordinator(
                scope = scope,
                snapshotDebounceMs = 60L,
                conversationsDebounceMs = 40L,
                transfersDebounceMs = 100L,
                runSnapshot = {
                    val cur = activeRuns.incrementAndGet()
                    maxConcurrent.updateAndGet { maxOf(it, cur) }
                    delay(20L)
                    snapshotRuns.incrementAndGet()
                    activeRuns.decrementAndGet()
                },
                runConversations = {
                    val cur = activeRuns.incrementAndGet()
                    maxConcurrent.updateAndGet { maxOf(it, cur) }
                    delay(10L)
                    convRuns.incrementAndGet()
                    activeRuns.decrementAndGet()
                },
                runTransfers = {},
            )

            repeat(20) {
                coordinator.requestSnapshot(immediate = false)
                coordinator.requestConversations(immediate = false)
            }
            delay(250L)

            assertEquals(1, snapshotRuns.get())
            // Conversation refresh either ran before snapshot or was absorbed into the full snapshot.
            assertTrue("Expected convRuns in 0..1, got ${convRuns.get()}", convRuns.get() in 0..1)
            assertEquals(1, maxConcurrent.get())

            // Pure conversation burst must run once without triggering a full snapshot.
            snapshotRuns.set(0)
            convRuns.set(0)
            repeat(20) {
                coordinator.requestConversations(immediate = false)
            }
            delay(150L)
            assertEquals(0, snapshotRuns.get())
            assertEquals(1, convRuns.get())
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun immediateTransferRefreshRunsWithoutWaitingForDebounce() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        try {
            val transferRuns = AtomicInteger(0)
            val coordinator = CoalescedRefreshCoordinator(
                scope = scope,
                snapshotDebounceMs = 500L,
                conversationsDebounceMs = 500L,
                transfersDebounceMs = 500L,
                runSnapshot = {},
                runConversations = {},
                runTransfers = { transferRuns.incrementAndGet() },
            )

            val startNs = System.nanoTime()
            coordinator.awaitTransfersNow()
            val elapsedMs = (System.nanoTime() - startNs) / 1_000_000L

            assertEquals(1, transferRuns.get())
            assertTrue("Expected immediate execution, took ${elapsedMs}ms", elapsedMs < 250L)
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun awaitSnapshotNowWaitsForFreshPassAfterInFlightSnapshot() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        try {
            val runs = AtomicInteger(0)
            val coordinator = CoalescedRefreshCoordinator(
                scope = scope,
                snapshotDebounceMs = 10L,
                conversationsDebounceMs = 10L,
                transfersDebounceMs = 10L,
                runSnapshot = {
                    delay(40L)
                    runs.incrementAndGet()
                },
                runConversations = {},
                runTransfers = {},
            )

            coordinator.requestSnapshot(immediate = true)
            delay(15L) // First snapshot is now in flight.
            coordinator.awaitSnapshotNow()
            assertEquals(2, runs.get())
        } finally {
            scope.cancel()
        }
    }
}
