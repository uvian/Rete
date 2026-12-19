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
}
