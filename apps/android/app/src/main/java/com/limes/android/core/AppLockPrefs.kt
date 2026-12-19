package com.limes.android.core

import android.content.Context
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators

enum class BiometricAvailability {
    Available,
    NoneEnrolled,
    Unavailable,
}

/**
 * Local UI preferences for Android App Lock.
 *
 * Strictly stores non-secret local preferences only (never plaintext PIN or recovery codes).
 * The authoritative PIN lock and Argon2id verification always live inside `lm-core`.
 */
object AppLockPrefs {
    private const val PREFS_NAME = "rete_app_lock_prefs"
    private const val KEY_BIOMETRIC_ENABLED = "biometric_enabled"
    private const val KEY_TIMEOUT_SECONDS = "lock_timeout_seconds"
    private const val KEY_LAST_BACKGROUND_MS = "last_background_at_ms"
    private const val KEY_CACHED_LOCK_ENABLED = "cached_lock_enabled"

    const val DEFAULT_TIMEOUT_SECONDS = 300 // 5 minutes

    val TIMEOUT_OPTIONS: List<Pair<Int, String>> = listOf(
        0 to "立即",
        60 to "1 分钟",
        300 to "5 分钟",
        900 to "15 分钟",
    )

    private fun prefs(context: Context) =
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    fun isBiometricEnabled(context: Context): Boolean =
        prefs(context).getBoolean(KEY_BIOMETRIC_ENABLED, false)

    fun setBiometricEnabled(context: Context, enabled: Boolean) {
        prefs(context).edit().putBoolean(KEY_BIOMETRIC_ENABLED, enabled).apply()
    }

    fun getLockTimeoutSeconds(context: Context): Int =
        prefs(context).getInt(KEY_TIMEOUT_SECONDS, DEFAULT_TIMEOUT_SECONDS)

    fun setLockTimeoutSeconds(context: Context, seconds: Int) {
        prefs(context).edit().putInt(KEY_TIMEOUT_SECONDS, seconds.coerceAtLeast(0)).apply()
    }

    fun getLastBackgroundAtMs(context: Context): Long =
        prefs(context).getLong(KEY_LAST_BACKGROUND_MS, 0L)

    fun setLastBackgroundAtMs(context: Context, timestampMs: Long) {
        prefs(context).edit().putLong(KEY_LAST_BACKGROUND_MS, timestampMs).apply()
    }

    fun isCachedLockEnabled(context: Context): Boolean =
        prefs(context).getBoolean(KEY_CACHED_LOCK_ENABLED, false)

    fun setCachedLockEnabled(context: Context, enabled: Boolean) {
        prefs(context).edit().putBoolean(KEY_CACHED_LOCK_ENABLED, enabled).apply()
    }

    fun timeoutLabel(seconds: Int): String =
        TIMEOUT_OPTIONS.firstOrNull { it.first == seconds }?.second ?: "${seconds / 60} 分钟"

    /**
     * Pure lock-timeout policy. A backward wall-clock jump ([nowMs] < [lastBackgroundAtMs]) locks
     * immediately to prevent bypassing timeout via manual clock changes.
     */
    internal fun shouldLockAfterBackground(
        lastBackgroundAtMs: Long,
        nowMs: Long,
        timeoutSeconds: Int,
    ): Boolean {
        if (lastBackgroundAtMs <= 0L) return false
        if (nowMs < lastBackgroundAtMs) return true
        val timeoutMs = timeoutSeconds.coerceAtLeast(0).toLong() * 1000L
        return (nowMs - lastBackgroundAtMs) >= timeoutMs
    }

    fun checkBiometricAvailability(context: Context): BiometricAvailability {
        val manager = BiometricManager.from(context.applicationContext)
        val result = manager.canAuthenticate(
            Authenticators.BIOMETRIC_STRONG or Authenticators.BIOMETRIC_WEAK,
        )
        return when (result) {
            BiometricManager.BIOMETRIC_SUCCESS -> BiometricAvailability.Available
            BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED -> BiometricAvailability.NoneEnrolled
            else -> BiometricAvailability.Unavailable
        }
    }
}
