package com.limes.android.ui.components

import android.graphics.Bitmap
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Computer
import androidx.compose.material.icons.rounded.Devices
import androidx.compose.material.icons.rounded.Groups
import androidx.compose.material.icons.rounded.Hub
import androidx.compose.material.icons.rounded.Lan
import androidx.compose.material.icons.rounded.Smartphone
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.SwitchColors
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.ColorMatrix
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.limes.android.core.ReteEngineHolder
import com.limes.android.ffi.FfiDeviceType
import com.limes.android.ffi.FfiPresenceStatus
import com.limes.android.ffi.FfiRouteKind
import com.limes.android.ui.theme.AvatarPalette
import com.limes.android.ui.theme.StatusAway
import com.limes.android.ui.theme.StatusBusy
import com.limes.android.ui.theme.StatusDnd
import com.limes.android.ui.theme.StatusInvisible
import com.limes.android.ui.theme.StatusMuted
import com.limes.android.ui.theme.StatusOnline
import com.limes.android.ui.theme.reteColors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlin.math.abs

fun presenceColor(isOnline: Boolean, presence: FfiPresenceStatus): Color {
    if (!isOnline) return StatusMuted
    return when (presence) {
        FfiPresenceStatus.ONLINE -> StatusOnline
        FfiPresenceStatus.BUSY -> StatusBusy
        FfiPresenceStatus.AWAY -> StatusAway
        FfiPresenceStatus.DO_NOT_DISTURB -> StatusDnd
        FfiPresenceStatus.INVISIBLE -> StatusInvisible
    }
}

fun presenceLabel(isOnline: Boolean, presence: FfiPresenceStatus): String {
    if (!isOnline) return "离线"
    return when (presence) {
        FfiPresenceStatus.ONLINE -> "在线"
        FfiPresenceStatus.BUSY -> "忙碌"
        FfiPresenceStatus.AWAY -> "离开"
        FfiPresenceStatus.DO_NOT_DISTURB -> "勿扰"
        FfiPresenceStatus.INVISIBLE -> "隐身"
    }
}

/**
 * Crisp vector presence indicator 100% matching Desktop `Avatar.tsx` (`PresenceBadge`):
 * - `DO_NOT_DISTURB`: red circle (#D83931) with white rounded horizontal bar.
 * - `INVISIBLE`: muted gray hollow ring (#8F959E).
 * - `ONLINE` / `BUSY` / `AWAY`: solid colored circle (#2EA121 / #F54A45 / #FF8800).
 */
@Composable
fun PresenceBadge(
    presence: FfiPresenceStatus,
    modifier: Modifier = Modifier,
    size: Dp = 10.dp,
) {
    Canvas(modifier = modifier.size(size)) {
        val scale = this.size.minDimension / 16f
        val center = Offset(this.size.width / 2f, this.size.height / 2f)
        when (presence) {
            FfiPresenceStatus.DO_NOT_DISTURB -> {
                drawCircle(color = StatusDnd, radius = 8f * scale, center = center)
                drawRoundRect(
                    color = Color.White,
                    topLeft = Offset(center.x - 4.8f * scale, center.y - 1.4f * scale),
                    size = Size(width = 9.6f * scale, height = 2.8f * scale),
                    cornerRadius = CornerRadius(1.4f * scale, 1.4f * scale),
                )
            }

            FfiPresenceStatus.INVISIBLE -> {
                drawCircle(
                    color = StatusInvisible,
                    radius = 6f * scale,
                    center = center,
                    style = Stroke(width = 2.4f * scale),
                )
            }

            FfiPresenceStatus.ONLINE -> {
                drawCircle(color = StatusOnline, radius = 8f * scale, center = center)
            }

            FfiPresenceStatus.BUSY -> {
                drawCircle(color = StatusBusy, radius = 8f * scale, center = center)
            }

            FfiPresenceStatus.AWAY -> {
                drawCircle(color = StatusAway, radius = 8f * scale, center = center)
            }
        }
    }
}

private val GRAYSCALE_FILTER = ColorFilter.colorMatrix(
    ColorMatrix().apply { setToSaturation(0f) },
)

fun avatarColorFor(seed: String): Color {
    if (seed.isEmpty()) return AvatarPalette.first()
    val idx = abs(seed.hashCode()) % AvatarPalette.size
    return AvatarPalette[idx]
}

