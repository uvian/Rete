package com.limes.android.core

import com.limes.android.ffi.FfiMessage
import com.limes.android.ffi.FfiMessageStatus
import com.limes.android.ffi.FfiMessageType

/**
 * Lightweight RFC-8259 JSON parser implemented in pure Kotlin so [CardParser] and [GroupFileMeta]
 * run identically on Android runtime and pure JVM unit tests without `org.json` stub failures or
 * external dependencies.
 */
private class CardJsonParser(private val src: String) {
    private var pos = 0

    fun parseRoot(): Any? {
        skipWhitespace()
        val value = parseValue(depth = 0)
        skipWhitespace()
        if (pos != src.length) {
            throw IllegalArgumentException("Trailing JSON content at offset $pos")
        }
        return value
    }

    private fun parseValue(depth: Int): Any? {
        if (depth > MAX_DEPTH) {
            throw IllegalArgumentException("JSON nesting exceeds max depth")
        }
        skipWhitespace()
        if (pos >= src.length) {
            throw IllegalArgumentException("Unexpected end of JSON")
        }
        return when (src[pos]) {
            '{' -> parseObject(depth + 1)
            '[' -> parseArray(depth + 1)
            '"' -> parseString()
            't' -> parseLiteral("true", true)
            'f' -> parseLiteral("false", false)
            'n' -> parseLiteral("null", null)
            '-', in '0'..'9' -> parseNumber()
            else -> throw IllegalArgumentException("Unexpected char '${src[pos]}' at offset $pos")
        }
    }

    private fun parseObject(depth: Int): Map<String, Any?> {
        pos++ // '{'
        val map = LinkedHashMap<String, Any?>()
        skipWhitespace()
        if (pos < src.length && src[pos] == '}') {
            pos++
            return map
        }
        while (true) {
            skipWhitespace()
            if (pos >= src.length || src[pos] != '"') {
                throw IllegalArgumentException("Expected object key string at offset $pos")
            }
            val key = parseString()
            skipWhitespace()
            if (pos >= src.length || src[pos] != ':') {
                throw IllegalArgumentException("Expected ':' after key at offset $pos")
            }
            pos++
            map[key] = parseValue(depth)
            skipWhitespace()
            if (pos >= src.length) {
                throw IllegalArgumentException("Unterminated JSON object")
            }
            when (src[pos]) {
                ',' -> pos++
                '}' -> {
                    pos++
                    return map
                }
                else -> throw IllegalArgumentException("Expected ',' or '}' at offset $pos")
            }
        }
    }

    private fun parseArray(depth: Int): List<Any?> {
        pos++ // '['
        val list = ArrayList<Any?>()
        skipWhitespace()
        if (pos < src.length && src[pos] == ']') {
            pos++
            return list
        }
        while (true) {
            list.add(parseValue(depth))
            skipWhitespace()
            if (pos >= src.length) {
                throw IllegalArgumentException("Unterminated JSON array")
            }
            when (src[pos]) {
                ',' -> pos++
                ']' -> {
                    pos++
                    return list
                }
                else -> throw IllegalArgumentException("Expected ',' or ']' at offset $pos")
            }
        }
    }

    private fun parseString(): String {
        pos++ // opening '"'
        val sb = StringBuilder()
        while (pos < src.length) {
            val ch = src[pos++]
            when (ch) {
                '"' -> return sb.toString()
                '\\' -> {
                    if (pos >= src.length) {
                        throw IllegalArgumentException("Unterminated escape sequence")
                    }
                    when (val esc = src[pos++]) {
                        '"', '\\', '/' -> sb.append(esc)
                        'b' -> sb.append('\b')
                        'f' -> sb.append('\u000C')
                        'n' -> sb.append('\n')
                        'r' -> sb.append('\r')
                        't' -> sb.append('\t')
                        'u' -> {
                            if (pos + 4 > src.length) {
                                throw IllegalArgumentException("Incomplete unicode escape")
                            }
                            val hex = src.substring(pos, pos + 4)
                            val code = hex.toIntOrNull(16)
                                ?: throw IllegalArgumentException("Invalid unicode escape '\\u$hex'")
                            sb.append(code.toChar())
                            pos += 4
                        }
                        else -> throw IllegalArgumentException("Invalid escape '\\$esc'")
                    }
                }
                else -> {
                    if (ch.code < 0x20) {
                        throw IllegalArgumentException("Unescaped control character in JSON string")
                    }
                    sb.append(ch)
                }
            }
        }
        throw IllegalArgumentException("Unterminated JSON string")
    }

