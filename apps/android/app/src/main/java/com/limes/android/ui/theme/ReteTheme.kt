package com.limes.android.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp

// Rete unified brand accent: vermilion (#D94826) paired with calm warm-gray office neutrals.
val ReteVermilion = Color(0xFFD94826)
val ReteVermilionDark = Color(0xFFFF7A59)
val ReteVermilionSoft = Color(0xFFFBEAE5)
val ReteVermilionSoftDark = Color(0xFF3E2019)

// Warm stone neutral scale (light)
val WarmCanvas = Color(0xFFF6F5F2)
val WarmSurface = Color(0xFFFFFFFF)
val WarmSurfaceAlt = Color(0xFFEFEDE8)
val WarmBorder = Color(0xFFE5E2DC)
val WarmBorderSubtle = Color(0xFFECE9E3)
val WarmInk = Color(0xFF1E1D1B)
val WarmInkMuted = Color(0xFF6B665F)

// Warm charcoal neutral scale (dark)
val DarkCanvas = Color(0xFF131312)
val DarkSurface = Color(0xFF1C1B19)
val DarkSurfaceAlt = Color(0xFF262522)
val DarkBorder = Color(0xFF383530)
val DarkBorderSubtle = Color(0xFF2D2B27)
val DarkInk = Color(0xFFF2F0EC)
val DarkInkMuted = Color(0xFFA29C93)

// Semantic status colors
val StatusOnline = Color(0xFF16A34A)
val StatusBusy = Color(0xFFDC2626)
val StatusAway = Color(0xFFD97706)
val StatusDnd = Color(0xFF9333EA)
val StatusMuted = Color(0xFF8A857E)

val RouteDirectBgLight = Color(0xFFE8F6EE)
val RouteDirectFgLight = Color(0xFF15803D)
val RouteDirectBgDark = Color(0xFF153021)
val RouteDirectFgDark = Color(0xFF4ADE80)

val RouteRelayBgLight = Color(0xFFFEF3E2)
val RouteRelayFgLight = Color(0xFFB45309)
val RouteRelayBgDark = Color(0xFF342411)
val RouteRelayFgDark = Color(0xFFFBBF24)

@Immutable
data class ReteExtendedColors(
    val bubbleOutgoing: Color,
    val bubbleOutgoingText: Color,
    val bubbleIncoming: Color,
    val bubbleIncomingBorder: Color,
    val bubbleIncomingText: Color,
    val routeDirectBg: Color,
    val routeDirectFg: Color,
    val routeRelayBg: Color,
    val routeRelayFg: Color,
    val bannerBg: Color,
    val bannerFg: Color,
    val subtleDivider: Color,
    val statusOnlineText: Color,
    val statusAwayText: Color,
    val statusBusyText: Color,
)

private val LightExtendedColors = ReteExtendedColors(
    bubbleOutgoing = Color(0xFFFBECE8),
    bubbleOutgoingText = Color(0xFF261814),
    bubbleIncoming = WarmSurface,
    bubbleIncomingBorder = WarmBorderSubtle,
    bubbleIncomingText = WarmInk,
    routeDirectBg = RouteDirectBgLight,
    routeDirectFg = RouteDirectFgLight,
    routeRelayBg = RouteRelayBgLight,
    routeRelayFg = RouteRelayFgLight,
    bannerBg = Color(0xFFFFF4EE),
    bannerFg = Color(0xFF9A3412),
    subtleDivider = WarmBorderSubtle,
    statusOnlineText = Color(0xFF15803D),
    statusAwayText = Color(0xFFB45309),
    statusBusyText = Color(0xFFB91C1C),
)

private val DarkExtendedColors = ReteExtendedColors(
    bubbleOutgoing = Color(0xFF3E231C),
    bubbleOutgoingText = Color(0xFFFCEBE6),
    bubbleIncoming = Color(0xFF242320),
    bubbleIncomingBorder = DarkBorderSubtle,
    bubbleIncomingText = DarkInk,
    routeDirectBg = RouteDirectBgDark,
    routeDirectFg = RouteDirectFgDark,
    routeRelayBg = RouteRelayBgDark,
    routeRelayFg = RouteRelayFgDark,
    bannerBg = Color(0xFF332018),
    bannerFg = Color(0xFFFDBA9C),
    subtleDivider = DarkBorderSubtle,
    statusOnlineText = Color(0xFF4ADE80),
    statusAwayText = Color(0xFFFBBF24),
    statusBusyText = Color(0xFFF87171),
)