fun initialFor(name: String): String {
    val clean = name.trim()
    if (clean.isEmpty()) return "LM"
    // Match Desktop `initialsOf`: Chinese 2-4 char names show the last 2 characters cleanly.
    if (clean.length in 2..4 && clean.all { it in '\u4E00'..'\u9FA5' }) {
        return clean.takeLast(2)
    }
    val parts = clean.split(Regex("\\s+")).filter { it.isNotEmpty() }
    if (parts.size >= 2) {
        return "${parts[0].first()}${parts[1].first()}".uppercase(Locale.US)
    }
    return clean.take(2).uppercase(Locale.US)
}

fun formatBytes(bytes: Long): String {
    if (bytes < 1024L) return "$bytes B"
    val kb = bytes / 1024.0
    if (kb < 1024.0) return String.format(Locale.US, "%.1f KB", kb)
    val mb = kb / 1024.0
    if (mb < 1024.0) return String.format(Locale.US, "%.1f MB", mb)
    val gb = mb / 1024.0
    return String.format(Locale.US, "%.2f GB", gb)
}

private val CLOCK_FORMATTER: DateTimeFormatter = DateTimeFormatter.ofPattern("HH:mm")
private val MONTH_DAY_FORMATTER: DateTimeFormatter = DateTimeFormatter.ofPattern("MM/dd")
private val FULL_DATE_FORMATTER: DateTimeFormatter = DateTimeFormatter.ofPattern("yyyy/MM/dd")
private val DIVIDER_SAME_YEAR_FORMATTER: DateTimeFormatter = DateTimeFormatter.ofPattern("M月d日")
private val DIVIDER_FULL_FORMATTER: DateTimeFormatter = DateTimeFormatter.ofPattern("yyyy年M月d日")

fun formatShortTime(timestampMs: Long): String {
    if (timestampMs <= 0L) return ""
    val zone = ZoneId.systemDefault()
    val today = LocalDate.now(zone)
    val dt = Instant.ofEpochMilli(timestampMs).atZone(zone)
    val date = dt.toLocalDate()
    val formatter = when {
        date == today -> CLOCK_FORMATTER
        date.year == today.year -> MONTH_DAY_FORMATTER
        else -> FULL_DATE_FORMATTER
    }
    return dt.format(formatter)
}

fun formatClockTime(timestampMs: Long): String {
    if (timestampMs <= 0L) return ""
    return Instant.ofEpochMilli(timestampMs).atZone(ZoneId.systemDefault()).format(CLOCK_FORMATTER)
}

fun formatDateDivider(timestampMs: Long): String {
    val zone = ZoneId.systemDefault()
    val today = LocalDate.now(zone)
    val date = Instant.ofEpochMilli(timestampMs).atZone(zone).toLocalDate()
    return when (date) {
        today -> "今天"
        today.minusDays(1) -> "昨天"
        else -> date.format(if (date.year == today.year) DIVIDER_SAME_YEAR_FORMATTER else DIVIDER_FULL_FORMATTER)
    }
}

fun isSameCalendarDay(aMs: Long, bMs: Long): Boolean {
    val zone = ZoneId.systemDefault()
    return Instant.ofEpochMilli(aMs).atZone(zone).toLocalDate() ==
        Instant.ofEpochMilli(bMs).atZone(zone).toLocalDate()
}

