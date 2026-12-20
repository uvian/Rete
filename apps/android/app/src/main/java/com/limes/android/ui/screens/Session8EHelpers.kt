package com.limes.android.ui.screens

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
