package com.limes.android.core

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Serializes and coalesces bursty state refreshes so concurrent UniFFI calls never pile up or
 * overwrite `_uiState` with older snapshots, while preserving immediate execution for terminal
 * events and explicit user actions.
 */
internal class CoalescedRefreshCoordinator(
    private val scope: CoroutineScope,
    private val snapshotDebounceMs: Long = 80L,
    private val conversationsDebounceMs: Long = 60L,
    private val transfersDebounceMs: Long = 150L,
    private val clockMs: () -> Long = { System.nanoTime() / 1_000_000L },
    private val runSnapshot: suspend () -> Unit,
    private val runConversations: suspend () -> Unit,
    private val runTransfers: suspend () -> Unit,
) {
    private val lock = Any()
    private val wake = Channel<Unit>(Channel.CONFLATED)

    private var workerActive = false
    private var snapshotDueMs = NO_DUE
    private var conversationsDueMs = NO_DUE
    private var transfersDueMs = NO_DUE
    private val snapshotWaiters = ArrayList<CompletableDeferred<Unit>>()
    private val conversationsWaiters = ArrayList<CompletableDeferred<Unit>>()
    private val transfersWaiters = ArrayList<CompletableDeferred<Unit>>()

    fun requestSnapshot(immediate: Boolean = false) {
        synchronized(lock) {
            snapshotDueMs = earlierDue(snapshotDueMs, clockMs() + if (immediate) 0L else snapshotDebounceMs)
            ensureWorkerLocked()
        }
        wake.trySend(Unit)
    }

    fun requestConversations(immediate: Boolean = false) {
        synchronized(lock) {
            conversationsDueMs = earlierDue(
                conversationsDueMs,
                clockMs() + if (immediate) 0L else conversationsDebounceMs,
            )
            ensureWorkerLocked()
        }
        wake.trySend(Unit)
    }

    fun requestTransfers(immediate: Boolean = false) {
        synchronized(lock) {
            transfersDueMs = earlierDue(transfersDueMs, clockMs() + if (immediate) 0L else transfersDebounceMs)
            ensureWorkerLocked()
        }
        wake.trySend(Unit)
    }

    suspend fun awaitSnapshotNow() {
        val waiter = CompletableDeferred<Unit>()
        synchronized(lock) {
            snapshotDueMs = earlierDue(snapshotDueMs, clockMs())
            snapshotWaiters.add(waiter)
            ensureWorkerLocked()
        }
        wake.trySend(Unit)
        waiter.await()
    }

    suspend fun awaitConversationsNow() {
        val waiter = CompletableDeferred<Unit>()
        synchronized(lock) {
            conversationsDueMs = earlierDue(conversationsDueMs, clockMs())
            conversationsWaiters.add(waiter)
            ensureWorkerLocked()
        }
        wake.trySend(Unit)
        waiter.await()
    }

    suspend fun awaitTransfersNow() {
        val waiter = CompletableDeferred<Unit>()
        synchronized(lock) {
            transfersDueMs = earlierDue(transfersDueMs, clockMs())
            transfersWaiters.add(waiter)
            ensureWorkerLocked()
        }
        wake.trySend(Unit)
        waiter.await()
    }

    fun reset() {
        val toComplete = synchronized(lock) {
            snapshotDueMs = NO_DUE
            conversationsDueMs = NO_DUE
            transfersDueMs = NO_DUE
            drainAllWaitersLocked()
        }
        toComplete.forEach { it.complete(Unit) }
    }

    private fun ensureWorkerLocked() {
        if (workerActive) return
        workerActive = true
        scope.launch { runLoop() }
    }

    private suspend fun runLoop() {
        while (true) {
            val task = synchronized(lock) {
                val now = clockMs()
                when {
                    snapshotDueMs != NO_DUE && snapshotDueMs <= now -> {
                        snapshotDueMs = NO_DUE
                        val waiters = ArrayList<CompletableDeferred<Unit>>(snapshotWaiters)
                        snapshotWaiters.clear()
                        // A full snapshot also refreshes conversations and transfers.
                        if (conversationsDueMs != NO_DUE && conversationsDueMs <= now) {
                            conversationsDueMs = NO_DUE
                            waiters.addAll(conversationsWaiters)
                            conversationsWaiters.clear()
                        }
                        if (transfersDueMs != NO_DUE && transfersDueMs <= now) {
                            transfersDueMs = NO_DUE
                            waiters.addAll(transfersWaiters)
                            transfersWaiters.clear()
                        }
                        ScheduledTask.Run(TaskKind.SNAPSHOT, waiters)
                    }

                    transfersDueMs != NO_DUE && transfersDueMs <= now -> {
                        transfersDueMs = NO_DUE
                        val waiters = ArrayList<CompletableDeferred<Unit>>(transfersWaiters)
                        transfersWaiters.clear()
                        ScheduledTask.Run(TaskKind.TRANSFERS, waiters)
                    }

                    conversationsDueMs != NO_DUE && conversationsDueMs <= now -> {
                        conversationsDueMs = NO_DUE
                        val waiters = ArrayList<CompletableDeferred<Unit>>(conversationsWaiters)
                        conversationsWaiters.clear()
                        ScheduledTask.Run(TaskKind.CONVERSATIONS, waiters)
                    }

                    else -> {
                        val nextDue = minOf(snapshotDueMs, conversationsDueMs, transfersDueMs)
                        if (nextDue == NO_DUE) {
                            workerActive = false
                            ScheduledTask.Stop
                        } else {
                            ScheduledTask.Wait((nextDue - now).coerceAtLeast(1L))
                        }
                    }
                }
            }

            when (task) {
                ScheduledTask.Stop -> return
                is ScheduledTask.Wait -> withTimeoutOrNull(task.delayMs) { wake.receive() }
                is ScheduledTask.Run -> {
                    try {
                        when (task.kind) {
                            TaskKind.SNAPSHOT -> runSnapshot()
                            TaskKind.CONVERSATIONS -> runConversations()
                            TaskKind.TRANSFERS -> runTransfers()
                        }
                    } finally {
                        task.waiters.forEach { it.complete(Unit) }
                    }
                }
            }
        }
    }

    private fun drainAllWaitersLocked(): List<CompletableDeferred<Unit>> {
        val all = ArrayList<CompletableDeferred<Unit>>(
            snapshotWaiters.size + conversationsWaiters.size + transfersWaiters.size,
        )
        all.addAll(snapshotWaiters)
        all.addAll(conversationsWaiters)
        all.addAll(transfersWaiters)
        snapshotWaiters.clear()
        conversationsWaiters.clear()
        transfersWaiters.clear()
        return all
    }

    private fun earlierDue(existing: Long, candidate: Long): Long =
        if (existing == NO_DUE || candidate < existing) candidate else existing

    private enum class TaskKind {
        SNAPSHOT,
        CONVERSATIONS,
        TRANSFERS,
    }

    private sealed interface ScheduledTask {
        data object Stop : ScheduledTask
        data class Wait(val delayMs: Long) : ScheduledTask
        data class Run(val kind: TaskKind, val waiters: List<CompletableDeferred<Unit>>) : ScheduledTask
    }

    private companion object {
        const val NO_DUE = Long.MAX_VALUE
    }
}
