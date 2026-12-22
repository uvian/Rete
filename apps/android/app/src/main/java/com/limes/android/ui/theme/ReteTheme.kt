package com.limes.android.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
import com.limes.android.core.AppearancePrefs
import com.limes.android.core.RgbColor

// Default Rete brand accent: vermilion (#D94826) paired with calm warm-gray office neutrals.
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

// Semantic presence colors — 100% synced with Desktop (`Avatar.tsx` & `format.ts`)
val StatusOnline = Color(0xFF2EA121)
val StatusBusy = Color(0xFFF54A45)
val StatusAway = Color(0xFFFF8800)
val StatusDnd = Color(0xFFD83931)
val StatusInvisible = Color(0xFF8F959E)
val StatusMuted = Color(0xFF8F959E)

val RouteDirectBgLight = Color(0xFFE8F7EA)
val RouteDirectFgLight = Color(0xFF1D7F14)
val RouteDirectBgDark = Color(0xFF1E3A24)
val RouteDirectFgDark = Color(0xFF6CD368)

val RouteRelayBgLight = Color(0xFFEBF1FF)
val RouteRelayFgLight = Color(0xFF245BDB)
val RouteRelayBgDark = Color(0xFF203354)
val RouteRelayFgDark = Color(0xFF7AA3FF)

private fun RgbColor.toComposeColor(): Color = Color(red = r, green = g, blue = b)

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
    val brandText: Color,
    val statusOnlineText: Color,
    val statusAwayText: Color,
    val statusBusyText: Color,
)

private fun buildExtendedColors(accentHex: String, darkTheme: Boolean): ReteExtendedColors {
    val derived = AppearancePrefs.deriveAccentTokens(accentHex, darkTheme)
    return if (darkTheme) {
        ReteExtendedColors(
            bubbleOutgoing = derived.bubbleOutgoing.toComposeColor(),
            bubbleOutgoingText = derived.bubbleOutgoingText.toComposeColor(),
            bubbleIncoming = Color(0xFF242320),
            bubbleIncomingBorder = DarkBorderSubtle,
            bubbleIncomingText = DarkInk,
            routeDirectBg = RouteDirectBgDark,
            routeDirectFg = RouteDirectFgDark,
            routeRelayBg = RouteRelayBgDark,
            routeRelayFg = RouteRelayFgDark,
            bannerBg = derived.bannerBg.toComposeColor(),
            bannerFg = derived.bannerFg.toComposeColor(),
            subtleDivider = DarkBorderSubtle,
            brandText = derived.brandText.toComposeColor(),
            statusOnlineText = Color(0xFF6CD368),
            statusAwayText = Color(0xFFFFB156),
            statusBusyText = Color(0xFFFF827D),
        )
    } else {
        ReteExtendedColors(
            bubbleOutgoing = derived.bubbleOutgoing.toComposeColor(),
            bubbleOutgoingText = derived.bubbleOutgoingText.toComposeColor(),
            bubbleIncoming = WarmSurface,
            bubbleIncomingBorder = WarmBorderSubtle,
            bubbleIncomingText = WarmInk,
            routeDirectBg = RouteDirectBgLight,
            routeDirectFg = RouteDirectFgLight,
            routeRelayBg = RouteRelayBgLight,
            routeRelayFg = RouteRelayFgLight,
            bannerBg = derived.bannerBg.toComposeColor(),
            bannerFg = derived.bannerFg.toComposeColor(),
            subtleDivider = WarmBorderSubtle,
            brandText = derived.brandText.toComposeColor(),
            statusOnlineText = Color(0xFF1D7F14),
            statusAwayText = Color(0xFFC86600),
            statusBusyText = Color(0xFFD83931),
        )
    }
}

private val DefaultLightExtendedColors = buildExtendedColors(AppearancePrefs.DEFAULT_ACCENT_HEX, darkTheme = false)

val LocalReteColors = staticCompositionLocalOf { DefaultLightExtendedColors }

private fun buildColorScheme(accentHex: String, darkTheme: Boolean) = run {
    val derived = AppearancePrefs.deriveAccentTokens(accentHex, darkTheme)
    if (darkTheme) {
        darkColorScheme(
            primary = derived.brand.toComposeColor(),
            onPrimary = derived.onBrand.toComposeColor(),
            primaryContainer = derived.brandContainer.toComposeColor(),
            onPrimaryContainer = derived.onBrandContainer.toComposeColor(),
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
            surfaceContainerLowest = DarkCanvas,
            surfaceContainerLow = Color(0xFF181715),
            surfaceContainer = DarkSurface,
            surfaceContainerHigh = Color(0xFF23221F),
            surfaceContainerHighest = Color(0xFF312F2B),
            outline = DarkBorder,
            outlineVariant = DarkBorderSubtle,
            error = Color(0xFFFF827D),
            onError = Color(0xFF450A0A),
            errorContainer = Color(0xFF422325),
            onErrorContainer = Color(0xFFFECACA),
        )
    } else {
        lightColorScheme(
            primary = derived.brand.toComposeColor(),
            onPrimary = derived.onBrand.toComposeColor(),
            primaryContainer = derived.brandContainer.toComposeColor(),
            onPrimaryContainer = derived.onBrandContainer.toComposeColor(),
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
            surfaceContainerLowest = WarmSurface,
            surfaceContainerLow = Color(0xFFF9F8F6),
            surfaceContainer = WarmCanvas,
            surfaceContainerHigh = WarmSurfaceAlt,
            surfaceContainerHighest = Color(0xFFE3DFD8),
            outline = WarmBorder,
            outlineVariant = WarmBorderSubtle,
            error = Color(0xFFD83931),
            onError = Color.White,
            errorContainer = Color(0xFFFEECEB),
            onErrorContainer = Color(0xFF991B1B),
        )
    }
}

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

// Calm deterministic corporate avatar palette aligned with Desktop (`Avatar.tsx`).
val AvatarPalette = listOf(
    Color(0xFF3370FF),
    Color(0xFF00A870),
    Color(0xFF0097A7),
    Color(0xFFE37318),
    Color(0xFF4E5969),
)

@Composable
fun ReteTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    accentHex: String = AppearancePrefs.DEFAULT_ACCENT_HEX,
    content: @Composable () -> Unit,
) {
    val extended = remember(accentHex, darkTheme) { buildExtendedColors(accentHex, darkTheme) }
    val colorScheme = remember(accentHex, darkTheme) { buildColorScheme(accentHex, darkTheme) }
    CompositionLocalProvider(LocalReteColors provides extended) {
        MaterialTheme(
            colorScheme = colorScheme,
            typography = ReteTypography,
            content = content,
        )
    }
}

val MaterialTheme.reteColors: ReteExtendedColors
    @Composable get() = LocalReteColors.current