@Composable
fun AvatarBadge(
    name: String,
    seed: String,
    modifier: Modifier = Modifier,
    size: Dp = 44.dp,
    isSelfDeviceChat: Boolean = false,
    isGroup: Boolean = false,
    avatarHash: String? = null,
    showPresenceDot: Boolean = false,
    isOnline: Boolean = false,
    presence: FfiPresenceStatus = FfiPresenceStatus.ONLINE,
    badgeBorderColor: Color = MaterialTheme.colorScheme.surface,
) {
    val normalizedHash = avatarHash?.trim()?.takeIf { it.isNotEmpty() }
    var avatarBitmap by remember(normalizedHash, isSelfDeviceChat, isGroup) {
        mutableStateOf<Bitmap?>(null)
    }

    LaunchedEffect(normalizedHash, isSelfDeviceChat, isGroup) {
        if (isSelfDeviceChat || isGroup || normalizedHash == null) {
            avatarBitmap = null
            return@LaunchedEffect
        }
        val path = ReteEngineHolder.resolveCasFilePath(normalizedHash)
        avatarBitmap = if (path != null) {
            withContext(Dispatchers.IO) {
                SafeBitmapLoader.loadThumbnail(path, maxDimPx = 256)
            }
        } else {
            null
        }
    }

    val isDarkSurface = MaterialTheme.colorScheme.surface.luminance() < 0.5f
    // Match Desktop `Avatar.tsx`: offline or invisible users softly gray out without a badge dot.
    val isGrayedOut = !isSelfDeviceChat && !isGroup && (!isOnline || presence == FfiPresenceStatus.INVISIBLE)
    val showActiveBadge = showPresenceDot && !isGrayedOut

    val bgColor = when {
        isSelfDeviceChat -> MaterialTheme.colorScheme.primary
        isGroup -> Color(0xFF0097A7)
        isGrayedOut -> if (isDarkSurface) Color(0xFF5F6368) else Color(0xFF9AA0A6)
        else -> avatarColorFor(seed)
    }
    val fgColor = when {
        isSelfDeviceChat -> MaterialTheme.colorScheme.onPrimary
        isGrayedOut && isDarkSurface -> Color(0xFFE5E7EB)
        else -> Color.White
    }

    val badgeSize = (size * 0.28f).coerceIn(10.dp, 15.dp)
    val cutoutPad = 2.dp
    val loadedBmp = avatarBitmap

    Box(modifier = modifier.size(size)) {
        Box(
            modifier = Modifier
                .size(size)
                .clip(CircleShape)
                .background(if (loadedBmp != null) MaterialTheme.colorScheme.surface else bgColor),
            contentAlignment = Alignment.Center,
        ) {
            when {
                loadedBmp != null -> {
                    val img = remember(loadedBmp) { loadedBmp.asImageBitmap() }
                    Image(
                        bitmap = img,
                        contentDescription = name,
                        contentScale = ContentScale.Crop,
                        colorFilter = if (isGrayedOut) GRAYSCALE_FILTER else null,
                        modifier = Modifier
                            .size(size)
                            .clip(CircleShape)
                            .alpha(if (isGrayedOut) 0.75f else 1f),
                    )
                }

                isSelfDeviceChat -> Icon(
                    imageVector = Icons.Rounded.Devices,
                    contentDescription = null,
                    tint = fgColor,
                    modifier = Modifier.size(size * 0.50f),
                )

                isGroup -> Icon(
                    imageVector = Icons.Rounded.Groups,
                    contentDescription = null,
                    tint = fgColor,
                    modifier = Modifier.size(size * 0.52f),
                )

                else -> Text(
                    text = initialFor(name),
                    color = fgColor,
                    fontWeight = FontWeight.Medium,
                    fontSize = (size.value * 0.34f).coerceIn(11f, 20f).sp,
                    maxLines = 1,
                )
            }
        }
        if (showActiveBadge) {
            Box(
                modifier = Modifier
                    .align(Alignment.BottomEnd)
                    .size(badgeSize + cutoutPad * 2)
                    .clip(CircleShape)
                    .background(badgeBorderColor),
                contentAlignment = Alignment.Center,
            ) {
                PresenceBadge(presence = presence, size = badgeSize)
            }
        }
    }
}

