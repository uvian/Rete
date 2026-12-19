package com.limes.android.core

import com.limes.android.service.ReteForegroundService
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class AppLockAndNotificationPolicyTest {

    @Test
    fun shouldLockAfterBackgroundHandlesBoundariesAndClockRollback() {
        assertFalse(AppLockPrefs.shouldLockAfterBackground(0L, 10_000L, 0))
        assertTrue(AppLockPrefs.shouldLockAfterBackground(10_000L, 10_000L, 0))
        assertFalse(AppLockPrefs.shouldLockAfterBackground(10_000L, 69_999L, 60))
        assertTrue(AppLockPrefs.shouldLockAfterBackground(10_000L, 70_000L, 60))
        // Backward wall-clock jump must lock immediately.
        assertTrue(AppLockPrefs.shouldLockAfterBackground(10_000L, 9_500L, 300))
    }

    @Test
    fun notificationRedactionProtectsLockedAppAndLockedDevice() {
        assertTrue(ReteForegroundService.shouldRedactNotification(isAppLocked = true, appLockEnabled = true, isDeviceLocked = false))
        assertTrue(ReteForegroundService.shouldRedactNotification(isAppLocked = true, appLockEnabled = true, isDeviceLocked = true))
        assertTrue(ReteForegroundService.shouldRedactNotification(isAppLocked = false, appLockEnabled = true, isDeviceLocked = true))
        assertFalse(ReteForegroundService.shouldRedactNotification(isAppLocked = false, appLockEnabled = true, isDeviceLocked = false))
        assertFalse(ReteForegroundService.shouldRedactNotification(isAppLocked = false, appLockEnabled = false, isDeviceLocked = true))
    }

    @Test
    fun notificationRequestCodesAndTagsAreDeterministicAndIsolated() {
        val codeA1 = ReteForegroundService.stableRequestCodeForConv("dm:alice")
        val codeA2 = ReteForegroundService.stableRequestCodeForConv("dm:alice")
        val codeB = ReteForegroundService.stableRequestCodeForConv("dm:bob")
        assertEquals(codeA1, codeA2)
        assertTrue(codeA1 >= 10_000)
        assertTrue(codeB >= 10_000)
        assertNotEquals(codeA1, codeB)
        assertNotEquals(
            ReteForegroundService.messageNotificationTag("dm:alice"),
            ReteForegroundService.nudgeNotificationTag("dm:alice"),
        )
    }
}
