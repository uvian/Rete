package com.limes.android.ui.screens

import com.limes.android.core.MentionsMeta
import com.limes.android.ffi.FfiMessage
import com.limes.android.ffi.FfiMessageStatus
import com.limes.android.ffi.FfiMessageType
import java.net.URLEncoder
import java.nio.charset.StandardCharsets
import java.time.LocalDate
import java.time.YearMonth
import java.time.ZoneId
import java.time.ZonedDateTime

/**
 * Normalizes a persisted draft into a single-line summary suitable for conversation list preview.
 * Returns `null` when both content and reply target are empty/blank.
 */
internal fun formatDraftPreviewText(content: String, replyToId: String?): String? {
    val normalized = content
        .replace(Regex("\\s+"), " ")
        .trim()
    return when {
        normalized.isNotEmpty() -> normalized
        !replyToId.isNullOrBlank() -> "[引用回复]"
        else -> null
    }
}

/**
 * Monday-first calendar month grid descriptor for rendering compact month pickers.
 *
 * [leadingBlanks] is in `0..6` where `0` = Monday and `6` = Sunday.
 */
internal data class CalendarMonthGrid(
    val year: Int,
    val month: Int,
    val leadingBlanks: Int,
    val daysInMonth: Int,
) {
    val totalCells: Int
        get() {
            val raw = leadingBlanks + daysInMonth
            return if (raw % 7 == 0) raw else raw + (7 - raw % 7)
        }
}

internal fun buildCalendarMonthGrid(year: Int, month: Int): CalendarMonthGrid {
    val safeMonth = month.coerceIn(1, 12)
    val ym = YearMonth.of(year, safeMonth)
    val firstDay = LocalDate.of(year, safeMonth, 1)
    val leadingBlanks = firstDay.dayOfWeek.value - 1 // ISO: Monday=1..Sunday=7 -> 0..6
    return CalendarMonthGrid(
        year = year,
        month = safeMonth,
        leadingBlanks = leadingBlanks,
        daysInMonth = ym.lengthOfMonth(),
    )
}

internal fun shiftYearMonth(year: Int, month: Int, deltaMonths: Int): Pair<Int, Int> {
    val ym = YearMonth.of(year, month.coerceIn(1, 12)).plusMonths(deltaMonths.toLong())
    return ym.year to ym.monthValue
}

internal fun localTzOffsetMinutes(zone: ZoneId = ZoneId.systemDefault()): Int {
    val offsetSeconds = ZonedDateTime.now(zone).offset.totalSeconds
    return (offsetSeconds / 60).coerceIn(-720, 840)
}

/**
 * Returns `[dayStartMs, dayEndMsExclusive)` in UTC epoch milliseconds for a local calendar day.
 */
internal fun dayRangeEpochMs(
    year: Int,
    month: Int,
    day: Int,
    zone: ZoneId = ZoneId.systemDefault(),
): Pair<Long, Long> {
    val date = LocalDate.of(year, month.coerceIn(1, 12), day)
    val startMs = date.atStartOfDay(zone).toInstant().toEpochMilli()
    val endMs = date.plusDays(1).atStartOfDay(zone).toInstant().toEpochMilli()
    return startMs to endMs
}

internal fun matchesTransferSearch(fileName: String, relPath: String, query: String): Boolean {
    val q = query.trim().lowercase()
    if (q.isEmpty()) return true
    return fileName.lowercase().contains(q) || relPath.lowercase().contains(q)
}

internal data class OlderPageMergeResult(
    val merged: List<FfiMessage>,
    val addedCount: Int,
    val hasMoreOlder: Boolean,
)

/**
 * Prepends an older history page (`before_seq`) ahead of [existing], deduplicating by `msgId`
 * while preserving chronological oldest-to-newest order.
 */
internal fun mergeOlderMessages(
    existing: List<FfiMessage>,
    olderPage: List<FfiMessage>,
    requestedPageSize: Int,
): OlderPageMergeResult {
    if (olderPage.isEmpty()) {
        return OlderPageMergeResult(
            merged = existing,
            addedCount = 0,
            hasMoreOlder = false,
        )
    }
    val existingIds = existing.mapTo(HashSet(existing.size)) { it.msgId }
    val uniqueOlder = ArrayList<FfiMessage>(olderPage.size)
    val seenInOlder = HashSet<String>(olderPage.size)
    for (msg in olderPage) {
        if (msg.msgId !in existingIds && seenInOlder.add(msg.msgId)) {
            uniqueOlder.add(msg)
        }
    }
    if (uniqueOlder.isEmpty()) {
        return OlderPageMergeResult(
            merged = existing,
            addedCount = 0,
            hasMoreOlder = false,
        )
    }
    val hasMore = olderPage.size >= requestedPageSize
    return OlderPageMergeResult(
        merged = uniqueOlder + existing,
        addedCount = uniqueOlder.size,
        hasMoreOlder = hasMore,
    )
}

internal data class UnreadMentionTarget(
    val msgId: String,
    val kind: String, // "me" | "all"
)

/**
 * Finds the most recent unread mention targeting [selfUid] within the latest [unreadCount]
 * valid incoming messages (skipping self, recalled, and system messages). Direct `"me"` takes
 * precedence over `"all"`, matching `lm-ffi::compute_unread_mention_type`.
 */
internal fun findUnreadMentionTarget(
    messagesOldestFirst: List<FfiMessage>,
    unreadCount: Long,
    selfUid: String,
): UnreadMentionTarget? {
    if (unreadCount <= 0L || selfUid.isBlank() || messagesOldestFirst.isEmpty()) return null
    val targetCount = unreadCount.coerceAtMost(Int.MAX_VALUE.toLong()).toInt()
    var checkedIncoming = 0
    var fallbackAll: UnreadMentionTarget? = null
    for (i in messagesOldestFirst.lastIndex downTo 0) {
        val msg = messagesOldestFirst[i]
        if (msg.senderUid.equals(selfUid, ignoreCase = true) ||
            msg.status == FfiMessageStatus.RECALLED ||
            msg.msgType == FfiMessageType.SYSTEM
        ) {
            continue
        }
        val kind = MentionsMeta.mentionKindFor(msg.extraJson, selfUid, msg.senderUid)
        if (kind == "me") {
            return UnreadMentionTarget(msgId = msg.msgId, kind = "me")
        }
        if (kind == "all" && fallbackAll == null) {
            fallbackAll = UnreadMentionTarget(msgId = msg.msgId, kind = "all")
        }
        checkedIncoming++
        if (checkedIncoming >= targetCount) break
    }
    return fallbackAll
}

/**
 * RFC 3986 percent-encoding compatible with Android Navigation Compose (`Uri.decode` /
 * `Uri.getQueryParameters`): spaces become `%20` instead of `+` so titles with literal `+` or `%`
 * never get corrupted by double-decoding.
 */
internal fun encodeRouteComponent(raw: String): String =
    URLEncoder.encode(raw, StandardCharsets.UTF_8.name()).replace("+", "%20")

internal fun buildChatRoute(
    convId: String,
    title: String,
    anchorMsgId: String? = null,
    anchorTsMs: Long = -1L,
): String {
    val encId = encodeRouteComponent(convId)
    val encTitle = encodeRouteComponent(title)
    val params = ArrayList<String>(3)
    params.add("title=$encTitle")
    if (!anchorMsgId.isNullOrBlank()) {
        params.add("anchorMsgId=${encodeRouteComponent(anchorMsgId)}")
    }
    if (anchorTsMs > 0L) {
        params.add("anchorTsMs=$anchorTsMs")
    }
    return "chat/$encId?${params.joinToString("&")}"
}