    private fun parseLiteral(expected: String, result: Any?): Any? {
        if (src.startsWith(expected, startIndex = pos)) {
            pos += expected.length
            return result
        }
        throw IllegalArgumentException("Expected '$expected' at offset $pos")
    }

    private fun parseNumber(): Number {
        val start = pos
        if (src[pos] == '-') pos++
        if (pos >= src.length) throw IllegalArgumentException("Invalid JSON number at offset $start")
        if (src[pos] == '0') {
            pos++
        } else if (src[pos] in '1'..'9') {
            while (pos < src.length && src[pos] in '0'..'9') pos++
        } else {
            throw IllegalArgumentException("Invalid JSON number at offset $start")
        }
        var isFloat = false
        if (pos < src.length && src[pos] == '.') {
            isFloat = true
            pos++
            if (pos >= src.length || src[pos] !in '0'..'9') {
                throw IllegalArgumentException("Invalid fraction at offset $pos")
            }
            while (pos < src.length && src[pos] in '0'..'9') pos++
        }
        if (pos < src.length && (src[pos] == 'e' || src[pos] == 'E')) {
            isFloat = true
            pos++
            if (pos < src.length && (src[pos] == '+' || src[pos] == '-')) pos++
            if (pos >= src.length || src[pos] !in '0'..'9') {
                throw IllegalArgumentException("Invalid exponent at offset $pos")
            }
            while (pos < src.length && src[pos] in '0'..'9') pos++
        }
        val token = src.substring(start, pos)
        return if (isFloat) token.toDouble() else token.toLongOrNull() ?: token.toDouble()
    }

    private fun skipWhitespace() {
        while (pos < src.length) {
            when (src[pos]) {
                ' ', '\t', '\r', '\n' -> pos++
                else -> return
            }
        }
    }

    private companion object {
        const val MAX_DEPTH = 64
    }
}

private fun parseJsonObjectOrNull(raw: String?): Map<String, Any?>? {
    if (raw.isNullOrBlank()) return null
    return runCatching {
        @Suppress("UNCHECKED_CAST")
        CardJsonParser(raw).parseRoot() as? Map<String, Any?>
    }.getOrNull()
}

@Suppress("UNCHECKED_CAST")
private fun Map<String, Any?>.optMap(key: String): Map<String, Any?>? = this[key] as? Map<String, Any?>

@Suppress("UNCHECKED_CAST")
private fun Map<String, Any?>.optList(key: String): List<Any?>? = this[key] as? List<Any?>

private fun Map<String, Any?>.optCleanString(key: String): String {
    val raw = this[key] as? String ?: return ""
    return if (raw == "null") "" else raw.trim()
}

private fun Map<String, Any?>.optBoolean(key: String, default: Boolean): Boolean =
    (this[key] as? Boolean) ?: default

private fun Map<String, Any?>.optLong(key: String, default: Long): Long =
    (this[key] as? Number)?.toLong() ?: default

private fun Map<String, Any?>.optInt(key: String, default: Int): Int =
    (this[key] as? Number)?.toInt() ?: default

private fun List<Any?>.toNonBlankStrings(): List<String> = buildList {
    for (item in this@toNonBlankStrings) {
        val s = (item as? String)?.trim()
        if (!s.isNullOrEmpty() && s != "null") add(s)
    }
}

/** Lightweight metadata parsed from `extra_json["limes_group_file"]` for single-bubble aggregation. */
data class GroupFileMeta(
    val transferId: String,
    val fileName: String,
    val totalSize: Long,
    val entryCount: Int,
) {
    companion object {
        fun parse(extraJson: String?): GroupFileMeta? {
            val root = parseJsonObjectOrNull(extraJson) ?: return null
            val nested = root.optMap("limes_group_file") ?: return null
            val transferId = nested.optCleanString("transfer_id")
            val fileName = nested.optCleanString("file_name")
            if (transferId.isEmpty() || fileName.isEmpty()) return null
            val totalSize = nested.optLong("total_size", 0L).coerceAtLeast(0L)
            val entryCount = nested.optList("entries")?.size ?: 0
            return GroupFileMeta(
                transferId = transferId,
                fileName = fileName,
                totalSize = totalSize,
                entryCount = entryCount,
            )
        }
    }
}

