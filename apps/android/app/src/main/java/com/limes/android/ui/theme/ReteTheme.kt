package com.limes.android.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

// Rete unified brand accent: vermilion (#D94826) paired with calm Slate office neutrals.
val ReteVermilion = Color(0xFFD94826)
val ReteVermilionDark = Color(0xFFFF7A59)
val ReteVermilionSoft = Color(0xFFFBEAE5)
val ReteVermilionSoftDark = Color(0xFF3E2019)

val Slate50 = Color(0xFFF8FAFC)
val Slate100 = Color(0xFFF1F5F9)
val Slate200 = Color(0xFFE2E8F0)
val Slate400 = Color(0xFF94A3B8)
val Slate600 = Color(0xFF475569)
val Slate800 = Color(0xFF1E293B)
val Slate900 = Color(0xFF0F172A)
val Slate950 = Color(0xFF0B1120)

val StatusOnline = Color(0xFF16A34A)
val StatusBusy = Color(0xFFDC2626)
val StatusAway = Color(0xFFD97706)
val StatusMuted = Color(0xFF64748B)

private val ReteLightColorScheme = lightColorScheme(
    primary = ReteVermilion,
    onPrimary = Color.White,
    primaryContainer = ReteVermilionSoft,
    onPrimaryContainer = Color(0xFF7A220E),
    secondary = Slate600,
    onSecondary = Color.White,
    secondaryContainer = Slate100,
    onSecondaryContainer = Slate800,
    background = Slate50,
    onBackground = Slate900,
    surface = Color.White,
    onSurface = Slate900,
    surfaceVariant = Slate100,
    onSurfaceVariant = Slate600,
    outline = Slate200,
    outlineVariant = Slate200,
)

private val ReteDarkColorScheme = darkColorScheme(
    primary = ReteVermilionDark,
    onPrimary = Color(0xFF3A0F05),
    primaryContainer = ReteVermilionSoftDark,
    onPrimaryContainer = Color(0xFFFFDBD2),
    secondary = Slate400,
    onSecondary = Slate950,
    secondaryContainer = Slate800,
    onSecondaryContainer = Slate100,
    background = Slate950,
    onBackground = Slate100,
    surface = Slate900,
    onSurface = Slate100,
    surfaceVariant = Slate800,
    onSurfaceVariant = Slate400,
    outline = Color(0xFF334155),
    outlineVariant = Color(0xFF1E293B),
)

@Composable
fun ReteTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    content: @Composable () -> Unit,
) {
    MaterialTheme(
        colorScheme = if (darkTheme) ReteDarkColorScheme else ReteLightColorScheme,
        content = content,
    )
}