@Composable
fun RouteChip(
    routeKind: FfiRouteKind,
    label: String? = null,
    modifier: Modifier = Modifier,
) {
    if (routeKind == FfiRouteKind.OFFLINE) return
    val colors = MaterialTheme.reteColors
    val isDirect = routeKind == FfiRouteKind.DIRECT
    val bg = if (isDirect) colors.routeDirectBg else colors.routeRelayBg
    val fg = if (isDirect) colors.routeDirectFg else colors.routeRelayFg
    val icon = if (isDirect) Icons.Rounded.Lan else Icons.Rounded.Hub
    val text = label ?: if (isDirect) "直连" else "中继"

    Surface(
        modifier = modifier,
        shape = RoundedCornerShape(6.dp),
        color = bg,
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = fg,
                modifier = Modifier.size(11.dp),
            )
            Text(
                text = text,
                color = fg,
                style = MaterialTheme.typography.labelSmall,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
fun DeviceTypeBadge(deviceType: FfiDeviceType, modifier: Modifier = Modifier) {
    val icon = if (deviceType == FfiDeviceType.DESKTOP) {
        Icons.Rounded.Computer
    } else {
        Icons.Rounded.Smartphone
    }
    val text = if (deviceType == FfiDeviceType.DESKTOP) "电脑" else "手机"
    Row(
        modifier = modifier,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.size(13.dp),
        )
        Text(
            text = text,
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
        )
    }
}

@Composable
fun SectionCard(
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    Surface(
        modifier = modifier.fillMaxWidth(),
        shape = RoundedCornerShape(14.dp),
        color = MaterialTheme.colorScheme.surface,
        border = BorderStroke(0.5.dp, MaterialTheme.colorScheme.outlineVariant),
    ) {
        content()
    }
}

/**
 * High-contrast warm neutral switch palette for Rete cards in both light and dark themes.
 * Avoids Material 3's default `outline` / `surfaceContainerHighest` pairing, which blends into
 * `WarmSurface` / `DarkSurface` when `outline` is tuned as a delicate hairline border.
 */
object ReteSwitchTokens {
    val LightUncheckedTrack = Color(0xFFDDD9D2)
    val LightUncheckedBorder = Color(0xFF948E84)
    val LightUncheckedThumb = Color(0xFF6B665F)

    val DarkUncheckedTrack = Color(0xFF363430)
    val DarkUncheckedBorder = Color(0xFF736D64)
    val DarkUncheckedThumb = Color(0xFFC8C2B8)
}

@Composable
fun reteSwitchColors(): SwitchColors {
    val cs = MaterialTheme.colorScheme
    val isDark = cs.surface.luminance() < 0.5f
    val uncheckedTrack = if (isDark) ReteSwitchTokens.DarkUncheckedTrack else ReteSwitchTokens.LightUncheckedTrack
    val uncheckedBorder = if (isDark) ReteSwitchTokens.DarkUncheckedBorder else ReteSwitchTokens.LightUncheckedBorder
    val uncheckedThumb = if (isDark) ReteSwitchTokens.DarkUncheckedThumb else ReteSwitchTokens.LightUncheckedThumb
    return SwitchDefaults.colors(
        checkedThumbColor = cs.onPrimary,
        checkedTrackColor = cs.primary,
        checkedBorderColor = cs.primary,
        uncheckedThumbColor = uncheckedThumb,
        uncheckedTrackColor = uncheckedTrack,
        uncheckedBorderColor = uncheckedBorder,
        disabledCheckedThumbColor = cs.onPrimary.copy(alpha = 0.72f),
        disabledCheckedTrackColor = cs.primary.copy(alpha = 0.42f),
        disabledCheckedBorderColor = Color.Transparent,
        disabledUncheckedThumbColor = uncheckedThumb.copy(alpha = 0.5f),
        disabledUncheckedTrackColor = uncheckedTrack.copy(alpha = 0.5f),
        disabledUncheckedBorderColor = uncheckedBorder.copy(alpha = 0.5f),
    )
}

@Composable
fun EmptyStateView(
    icon: ImageVector,
    title: String,
    subtitle: String,
    modifier: Modifier = Modifier,
    action: (@Composable () -> Unit)? = null,
) {
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 32.dp, vertical = 48.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Surface(
            shape = CircleShape,
            color = MaterialTheme.colorScheme.surfaceVariant,
            modifier = Modifier.size(64.dp),
        ) {
            Box(contentAlignment = Alignment.Center) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(28.dp),
                )
            }
        }
        Spacer(modifier = Modifier.height(16.dp))
        Text(
            text = title,
            style = MaterialTheme.typography.titleMedium,
            color = MaterialTheme.colorScheme.onSurface,
            textAlign = TextAlign.Center,
        )
        Spacer(modifier = Modifier.height(6.dp))
        Text(
            text = subtitle,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
        if (action != null) {
            Spacer(modifier = Modifier.height(16.dp))
            action()
        }
    }
}

@Composable
fun UnreadBadge(
    count: Long,
    modifier: Modifier = Modifier,
    isMuted: Boolean = false,
) {
    if (count <= 0L) return
    val text = if (count > 99L) "99+" else count.toString()
    Surface(
        modifier = modifier,
        shape = CircleShape,
        color = if (isMuted) {
            MaterialTheme.colorScheme.surfaceVariant
        } else {
            MaterialTheme.colorScheme.primary
        },
    ) {
        Box(
            modifier = Modifier
                .defaultMinSize(minWidth = 18.dp, minHeight = 18.dp)
                .padding(horizontal = 5.dp, vertical = 1.dp),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = text,
                color = if (isMuted) {
                    MaterialTheme.colorScheme.onSurfaceVariant
                } else {
                    MaterialTheme.colorScheme.onPrimary
                },
                style = MaterialTheme.typography.labelSmall,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
            )
        }
    }
}

fun shortHexId(id: String?): String {
    if (id.isNullOrBlank()) return "—"
    return if (id.length <= 16) id else "${id.take(6)}…${id.takeLast(6)}"
}