/**
 * Pure Kotlin metadata parsed from `extra_json["limes_burn"]` for single-chat burn-after-reading
 * messages (text & image). Runs identically on Android runtime and pure JVM unit tests.
 */
data class BurnMeta(
    val ttlSecs: Int,
    val revealedAtMs: Long?,
    val expiresAtMs: Long?,
    val burned: Boolean,
    val mediaMime: String?,
    val mediaSize: Long?,
) {
    val isImage: Boolean
        get() = !mediaMime.isNullOrBlank()

    fun isEffectivelyBurnedAt(nowMs: Long): Boolean =
        burned || (expiresAtMs != null && nowMs >= expiresAtMs)

    fun remainingSecondsAt(nowMs: Long): Int {
        if (isEffectivelyBurnedAt(nowMs)) return 0
        val exp = expiresAtMs ?: return ttlSecs
        val remainingMs = (exp - nowMs).coerceAtLeast(0L)
        if (remainingMs == 0L) return 0
        return ((remainingMs + 999L) / 1000L).toInt().coerceAtLeast(0)
    }

    companion object {
        const val EXTRA_KEY = "limes_burn"
        const val TTL_MIN_SECS = 3
        const val TTL_MAX_SECS = 3600
        const val DEFAULT_TTL_SECONDS = 30
        val TTL_OPTIONS_SECONDS = listOf(3, 5, 10, 30, 60, 300)

        const val TEXT_PLACEHOLDER = "[阅后即焚消息]"
        const val IMAGE_PLACEHOLDER = "[阅后即焚图片]"
        const val DESTROYED_PLACEHOLDER = "[阅后即焚消息已销毁]"
        const val RECALL_WINDOW_MS = 120_000L

        fun hasBurnMarker(extraJson: String?): Boolean =
            !extraJson.isNullOrBlank() && extraJson.contains("\"$EXTRA_KEY\"")

        fun parse(extraJson: String?): BurnMeta? {
            if (extraJson.isNullOrBlank() || !extraJson.contains(EXTRA_KEY)) return null
            val root = parseJsonObjectOrNull(extraJson) ?: return null
            val nested = root.optMap(EXTRA_KEY) ?: return null
            val ttlSecs = nested.optInt("ttl_secs", 0)
            if (ttlSecs !in TTL_MIN_SECS..TTL_MAX_SECS) return null
            val revealedAtMs = (nested["revealed_at_ms"] as? Number)?.toLong()
            val expiresAtMs = (nested["expires_at_ms"] as? Number)?.toLong()
            val burned = nested.optBoolean("burned", false)
            val mediaMime = nested.optCleanString("media_mime").takeIf { it.isNotBlank() }
            val mediaSize = (nested["media_size"] as? Number)?.toLong()?.takeIf { it >= 0L }
            return BurnMeta(
                ttlSecs = ttlSecs,
                revealedAtMs = revealedAtMs,
                expiresAtMs = expiresAtMs,
                burned = burned,
                mediaMime = mediaMime,
                mediaSize = mediaSize,
            )
        }

        fun formatTtlLabel(ttlSecs: Int): String = when {
            ttlSecs >= 60 && ttlSecs % 60 == 0 -> "${ttlSecs / 60}分钟"
            ttlSecs >= 60 -> "${ttlSecs / 60}分${ttlSecs % 60}秒"
            else -> "${ttlSecs}秒"
        }

        fun canRecallAt(createdAtMs: Long, nowMs: Long): Boolean {
            if (createdAtMs <= 0L || nowMs < createdAtMs) return false
            return (nowMs - createdAtMs) <= RECALL_WINDOW_MS
        }

        /**
         * True when a burn message currently exposes sensitive content on screen and therefore
         * requires `FLAG_SECURE` (either already revealed & unburned, or sender's own unburned
         * burn message which displays its plaintext preview before recipient reveal).
         */
        fun hasVisibleBurnSecret(
            extraJson: String?,
            senderUid: String,
            selfUid: String,
            nowMs: Long,
        ): Boolean {
            val meta = parse(extraJson) ?: return false
            if (meta.isEffectivelyBurnedAt(nowMs)) return false
            val isMine = selfUid.isNotEmpty() && senderUid.equals(selfUid, ignoreCase = true)
            return meta.revealedAtMs != null || isMine
        }
    }
}

