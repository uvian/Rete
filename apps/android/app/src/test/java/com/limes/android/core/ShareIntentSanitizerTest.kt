package com.limes.android.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ShareIntentSanitizerTest {

    @Test
    fun blocksPrivateAndPseudoFilesystemFileUris() {
        val privateDirs = listOf("/storage/emulated/0/Android/data/com.limes.android")
        assertFalse(ShareIntentSanitizer.isAllowedShareUri("file", null, "/data/data/com.limes.android/files/rete_data/db.sqlite", privateDirs))
        assertFalse(ShareIntentSanitizer.isAllowedShareUri("file", null, "/data/user/0/com.limes.android/shared_prefs/a.xml", privateDirs))
        assertFalse(ShareIntentSanitizer.isAllowedShareUri("file", null, "/data/user_de/0/com.limes.android/files/x", privateDirs))
        assertFalse(ShareIntentSanitizer.isAllowedShareUri("file", null, "/sdcard/../data/data/com.limes.android/files/key", privateDirs))
        assertFalse(ShareIntentSanitizer.isAllowedShareUri("file", null, "/proc/self/environ", privateDirs))
        assertFalse(ShareIntentSanitizer.isAllowedShareUri("file", null, "/sys/class/net", privateDirs))
        assertFalse(ShareIntentSanitizer.isAllowedShareUri("file", null, "/dev/zero", privateDirs))
        assertFalse(
            ShareIntentSanitizer.isAllowedShareUri(
                "file",
                null,
                "/storage/emulated/0/Android/data/com.limes.android/files/secret.bin",
                privateDirs,
            ),
        )
        assertFalse(ShareIntentSanitizer.isAllowedShareUri("file", null, "/sdcard/bad\u0000name.txt", privateDirs))
    }

    @Test
    fun allowsValidContentAndSafeExternalFileUrisAndRejectsOtherSchemes() {
        assertTrue(ShareIntentSanitizer.isAllowedShareUri("content", "com.android.providers.media.documents", "/document/image:42"))
        assertTrue(ShareIntentSanitizer.isAllowedShareUri("CONTENT", "com.limes.android.fileprovider", "/rete_data/files/a.pdf"))
        assertTrue(ShareIntentSanitizer.isAllowedShareUri("file", null, "/storage/emulated/0/Download/report.pdf"))

        assertFalse(ShareIntentSanitizer.isAllowedShareUri("content", "", "/doc/1"))
        assertFalse(ShareIntentSanitizer.isAllowedShareUri("content", null, "/doc/1"))
        assertFalse(ShareIntentSanitizer.isAllowedShareUri("javascript", null, "alert(1)"))
        assertFalse(ShareIntentSanitizer.isAllowedShareUri("https", "example.com", "/file.pdf"))
        assertFalse(ShareIntentSanitizer.isAllowedShareUri("data", null, "text/plain,hi"))
        assertFalse(ShareIntentSanitizer.isAllowedShareUri(null, "host", "/path"))
    }

    @Test
    fun deduplicatesPreservesOrderFiltersDisallowedAndCapsCount() {
        val candidates = listOf(
            "content://a/1",
            "content://b/2",
            "content://a/1",
            "file:///data/data/com.limes.android/db",
            "content://c/3",
            "https://evil.example/x",
            "content://b/2",
        )
        val result = ShareIntentSanitizer.filterAndDeduplicateUris(
            candidates = candidates,
            keySelector = { it.lowercase() },
            isAllowed = { raw ->
                val scheme = raw.substringBefore("://", "")
                val rest = raw.substringAfter("://", "")
                val auth = if (scheme.equals("file", ignoreCase = true)) null else rest.substringBefore('/')
                val path = if (scheme.equals("file", ignoreCase = true)) rest else "/" + rest.substringAfter('/', "")
                ShareIntentSanitizer.isAllowedShareUri(scheme, auth, path)
            },
            maxCount = 2,
        )
        assertEquals(listOf("content://a/1", "content://b/2"), result)
    }

    @Test
    fun normalizeTextRejectsBlankAndCapsHugePayload() {
        assertNull(ShareIntentSanitizer.normalizeText(null))
        assertNull(ShareIntentSanitizer.normalizeText("   \n\t "))
        assertEquals("hello", ShareIntentSanitizer.normalizeText("hello"))

        val huge = "x".repeat(ShareIntentSanitizer.MAX_SHARED_TEXT_CHARS + 500)
        assertEquals(ShareIntentSanitizer.MAX_SHARED_TEXT_CHARS, ShareIntentSanitizer.normalizeText(huge)?.length)
    }
}
