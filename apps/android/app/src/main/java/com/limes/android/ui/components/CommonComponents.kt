package com.limes.android.ui.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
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
import androidx.compose.material.icons.rounded.Devices
import androidx.compose.material.icons.rounded.Groups
import androidx.compose.material.icons.rounded.Hub
import androidx.compose.material.icons.rounded.Lan
import androidx.compose.material.icons.rounded.Smartphone
import androidx.compose.material.icons.rounded.Computer
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.limes.android.ffi.FfiDeviceType
import com.limes.android.ffi.FfiPresenceStatus
import com.limes.android.ffi.FfiRouteKind
import com.limes.android.ui.theme.AvatarPalette
import com.limes.android.ui.theme.StatusAway
import com.limes.android.ui.theme.StatusBusy
import com.limes.android.ui.theme.StatusDnd
import com.limes.android.ui.theme.StatusMuted
import com.limes.android.ui.theme.StatusOnline
import com.limes.android.ui.theme.reteColors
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
        FfiPresenceStatus.INVISIBLE -> StatusMuted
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

fun avatarColorFor(seed: String): Color {
    if (seed.isEmpty()) return AvatarPalette.first()
    val idx = abs(seed.hashCode()) % AvatarPalette.size
    return AvatarPalette[idx]
}

fun initialFor(name: String): String {
    val trimmed = name.trim()
    if (trimmed.isEmpty()) return "R"
    return trimmed.first().uppercaseChar().toString()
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
    showPresenceDot: Boolean = false,
    isOnline: Boolean = false,
    presence: FfiPresenceStatus = FfiPresenceStatus.ONLINE,
) {
    val bgColor = when {
        isSelfDeviceChat -> MaterialTheme.colorScheme.primary
        isGroup -> Color(0xFF475569)
        else -> avatarColorFor(seed)
    }

    Box(modifier = modifier.size(size)) {
        Box(
            modifier = Modifier
                .size(size)
                .clip(RoundedCornerShape(12.dp))
                .background(bgColor),
            contentAlignment = Alignment.Center,
        ) {
            when {
                isSelfDeviceChat -> Icon(
                    imageVector = Icons.Rounded.Devices,
                    contentDescription = null,
                    tint = Color.White,
                    modifier = Modifier.size(size * 0.52f),
                )

                isGroup -> Icon(
                    imageVector = Icons.Rounded.Groups,
                    contentDescription = null,
                    tint = Color.White,
                    modifier = Modifier.size(size * 0.55f),
                )

                else -> Text(
                    text = initialFor(name),
                    color = Color.White,
                    fontWeight = FontWeight.SemiBold,
                    fontSize = (size.value * 0.40f).sp,
                )
            }
        }
        if (showPresenceDot) {
            Box(
                modifier = Modifier
                    .size(12.dp)
                    .align(Alignment.BottomEnd)
                    .clip(CircleShape)
                    .background(presenceColor(isOnline, presence))
                    .border(2.dp, MaterialTheme.colorScheme.surface, CircleShape),
            )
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
fun UnreadBadge(count: Long, modifier: Modifier = Modifier) {
    if (count <= 0L) return
    val text = if (count > 99L) "99+" else count.toString()
    Surface(
        modifier = modifier,
        shape = CircleShape,
        color = MaterialTheme.colorScheme.primary,
    ) {
        Box(
            modifier = Modifier
                .defaultMinSize(minWidth = 18.dp, minHeight = 18.dp)
                .padding(horizontal = 5.dp, vertical = 1.dp),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = text,
                color = MaterialTheme.colorScheme.onPrimary,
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