/** Pre-computed deterministic signup raffle outcome enriched read-only by `lm-ffi`. */
data class RaffleComputedOutcome(
    val winners: List<String>,
    val shuffledUids: List<String>,
    val groups: List<List<String>>,
    val verified: Boolean,
    val seedShort: String,
)

sealed interface CollabCard {
    data class AckNotice(
        val title: String,
        val requireAck: Boolean,
        val ackedUserIds: Map<String, Long>,
    ) : CollabCard

    data class PollOption(
        val id: String,
        val label: String,
    )

    data class Poll(
        val mode: String, // "single" | "multi" | "jielong"
        val title: String,
        val description: String,
        val options: List<PollOption>,
        val closed: Boolean,
        val votesByUser: Map<String, List<String>>,
        val entriesByUser: Map<String, String>,
    ) : CollabCard

    data class RaffleDrawEntry(
        val slotIndex: Int,
        val lotText: String?,
    )

    data class Raffle(
        val mode: String, // "signup" | "blind_box"
        val title: String,
        val description: String,
        val subMode: String = "draw", // "draw" | "order" | "group"
        val drawCount: Int = 1,
        val groupCount: Int = 2,
        val maxParticipants: Int? = null,
        val revealMode: String = "after_all_drawn", // "immediate" | "after_all_drawn"
        val hasHostSeedLocal: Boolean = false,
        val revealedSeed: String? = null,
        val finalizedParticipants: List<String> = emptyList(),
        val participantCount: Int,
        val joinedUserIds: Set<String>,
        val drawnUserIds: Set<String>,
        val drawsByUser: Map<String, RaffleDrawEntry> = emptyMap(),
        val poolSize: Int,
        val myLotText: String?,
        val finalized: Boolean,
        val computedOutcome: RaffleComputedOutcome? = null,
    ) : CollabCard

    data class Sticker(
        val hash: String,
        val mime: String,
    ) : CollabCard
}

