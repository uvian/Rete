package com.limes.android.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class OutgoingCachePruneTest {

    private val hour = 60L * 60L * 1000L
    private val day = 24L * hour
    private val now = 1_000_000_000L

    @Test
    fun protectsActiveAndRecentFilesEvenWhenExpiredOrOverQuota() {
        val entries = listOf(
            CachedFileEntry("/cache/active_old.bin", sizeBytes = 900L, lastModifiedMs = now - 30 * day),
            CachedFileEntry("/cache/recent_big.bin", sizeBytes = 900L, lastModifiedMs = now - 10 * 60_000L),
            CachedFileEntry("/cache/stale_orphan.bin", sizeBytes = 100L, lastModifiedMs = now - 5 * day),
        )
        val toDelete = FileUriHelper.selectOutgoingFilesToPrune(
            entries = entries,
            protectedPaths = setOf("/cache/active_old.bin"),
            nowMs = now,
            maxAgeMs = 3 * day,
            minGraceMs = hour,
            maxTotalBytes = 500L,
        )
        assertEquals(listOf("/cache/stale_orphan.bin"), toDelete)
    }

    @Test
    fun evictsOldestEligibleFilesDownToQuota() {
        val entries = listOf(
            CachedFileEntry("/cache/f1.bin", sizeBytes = 300L, lastModifiedMs = now - 10 * hour),
            CachedFileEntry("/cache/f2.bin", sizeBytes = 300L, lastModifiedMs = now - 8 * hour),
            CachedFileEntry("/cache/f3.bin", sizeBytes = 300L, lastModifiedMs = now - 4 * hour),
            CachedFileEntry("/cache/f4.bin", sizeBytes = 200L, lastModifiedMs = now - 2 * hour),
        )
        val toDelete = FileUriHelper.selectOutgoingFilesToPrune(
            entries = entries,
            protectedPaths = emptySet(),
            nowMs = now,
            maxAgeMs = 3 * day,
            minGraceMs = hour,
            maxTotalBytes = 500L,
        )
        assertTrue(toDelete.contains("/cache/f1.bin"))
        assertTrue(toDelete.contains("/cache/f2.bin"))
        assertFalse(toDelete.contains("/cache/f3.bin"))
        assertFalse(toDelete.contains("/cache/f4.bin"))
        assertEquals(2, toDelete.size)
    }

    @Test
    fun keepsEverythingWhenUnderAgeAndUnderQuota() {
        val entries = listOf(
            CachedFileEntry("/cache/a.bin", sizeBytes = 100L, lastModifiedMs = now - 2 * hour),
            CachedFileEntry("/cache/b.bin", sizeBytes = 150L, lastModifiedMs = now - 5 * hour),
        )
        val toDelete = FileUriHelper.selectOutgoingFilesToPrune(
            entries = entries,
            protectedPaths = emptySet(),
            nowMs = now,
            maxAgeMs = 3 * day,
            minGraceMs = hour,
            maxTotalBytes = 500L,
        )
        assertTrue(toDelete.isEmpty())
    }

    @Test
    fun protectsUnclaimedDoneSendUpToSevenDaysEvenOver24hAndQuota() {
        val transfers = listOf(
            OutgoingTransferSnapshot(
                isSend = true,
                localPath = "/cache/unclaimed_2d.bin",
                state = OutgoingCacheTransferState.DONE,
                hasRemoteCopy = false,
                updatedAtMs = now - 2 * day,
            ),
            OutgoingTransferSnapshot(
                isSend = true,
                localPath = "/cache/unclaimed_8d.bin",
                state = OutgoingCacheTransferState.DONE,
                hasRemoteCopy = false,
                updatedAtMs = now - 8 * day,
            ),
            OutgoingTransferSnapshot(
                isSend = true,
                localPath = "/cache/confirmed_2d.bin",
                state = OutgoingCacheTransferState.DONE,
                hasRemoteCopy = true,
                updatedAtMs = now - 2 * day,
            ),
            OutgoingTransferSnapshot(
                isSend = true,
                localPath = "/cache/failed_10d.bin",
                state = OutgoingCacheTransferState.FAILED,
                hasRemoteCopy = false,
                updatedAtMs = now - 10 * day,
            ),
            OutgoingTransferSnapshot(
                isSend = true,
                localPath = "/cache/canceled_1h.bin",
                state = OutgoingCacheTransferState.CANCELED,
                hasRemoteCopy = false,
                updatedAtMs = now - hour,
            ),
            OutgoingTransferSnapshot(
                isSend = false,
                localPath = "/cache/recv_unclaimed.bin",
                state = OutgoingCacheTransferState.DONE,
                hasRemoteCopy = false,
                updatedAtMs = now - hour,
            ),
        )

        val protectedPaths = FileUriHelper.collectProtectedOutgoingPaths(
            transfers = transfers,
            nowMs = now,
        )
        assertEquals(
            setOf("/cache/unclaimed_2d.bin", "/cache/failed_10d.bin"),
            protectedPaths,
        )

        val entries = listOf(
            CachedFileEntry("/cache/unclaimed_2d.bin", sizeBytes = 900L, lastModifiedMs = now - 2 * day),
            CachedFileEntry("/cache/unclaimed_8d.bin", sizeBytes = 200L, lastModifiedMs = now - 8 * day),
            CachedFileEntry("/cache/confirmed_2d.bin", sizeBytes = 200L, lastModifiedMs = now - 2 * day),
            CachedFileEntry("/cache/failed_10d.bin", sizeBytes = 900L, lastModifiedMs = now - 10 * day),
            CachedFileEntry("/cache/canceled_1h.bin", sizeBytes = 200L, lastModifiedMs = now - 2 * hour),
        )
        val toDelete = FileUriHelper.selectOutgoingFilesToPrune(
            entries = entries,
            protectedPaths = protectedPaths,
            nowMs = now,
            maxAgeMs = FileUriHelper.DEFAULT_OUTGOING_MAX_AGE_MS,
            minGraceMs = FileUriHelper.DEFAULT_OUTGOING_MIN_GRACE_MS,
            maxTotalBytes = 100L,
        )
        assertFalse(toDelete.contains("/cache/unclaimed_2d.bin"))
        assertFalse(toDelete.contains("/cache/failed_10d.bin"))
        assertTrue(toDelete.contains("/cache/unclaimed_8d.bin"))
        assertTrue(toDelete.contains("/cache/confirmed_2d.bin"))
        assertTrue(toDelete.contains("/cache/canceled_1h.bin"))
    }

    @Test
    fun confirmedRemoteCopyFollows24hAndQuotaPolicy() {
        val transfers = listOf(
            OutgoingTransferSnapshot(
                isSend = true,
                localPath = "/cache/confirmed_6h.bin",
                state = OutgoingCacheTransferState.DONE,
                hasRemoteCopy = true,
                updatedAtMs = now - 6 * hour,
            ),
            OutgoingTransferSnapshot(
                isSend = true,
                localPath = "/cache/confirmed_25h.bin",
                state = OutgoingCacheTransferState.DONE,
                hasRemoteCopy = true,
                updatedAtMs = now - 25 * hour,
            ),
        )
        val protectedPaths = FileUriHelper.collectProtectedOutgoingPaths(
            transfers = transfers,
            nowMs = now,
        )
        assertTrue(protectedPaths.isEmpty())

        val entries = listOf(
            CachedFileEntry("/cache/confirmed_6h.bin", sizeBytes = 200L, lastModifiedMs = now - 6 * hour),
            CachedFileEntry("/cache/confirmed_25h.bin", sizeBytes = 200L, lastModifiedMs = now - 25 * hour),
        )
        val expiredOnly = FileUriHelper.selectOutgoingFilesToPrune(
            entries = entries,
            protectedPaths = protectedPaths,
            nowMs = now,
            maxAgeMs = FileUriHelper.DEFAULT_OUTGOING_MAX_AGE_MS,
            minGraceMs = FileUriHelper.DEFAULT_OUTGOING_MIN_GRACE_MS,
            maxTotalBytes = 1_000L,
        )
        assertEquals(listOf("/cache/confirmed_25h.bin"), expiredOnly)

        val overQuota = FileUriHelper.selectOutgoingFilesToPrune(
            entries = entries,
            protectedPaths = protectedPaths,
            nowMs = now,
            maxAgeMs = FileUriHelper.DEFAULT_OUTGOING_MAX_AGE_MS,
            minGraceMs = FileUriHelper.DEFAULT_OUTGOING_MIN_GRACE_MS,
            maxTotalBytes = 100L,
        )
        assertEquals(
            setOf("/cache/confirmed_25h.bin", "/cache/confirmed_6h.bin"),
            overQuota.toSet(),
        )
    }

    @Test
    fun classifyTransferCardRequiresDoneForLocalReady() {
        assertEquals(
            AndroidTransferCardKind.ASK_OFFER,
            classifyAndroidTransferCard(
                isSend = false,
                isDone = false,
                isPendingManual = true,
                localPath = "/recv/existing.bin",
                localExists = true,
                isPrompted = true,
                isDismissed = false,
            ),
        )
        assertEquals(
            AndroidTransferCardKind.ON_DEMAND_SYNC,
            classifyAndroidTransferCard(
                isSend = false,
                isDone = false,
                isPendingManual = true,
                localPath = "/recv/existing.bin",
                localExists = true,
                isPrompted = false,
                isDismissed = true,
            ),
        )
        assertEquals(
            AndroidTransferCardKind.OTHER,
            classifyAndroidTransferCard(
                isSend = true,
                isDone = false,
                isPendingManual = false,
                localPath = "/send/canceled.bin",
                localExists = true,
                isPrompted = false,
                isDismissed = false,
            ),
        )
        assertEquals(
            AndroidTransferCardKind.LOCAL_READY,
            classifyAndroidTransferCard(
                isSend = true,
                isDone = true,
                isPendingManual = false,
                localPath = "/send/done.bin",
                localExists = true,
                isPrompted = false,
                isDismissed = false,
            ),
        )
        assertEquals(
            AndroidTransferCardKind.LOCAL_READY,
            classifyAndroidTransferCard(
                isSend = false,
                isDone = true,
                isPendingManual = false,
                localPath = "/recv/done.bin",
                localExists = true,
                isPrompted = false,
                isDismissed = false,
            ),
        )
        assertEquals(
            AndroidTransferCardKind.REDOWNLOAD,
            classifyAndroidTransferCard(
                isSend = false,
                isDone = true,
                isPendingManual = false,
                localPath = "/recv/deleted.bin",
                localExists = false,
                isPrompted = false,
                isDismissed = false,
            ),
        )
    }
}
