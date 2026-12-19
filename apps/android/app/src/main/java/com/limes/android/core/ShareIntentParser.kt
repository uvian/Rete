package com.limes.android.core

import android.content.Intent
import android.net.Uri
import androidx.core.content.IntentCompat

data class IncomingSharePayload(
    val id: Long = System.nanoTime(),
    val text: String? = null,
    val streamUris: List<Uri> = emptyList(),
) {
    val hasFiles: Boolean get() = streamUris.isNotEmpty()
    val hasText: Boolean get() = !text.isNullOrBlank()
    val isEmpty: Boolean get() = !hasFiles && !hasText
}

object ShareIntentParser {
    fun parse(intent: Intent?): IncomingSharePayload? {
        if (intent == null) return null
        val action = intent.action ?: return null
        if (action != Intent.ACTION_SEND && action != Intent.ACTION_SEND_MULTIPLE) {
            return null
        }

        val text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)
            ?.toString()
            ?.takeIf { it.isNotBlank() }

        val uris = linkedSetOf<Uri>()
        when (action) {
            Intent.ACTION_SEND -> {
                IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)
                    ?.let { uris.add(it) }
            }

            Intent.ACTION_SEND_MULTIPLE -> {
                IntentCompat.getParcelableArrayListExtra(
                    intent,
                    Intent.EXTRA_STREAM,
                    Uri::class.java,
                )?.forEach { uri ->
                    if (uri != null) uris.add(uri)
                }
            }
        }

        // Some apps (e.g., WPS / file managers) put URIs inside ClipData alongside or instead of EXTRA_STREAM.
        if (uris.isEmpty()) {
            val clip = intent.clipData
            if (clip != null) {
                for (i in 0 until clip.itemCount) {
                    clip.getItemAt(i)?.uri?.let { uris.add(it) }
                }
            }
        }

        val payload = IncomingSharePayload(
            text = text,
            streamUris = uris.toList(),
        )
        return payload.takeUnless { it.isEmpty }
    }

    fun clearShareExtras(intent: Intent) {
        intent.action = Intent.ACTION_MAIN
        intent.removeExtra(Intent.EXTRA_TEXT)
        intent.removeExtra(Intent.EXTRA_STREAM)
        intent.clipData = null
    }
}