object CardParser {
    fun parse(extraJson: String?, selfUserId: String): CollabCard? {
        val obj = parseJsonObjectOrNull(extraJson) ?: return null
        return when (obj.optCleanString("kind")) {
            "ack_notice" -> {
                val acksObj = obj.optMap("acks")
                val acks = buildMap {
                    acksObj?.forEach { (uid, rawEntry) ->
                        @Suppress("UNCHECKED_CAST")
                        val entry = rawEntry as? Map<String, Any?>
                        put(uid, entry?.optLong("acked_at", 0L) ?: 0L)
                    }
                }
                CollabCard.AckNotice(
                    title = obj.optCleanString("title").ifBlank { "确认通知" },
                    requireAck = obj.optBoolean("require_ack", true),
                    ackedUserIds = acks,
                )
            }

            "poll" -> {
                val options = buildList {
                    obj.optList("options")?.forEach { rawOpt ->
                        @Suppress("UNCHECKED_CAST")
                        val o = rawOpt as? Map<String, Any?> ?: return@forEach
                        val id = o.optCleanString("id")
                        val label = o.optCleanString("label")
                        if (id.isNotBlank() && label.isNotBlank()) {
                            add(CollabCard.PollOption(id = id, label = label))
                        }
                    }
                }
                val votes = buildMap<String, List<String>> {
                    obj.optMap("votes")?.forEach { (uid, rawVote) ->
                        @Suppress("UNCHECKED_CAST")
                        val voteObj = rawVote as? Map<String, Any?> ?: return@forEach
                        val ids = voteObj.optList("option_ids")?.toNonBlankStrings() ?: return@forEach
                        put(uid, ids)
                    }
                }
                val entries = buildMap<String, String> {
                    obj.optMap("entries")?.forEach { (uid, rawEntry) ->
                        @Suppress("UNCHECKED_CAST")
                        val eObj = rawEntry as? Map<String, Any?> ?: return@forEach
                        val text = eObj.optCleanString("text")
                        if (text.isNotBlank()) put(uid, text)
                    }
                }
                CollabCard.Poll(
                    mode = obj.optCleanString("mode").ifBlank { "single" },
                    title = obj.optCleanString("title").ifBlank { "投票接龙" },
                    description = obj.optCleanString("description"),
                    options = options,
                    closed = obj.optBoolean("closed", false),
                    votesByUser = votes,
                    entriesByUser = entries,
                )
            }

            "raffle" -> {
                val mode = obj.optCleanString("mode").ifBlank { "signup" }
                val joined = obj.optMap("participants")?.keys?.toSet() ?: emptySet()
                val drawsObj = obj.optMap("draws")
                val drawn = drawsObj?.keys?.toSet() ?: emptySet()
                val drawsMap = buildMap<String, CollabCard.RaffleDrawEntry> {
                    drawsObj?.forEach { (uid, rawEntry) ->
                        @Suppress("UNCHECKED_CAST")
                        val entry = rawEntry as? Map<String, Any?> ?: return@forEach
                        val lot = entry.optCleanString("lot_text").takeIf { it.isNotBlank() }
                        put(
                            uid,
                            CollabCard.RaffleDrawEntry(
                                slotIndex = entry.optInt("slot_index", 0),
                                lotText = lot,
                            ),
                        )
                    }
                }
                val myLot = drawsMap[selfUserId]?.lotText
                val poolSize = obj.optList("pool")?.size ?: 0
                val finalizedParticipants = obj.optList("finalized_participants")?.toNonBlankStrings().orEmpty()
                val revealedSeed = obj.optCleanString("revealed_seed").takeIf { it.isNotBlank() }
                val hasHostSeedLocal = obj.optCleanString("host_seed_local").isNotBlank()
                val maxParts = obj.optInt("max_participants", 0).takeIf { it > 0 }
                val isFinalized = obj.optBoolean("finalized", false) ||
                    finalizedParticipants.isNotEmpty() ||
                    revealedSeed != null
                val computedOutcome = obj.optMap("computed_outcome")?.let { co ->
                    val groups = buildList<List<String>> {
                        co.optList("groups")?.forEach { rawTeam ->
                            @Suppress("UNCHECKED_CAST")
                            val team = rawTeam as? List<Any?> ?: return@forEach
                            add(team.toNonBlankStrings())
                        }
                    }
                    RaffleComputedOutcome(
                        winners = co.optList("winners")?.toNonBlankStrings().orEmpty(),
                        shuffledUids = co.optList("shuffled_uids")?.toNonBlankStrings().orEmpty(),
                        groups = groups,
                        verified = co.optBoolean("verified", false),
                        seedShort = co.optCleanString("combined_seed_short"),
                    )
                }
                CollabCard.Raffle(
                    mode = mode,
                    title = obj.optCleanString("title").ifBlank { "抽签" },
                    description = obj.optCleanString("description"),
                    subMode = obj.optCleanString("sub_mode").ifBlank { "draw" },
                    drawCount = obj.optInt("draw_count", 1).coerceAtLeast(1),
                    groupCount = obj.optInt("group_count", 2).coerceAtLeast(2),
                    maxParticipants = maxParts,
                    revealMode = obj.optCleanString("reveal_mode").ifBlank { "after_all_drawn" },
                    hasHostSeedLocal = hasHostSeedLocal,
                    revealedSeed = revealedSeed,
                    finalizedParticipants = finalizedParticipants,
                    participantCount = if (mode == "blind_box") drawn.size else joined.size,
                    joinedUserIds = joined,
                    drawnUserIds = drawn,
                    drawsByUser = drawsMap,
                    poolSize = poolSize,
                    myLotText = myLot,
                    finalized = isFinalized,
                    computedOutcome = computedOutcome,
                )
            }

            "sticker" -> {
                val hash = obj.optCleanString("hash").takeIf { it.isNotBlank() } ?: return null
                CollabCard.Sticker(
                    hash = hash,
                    mime = obj.optCleanString("mime").ifBlank { "image/png" },
                )
            }

            else -> null
        }
    }
}

/**
 * Pure Kotlin structured `@` mention metadata parsed from `extra_json["limes_mentions"]`.
 * Matches `crates/lm-core::MentionsExtra` contract identically.
 */