val LocalReteColors = staticCompositionLocalOf { LightExtendedColors }

private val ReteLightColorScheme = lightColorScheme(
    primary = ReteVermilion,
    onPrimary = Color.White,
    primaryContainer = ReteVermilionSoft,
    onPrimaryContainer = Color(0xFF7A220E),
    secondary = WarmInkMuted,
    onSecondary = Color.White,
    secondaryContainer = WarmSurfaceAlt,
    onSecondaryContainer = WarmInk,
    background = WarmCanvas,
    onBackground = WarmInk,
    surface = WarmSurface,
    onSurface = WarmInk,
    surfaceVariant = WarmSurfaceAlt,
    onSurfaceVariant = WarmInkMuted,
    outline = WarmBorder,
    outlineVariant = WarmBorderSubtle,
    error = Color(0xFFDC2626),
    onError = Color.White,
    errorContainer = Color(0xFFFEE2E2),
    onErrorContainer = Color(0xFF991B1B),
)

private val ReteDarkColorScheme = darkColorScheme(
    primary = ReteVermilionDark,
    onPrimary = Color(0xFF3A0F05),
    primaryContainer = ReteVermilionSoftDark,
    onPrimaryContainer = Color(0xFFFFDBD2),
    secondary = DarkInkMuted,
    onSecondary = DarkCanvas,
    secondaryContainer = DarkSurfaceAlt,
    onSecondaryContainer = DarkInk,
    background = DarkCanvas,
    onBackground = DarkInk,
    surface = DarkSurface,
    onSurface = DarkInk,
    surfaceVariant = DarkSurfaceAlt,
    onSurfaceVariant = DarkInkMuted,
    outline = DarkBorder,
    outlineVariant = DarkBorderSubtle,
    error = Color(0xFFF87171),
    onError = Color(0xFF450A0A),
    errorContainer = Color(0xFF451616),
    onErrorContainer = Color(0xFFFECACA),
)

private val ReteTypography = Typography(
    titleLarge = TextStyle(
        fontSize = 20.sp,
        lineHeight = 28.sp,
        fontWeight = FontWeight.SemiBold,
        letterSpacing = (-0.2).sp,
    ),
    titleMedium = TextStyle(
        fontSize = 16.sp,
        lineHeight = 22.sp,
        fontWeight = FontWeight.SemiBold,
    ),
    titleSmall = TextStyle(
        fontSize = 14.sp,
        lineHeight = 20.sp,
        fontWeight = FontWeight.SemiBold,
    ),
    bodyLarge = TextStyle(
        fontSize = 15.sp,
        lineHeight = 22.sp,
        fontWeight = FontWeight.Normal,
    ),
    bodyMedium = TextStyle(
        fontSize = 14.sp,
        lineHeight = 20.sp,
        fontWeight = FontWeight.Normal,
    ),
    bodySmall = TextStyle(
        fontSize = 12.sp,
        lineHeight = 16.sp,
        fontWeight = FontWeight.Normal,
    ),
    labelLarge = TextStyle(
        fontSize = 14.sp,
        lineHeight = 20.sp,
        fontWeight = FontWeight.Medium,
    ),
    labelMedium = TextStyle(
        fontSize = 12.sp,
        lineHeight = 16.sp,
        fontWeight = FontWeight.Medium,
    ),
    labelSmall = TextStyle(
        fontSize = 11.sp,
        lineHeight = 14.sp,
        fontWeight = FontWeight.Medium,
    ),
)

// Calm deterministic avatar tints matching modern enterprise office design.
val AvatarPalette = listOf(
    Color(0xFFD94826),
    Color(0xFF2563EB),
    Color(0xFF0D9488),
    Color(0xFF7C3AED),
    Color(0xFFCA8A04),
    Color(0xFFDB2777),
    Color(0xFF4F46E5),
    Color(0xFF059669),
)

@Composable
fun ReteTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    content: @Composable () -> Unit,
) {
    val extended = if (darkTheme) DarkExtendedColors else LightExtendedColors
    CompositionLocalProvider(LocalReteColors provides extended) {
        MaterialTheme(
            colorScheme = if (darkTheme) ReteDarkColorScheme else ReteLightColorScheme,
            typography = ReteTypography,
            content = content,
        )
    }
}

val MaterialTheme.reteColors: ReteExtendedColors
    @Composable get() = LocalReteColors.current
