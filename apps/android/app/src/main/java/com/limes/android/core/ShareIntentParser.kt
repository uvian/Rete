package com.limes.android.core

import android.content.Intent
import android.net.Uri
import androidx.core.content.IntentCompat
import java.util.Locale

data class IncomingSharePayload(
    val id: Long = System.nanoTime(),
    val text: String? = null,
    val streamUris: List<Uri> = emptyList(),
) {
    val hasFiles: Boolean get() = streamUris.isNotEmpty()
    val hasText: Boolean get() = !text.isNullOrBlank()
    val isEmpty: Boolean get() = !hasFiles && !hasText
}

/**
 * Pure-Kotlin URI/text sanitization and deduplication logic for Share Sheet intents.
 * Blocks confused-deputy `file://` URIs pointing to private app storage or OS pseudo-filesystems.
 */
internal object ShareIntentSanitizer {
    const val MAX_SHARED_URIS = 100
    const val MAX_SHARED_TEXT_CHARS = 100_000

    private val BLOCKED_FILE_PATH_PREFIXES = listOf(
        "/data/data/",
        "/data/user/",
        "/data/user_de/",
        "/proc/",
        "/sys/",
        "/dev/",
    )

    fun normalizeText(raw: CharSequence?): String? {
        val text = raw?.toString()?.takeIf { it.isNotBlank() } ?: return null
        return if (text.length > MAX_SHARED_TEXT_CHARS) {
            text.substring(0, MAX_SHARED_TEXT_CHARS)
        } else {
            text
        }
    }

    fun isAllowedShareUri(
        scheme: String?,
        authority: String?,
        path: String?,
        privateDataDirs: List<String> = emptyList(),
    ): Boolean {
        val normalizedScheme = scheme?.lowercase(Locale.ROOT) ?: return false
        return when (normalizedScheme) {
            "content" -> !authority.isNullOrBlank()
            "file" -> isSafeExternalFilePath(path, privateDataDirs)
            else -> false
        }
    }

    fun isSafeExternalFilePath(
        rawPath: String?,
        privateDataDirs: List<String> = emptyList(),
    ): Boolean {
        if (rawPath.isNullOrBlank() || rawPath.contains('\u0000')) return false
        val normalized = normalizePosixPath(rawPath) ?: return false
        if (BLOCKED_FILE_PATH_PREFIXES.any { prefix -> normalized.startsWith(prefix) }) {
            return false
        }
        return privateDataDirs.none { dir ->
            val cleanDir = normalizePosixPath(dir)?.trimEnd('/') ?: return@none false
            normalized == cleanDir || normalized.startsWith("$cleanDir/")
        }
    }

    fun <T> filterAndDeduplicateUris(
        candidates: Iterable<T>,
        keySelector: (T) -> String,
        isAllowed: (T) -> Boolean,
        maxCount: Int = MAX_SHARED_URIS,
    ): List<T> {
        val result = ArrayList<T>()
        val seenKeys = HashSet<String>()
        for (item in candidates) {
            if (result.size >= maxCount) break
            if (!isAllowed(item)) continue
            val key = keySelector(item)
            if (key.isBlank()) continue
            if (seenKeys.add(key)) {
                result.add(item)
            }
        }
        return result
    }

    private fun normalizePosixPath(raw: String): String? {
        val parts = raw.split('/')
        val stack = ArrayDeque<String>()
        for (part in parts) {
            when (part) {
                "", "." -> Unit
                ".." -> {
                    if (stack.isNotEmpty()) stack.removeLast()
                }
                else -> stack.addLast(part)
            }
        }
        if (stack.isEmpty()) return null
        return "/" + stack.joinToString("/")
    }
}

object ShareIntentParser {
    fun parse(
        intent: Intent?,
        privateDataDirs: List<String> = emptyList(),
    ): IncomingSharePayload? {
        if (intent == null) return null
        val action = runCatching { intent.action }.getOrNull() ?: return null
        if (action != Intent.ACTION_SEND && action != Intent.ACTION_SEND_MULTIPLE) {
            return null
        }

        val extraText = runCatching { intent.getCharSequenceExtra(Intent.EXTRA_TEXT) }.getOrNull()
        val candidates = ArrayList<Uri>()

        when (action) {
            Intent.ACTION_SEND -> {
                runCatching {
                    IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)
                }.getOrNull()?.let { candidates.add(it) }
            }

            Intent.ACTION_SEND_MULTIPLE -> {
                val list = runCatching {
                    IntentCompat.getParcelableArrayListExtra(
                        intent,
                        Intent.EXTRA_STREAM,
                        Uri::class.java,
                    )
                }.getOrNull()
                if (!list.isNullOrEmpty()) {
                    for (uri in list) {
                        if (uri != null) candidates.add(uri)
                        if (candidates.size >= ShareIntentSanitizer.MAX_SHARED_URIS * 2) break
                    }
                } else {
                    // Fallback for apps that send a single Uri in EXTRA_STREAM with ACTION_SEND_MULTIPLE.
                    runCatching {
                        IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)
                    }.getOrNull()?.let { candidates.add(it) }
                }
            }
        }

        // Always merge ClipData URIs as well (some apps put primary URI in EXTRA_STREAM and extras
        // in ClipData, or duplicate them across both); deduplication below keeps each URI once.
        var clipFallbackText: CharSequence? = null
        runCatching {
            val clip = intent.clipData ?: return@runCatching
            val count = clip.itemCount.coerceAtMost(ShareIntentSanitizer.MAX_SHARED_URIS * 2)
            for (i in 0 until count) {
                val item = clip.getItemAt(i) ?: continue
                item.uri?.let { candidates.add(it) }
                if (extraText.isNullOrBlank() && clipFallbackText.isNullOrBlank() && item.uri == null) {
                    clipFallbackText = item.text
                }
            }
        }

        val dedupedUris = ShareIntentSanitizer.filterAndDeduplicateUris(
            candidates = candidates,
            keySelector = { uri -> uri.normalizeScheme().toString() },
            isAllowed = { uri ->
                ShareIntentSanitizer.isAllowedShareUri(
                    scheme = uri.scheme,
                    authority = uri.authority,
                    path = uri.path,
                    privateDataDirs = privateDataDirs,
                )
            },
        )
        val text = ShareIntentSanitizer.normalizeText(extraText ?: clipFallbackText)

        val payload = IncomingSharePayload(
            text = text,
            streamUris = dedupedUris,
        )
        return payload.takeUnless { it.isEmpty }
    }

    fun clearShareExtras(intent: Intent) {
        intent.action = Intent.ACTION_MAIN
        runCatching { intent.setDataAndType(null, null) }
        runCatching { intent.removeExtra(Intent.EXTRA_TEXT) }
        runCatching { intent.removeExtra(Intent.EXTRA_STREAM) }
        runCatching { intent.clipData = null }
    }
}