data class MentionsMeta(
    val userIds: List<String>,
    val all: Boolean,
) {
    companion object {
        const val EXTRA_KEY = "limes_mentions"
        const val MAX_MENTIONS = 64
        const val ALL_LABEL = "所有人"
        private val HEX_64_REGEX = Regex("^[0-9a-fA-F]{64}$")
        private val ZERO_UID_HEX = "0".repeat(64)

        fun parse(extraJson: String?): MentionsMeta? {
            if (extraJson.isNullOrBlank() || !extraJson.contains(EXTRA_KEY)) return null
            val root = parseJsonObjectOrNull(extraJson) ?: return null
            val nested = root.optMap(EXTRA_KEY) ?: return null
            val all = nested.optBoolean("all", false)
            val seen = LinkedHashSet<String>()
            nested.optList("user_ids")?.forEach { raw ->
                val hex = (raw as? String)?.trim()?.lowercase(java.util.Locale.US) ?: return@forEach
                if (HEX_64_REGEX.matches(hex) && hex != ZERO_UID_HEX && seen.size < MAX_MENTIONS) {
                    seen.add(hex)
                }
            }
            if (seen.isEmpty() && !all) return null
            return MentionsMeta(userIds = seen.toList(), all = all)
        }

        /**
         * Returns `"me"`, `"all"`, or `null` for [selfUid]. Direct `@me` takes precedence over
         * `@所有人`; self-sent messages always return `null`.
         */
        fun mentionKindFor(
            extraJson: String?,
            selfUid: String,
            senderUid: String,
        ): String? {
            if (selfUid.isBlank() || senderUid.equals(selfUid, ignoreCase = true)) {
                return null
            }
            val meta = parse(extraJson) ?: return null
            return when {
                meta.userIds.any { it.equals(selfUid, ignoreCase = true) } -> "me"
                meta.all -> "all"
                else -> null
            }
        }
    }
}

data class MentionTrigger(
    val atIndex: Int,
    val endIndex: Int,
    val query: String,
)

data class MentionCandidate(
    val userId: String,
    val displayName: String,
    val isAll: Boolean = false,
)

data class MentionDraftSelection(
    val text: String,
    val cursorIndex: Int,
    val mentionedUids: Set<String>,
    val mentionAll: Boolean,
)

data class FilteredMentions(
    val userIds: List<String>,
    val mentionAll: Boolean,
)

/**
 * Pure Kotlin helpers for group `@` trigger detection, candidate insertion, stale mention pruning,
 * and safe bubble highlight range computation (never false-positives on email addresses).
 */
object MentionHelper {
    private const val MAX_TRIGGER_QUERY_LEN = 32

    private fun Char.isAsciiLetter(): Boolean = this in 'a'..'z' || this in 'A'..'Z'

    private fun isEmailLocalChar(ch: Char): Boolean =
        ch.isAsciiLetter() || ch in '0'..'9' || ch == '.' || ch == '_' || ch == '%' || ch == '+' || ch == '-'

    private fun isValidMentionEnd(text: String, endIndex: Int): Boolean {
        if (endIndex >= text.length) return true
        val next = text[endIndex]
        if (next.isLetterOrDigit()) return false
        if (next == '.' && endIndex + 1 < text.length && text[endIndex + 1].isAsciiLetter()) {
            return false
        }
        return true
    }

    private fun containsMentionToken(text: String, label: String): Boolean {
        if (label.isBlank() || text.isEmpty()) return false
        val needle = "@$label"
        var searchFrom = 0
        while (searchFrom < text.length) {
            val idx = text.indexOf(needle, startIndex = searchFrom)
            if (idx < 0) return false
            val prevOk = idx == 0 || !isEmailLocalChar(text[idx - 1])
            val endIdx = idx + needle.length
            if (prevOk && isValidMentionEnd(text, endIdx)) {
                return true
            }
            searchFrom = idx + 1
        }
        return false
    }

    /**
     * Detects an active `@query` mention trigger immediately preceding [cursorIndex].
     * Returns `null` when inside an email address (`a@b`) or after whitespace.
     */
    fun detectMentionTrigger(text: String, cursorIndex: Int = text.length): MentionTrigger? {
        if (text.isEmpty()) return null
        val cursor = cursorIndex.coerceIn(0, text.length)
        for (i in cursor - 1 downTo 0) {
            val ch = text[i]
            if (ch.isWhitespace()) return null
            if (ch == '@') {
                if (i > 0 && isEmailLocalChar(text[i - 1])) return null
                val query = text.substring(i + 1, cursor)
                if (query.length > MAX_TRIGGER_QUERY_LEN) return null
                return MentionTrigger(atIndex = i, endIndex = cursor, query = query)
            }
        }
        return null
    }

    /**
     * Replaces [trigger] in [text] with `@displayName ` (or `@所有人 `) and updates mention state.
     */
    fun applyMentionSelection(
        text: String,
        trigger: MentionTrigger,
        candidate: MentionCandidate,
        currentMentionedUids: Set<String>,
        currentMentionAll: Boolean,
    ): MentionDraftSelection {
        val safeStart = trigger.atIndex.coerceIn(0, text.length)
        val safeEnd = trigger.endIndex.coerceIn(safeStart, text.length)
        val label = if (candidate.isAll) MentionsMeta.ALL_LABEL else candidate.displayName.trim()
        if (label.isEmpty() || (!candidate.isAll && candidate.userId.isBlank())) {
            return MentionDraftSelection(text, safeEnd, currentMentionedUids, currentMentionAll)
        }
        val inserted = "@$label "
        val nextText = text.substring(0, safeStart) + inserted + text.substring(safeEnd)
        val nextUids = if (candidate.isAll) {
            currentMentionedUids
        } else {
            LinkedHashSet(currentMentionedUids).apply { add(candidate.userId) }
        }
        val nextAll = currentMentionAll || candidate.isAll
        return MentionDraftSelection(
            text = nextText,
            cursorIndex = safeStart + inserted.length,
            mentionedUids = nextUids,
            mentionAll = nextAll,
        )
    }

    /**
     * Inserts `@displayName ` at [cursorIndex] (e.g., on avatar long-press) with smart spacing.
     */
    fun insertAvatarMention(
        text: String,
        cursorIndex: Int,
        userId: String,
        displayName: String,
        currentMentionedUids: Set<String>,
        currentMentionAll: Boolean,
    ): MentionDraftSelection {
        val label = displayName.trim()
        val cursor = cursorIndex.coerceIn(0, text.length)
        if (label.isEmpty() || userId.isBlank()) {
            return MentionDraftSelection(text, cursor, currentMentionedUids, currentMentionAll)
        }
        val needsLeadingSpace = cursor > 0 && !text[cursor - 1].isWhitespace()
        val inserted = (if (needsLeadingSpace) " " else "") + "@$label "
        val nextText = text.substring(0, cursor) + inserted + text.substring(cursor)
        val nextUids = LinkedHashSet(currentMentionedUids).apply { add(userId) }
        return MentionDraftSelection(
            text = nextText,
            cursorIndex = cursor + inserted.length,
            mentionedUids = nextUids,
            mentionAll = currentMentionAll,
        )
    }

    /**
     * Filters out stale `mentionedUids` / `mentionAll` whose corresponding `@name` / `@所有人`
     * token was manually removed from [text] before sending.
     */
    fun filterActiveMentions(
        text: String,
        mentionedUids: Set<String>,
        mentionAll: Boolean,
        nameByUid: Map<String, String>,
    ): FilteredMentions {
        val activeAll = mentionAll && containsMentionToken(text, MentionsMeta.ALL_LABEL)
        val activeUids = ArrayList<String>()
        val seen = LinkedHashSet<String>()
        for (uid in mentionedUids) {
            if (uid.isBlank() || uid in seen) continue
            val name = nameByUid[uid]?.trim().orEmpty()
            if (name.isNotEmpty() && containsMentionToken(text, name)) {
                seen.add(uid)
                activeUids.add(uid)
                if (activeUids.size >= MentionsMeta.MAX_MENTIONS) break
            }
        }
        return FilteredMentions(userIds = activeUids, mentionAll = activeAll)
    }

    /**
     * Computes non-overlapping highlight ranges for `@所有人` and member `@昵称` tokens in a group
     * text bubble. Returns empty for direct chats and ignores email addresses like `a@b.com`.
     */
    fun findMentionHighlightRanges(
        text: String,
        isGroup: Boolean,
        mentionsMeta: MentionsMeta?,
        memberDisplayNames: Collection<String>,
    ): List<IntRange> {
        if (!isGroup || text.isEmpty() || !text.contains('@')) return emptyList()
        val targets = buildSet {
            add(MentionsMeta.ALL_LABEL)
            memberDisplayNames.forEach { raw ->
                val clean = raw.trim()
                if (clean.isNotEmpty()) add(clean)
            }
        }.sortedWith(compareByDescending<String> { it.length }.thenBy { it })

        val ranges = ArrayList<IntRange>()
        var i = 0
        while (i < text.length) {
            if (text[i] != '@') {
                i++
                continue
            }
            val prev = if (i > 0) text[i - 1] else null
            val prevIsStartOrSpace = prev == null || prev.isWhitespace()
            val prevIsNotEmailLocal = prev == null || !isEmailLocalChar(prev)
            var matchedEnd = -1
            for (target in targets) {
                val isAll = target == MentionsMeta.ALL_LABEL
                val allowPrev = prevIsStartOrSpace || (
                    prevIsNotEmailLocal && (if (isAll) mentionsMeta?.all == true else mentionsMeta != null)
                    )
                if (!allowPrev) continue
                val startName = i + 1
                val endIdx = startName + target.length
                if (endIdx <= text.length &&
                    text.regionMatches(startName, target, 0, target.length) &&
                    isValidMentionEnd(text, endIdx)
                ) {
                    matchedEnd = endIdx
                    break
                }
            }
            if (matchedEnd > i) {
                ranges.add(i until matchedEnd)
                i = matchedEnd
            } else {
                i++
            }
        }
        return ranges
    }
}

private const val REPLY_PREVIEW_MAX_LEN = 60

/**
 * Formats a compact single-line preview for reply quote strips and in-bubble quote blocks.
 * Pure Kotlin helper shared by [com.limes.android.ui.screens.chat.ChatComposerBar],
 * [com.limes.android.ui.screens.chat.ChatMessageRow], and JVM unit tests.
 */
fun formatReplyPreview(
    msg: FfiMessage,
    nowMs: Long = System.currentTimeMillis(),
): String {
    if (msg.status == FfiMessageStatus.RECALLED) {
        return "消息已撤回"
    }
    val burnMeta = BurnMeta.parse(msg.extraJson)
    if (burnMeta != null || BurnMeta.hasBurnMarker(msg.extraJson)) {
        return when {
            burnMeta != null && burnMeta.isEffectivelyBurnedAt(nowMs) -> BurnMeta.DESTROYED_PLACEHOLDER
            msg.msgType == FfiMessageType.IMAGE || burnMeta?.isImage == true -> BurnMeta.IMAGE_PLACEHOLDER
            else -> BurnMeta.TEXT_PLACEHOLDER
        }
    }
    when (val card = CardParser.parse(msg.extraJson, selfUserId = "")) {
        is CollabCard.AckNotice -> return "[收到通知] ${flattenReplyText(card.title)}"
        is CollabCard.Poll -> {
            val tag = if (card.mode == "jielong") "[接龙]" else "[投票]"
            return "$tag ${flattenReplyText(card.title)}"
        }
        is CollabCard.Raffle -> return "[抓阄] ${flattenReplyText(card.title)}"
        is CollabCard.Sticker -> return "[表情]"
        null -> Unit
    }
    return when (msg.msgType) {
        FfiMessageType.IMAGE -> "[图片]"
        FfiMessageType.FILE -> {
            val fileName = GroupFileMeta.parse(msg.extraJson)?.fileName?.ifBlank { null }
                ?: msg.content.trim()
            if (fileName.isNotEmpty()) "[文件] ${flattenReplyText(fileName)}" else "[文件]"
        }
        FfiMessageType.FOLDER -> {
            val folderName = GroupFileMeta.parse(msg.extraJson)?.fileName?.ifBlank { null }
                ?: msg.content.trim()
            if (folderName.isNotEmpty()) "[文件夹] ${flattenReplyText(folderName)}" else "[文件夹]"
        }
        FfiMessageType.TEXT,
        FfiMessageType.SYSTEM,
        -> flattenReplyText(msg.content)
    }
}

private fun flattenReplyText(raw: String, maxLen: Int = REPLY_PREVIEW_MAX_LEN): String {
    val flat = raw.replace(Regex("\\s+"), " ").trim()
    if (flat.length <= maxLen) return flat
    return flat.take(maxLen) + "…"
}
