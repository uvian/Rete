package com.limes.android.core

import android.content.Context
import kotlin.math.pow
import kotlin.math.roundToInt

/**
 * Preset accent swatch aligned with the Desktop client (`appearance.ts`).
 */
data class AccentPreset(
    val id: String,
    val label: String,
    val hex: String,
)

/**
 * Integer RGB color triple (each channel in 0..255). Pure JVM type for unit testing.
 */
data class RgbColor(
    val r: Int,
    val g: Int,
    val b: Int,
) {
    fun toArgbInt(): Int = (0xFF shl 24) or ((r and 0xFF) shl 16) or ((g and 0xFF) shl 8) or (b and 0xFF)

    fun toHex(): String = String.format(
        java.util.Locale.US,
        "#%02X%02X%02X",
        r.coerceIn(0, 255),
        g.coerceIn(0, 255),
        b.coerceIn(0, 255),
    )
}

/**
 * Derived accent tokens ensuring WCAG AA (>= 4.5:1) contrast for text on soft/surface backgrounds.
 */
data class DerivedAccentPalette(
    val brand: RgbColor,
    val onBrand: RgbColor,
    val brandContainer: RgbColor,
    val onBrandContainer: RgbColor,
    val brandText: RgbColor,
    val bubbleOutgoing: RgbColor,
    val bubbleOutgoingText: RgbColor,
    val bannerBg: RgbColor,
    val bannerFg: RgbColor,
)

/**
 * App color theme preference persisted locally (aligned with Desktop appearance settings).
 */
enum class ThemeMode(
    val id: String,
    val label: String,
) {
    SYSTEM("system", "跟随系统"),
    LIGHT("light", "浅色"),
    DARK("dark", "深色"),
}

/**
 * Local appearance preference store (accent color hex & theme mode) matching Desktop `appearance.ts` aesthetics.
 */
object AppearancePrefs {
    private const val PREFS_NAME = "rete_appearance_prefs"
    private const val KEY_ACCENT_HEX = "accent_hex"
    private const val KEY_THEME_MODE = "theme_mode"

    const val DEFAULT_ACCENT_HEX = "#D94826"
    val DEFAULT_THEME_MODE: ThemeMode = ThemeMode.SYSTEM

    val ACCENT_PRESETS: List<AccentPreset> = listOf(
        AccentPreset(id = "rete-vermilion", label = "瑞特朱红", hex = "#D94826"),
        AccentPreset(id = "classic-blue", label = "经典蓝", hex = "#3370FF"),
        AccentPreset(id = "teal-green", label = "青岚绿", hex = "#0E9F6E"),
        AccentPreset(id = "graphite", label = "石墨灰", hex = "#4E5969"),
        AccentPreset(id = "elegant-violet", label = "雅致紫", hex = "#6E56CF"),
    )

    private val HEX_6_REGEX = Regex("^#[0-9a-fA-F]{6}$")

    private fun prefs(context: Context) =
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    fun getAccentHex(context: Context): String {
        val raw = prefs(context).getString(KEY_ACCENT_HEX, DEFAULT_ACCENT_HEX)
        return normalizeHexColor(raw) ?: DEFAULT_ACCENT_HEX
    }

    fun setAccentHex(context: Context, rawHex: String): String {
        val normalized = normalizeHexColor(rawHex) ?: DEFAULT_ACCENT_HEX
        prefs(context).edit().putString(KEY_ACCENT_HEX, normalized).apply()
        return normalized
    }

    fun resetAccentHex(context: Context): String = setAccentHex(context, DEFAULT_ACCENT_HEX)

    fun getThemeMode(context: Context): ThemeMode {
        val raw = prefs(context).getString(KEY_THEME_MODE, DEFAULT_THEME_MODE.id)
        return parseThemeMode(raw)
    }

    fun setThemeMode(context: Context, mode: ThemeMode): ThemeMode {
        prefs(context).edit().putString(KEY_THEME_MODE, mode.id).apply()
        return mode
    }

    fun parseThemeMode(raw: String?): ThemeMode {
        val clean = raw?.trim()?.lowercase(java.util.Locale.US) ?: return DEFAULT_THEME_MODE
        return ThemeMode.entries.firstOrNull { it.id == clean } ?: DEFAULT_THEME_MODE
    }

    fun resolveIsDark(mode: ThemeMode, systemDark: Boolean): Boolean = when (mode) {
        ThemeMode.SYSTEM -> systemDark
        ThemeMode.LIGHT -> false
        ThemeMode.DARK -> true
    }

    fun presetLabelFor(hex: String): String? {
        val normalized = normalizeHexColor(hex) ?: return null
        return ACCENT_PRESETS.firstOrNull { it.hex.equals(normalized, ignoreCase = true) }?.label
    }

    /**
     * Validates and normalizes a 6-digit hex color (accepting optional leading `#`) into `#RRGGBB`.
     */
    fun normalizeHexColor(raw: String?): String? {
        if (raw.isNullOrBlank()) return null
        val trimmed = raw.trim()
        val withHash = if (trimmed.startsWith("#")) trimmed else "#$trimmed"
        if (!HEX_6_REGEX.matches(withHash)) return null
        return withHash.uppercase(java.util.Locale.US)
    }

    fun isValidHexColor(raw: String?): Boolean = normalizeHexColor(raw) != null

    fun parseHexRgb(hex: String?): RgbColor {
        val clean = normalizeHexColor(hex) ?: DEFAULT_ACCENT_HEX
        val r = clean.substring(1, 3).toInt(16)
        val g = clean.substring(3, 5).toInt(16)
        val b = clean.substring(5, 7).toInt(16)
        return RgbColor(r, g, b)
    }

    fun mixRgb(a: RgbColor, b: RgbColor, weightB: Double): RgbColor {
        val w = weightB.coerceIn(0.0, 1.0)
        return RgbColor(
            r = (a.r * (1.0 - w) + b.r * w).roundToInt().coerceIn(0, 255),
            g = (a.g * (1.0 - w) + b.g * w).roundToInt().coerceIn(0, 255),
            b = (a.b * (1.0 - w) + b.b * w).roundToInt().coerceIn(0, 255),
        )
    }

    fun relativeLuminance(rgb: RgbColor): Double {
        fun toLinear(channel: Int): Double {
            val s = channel.coerceIn(0, 255) / 255.0
            return if (s <= 0.03928) s / 12.92 else ((s + 0.055) / 1.055).pow(2.4)
        }
        return 0.2126 * toLinear(rgb.r) + 0.7152 * toLinear(rgb.g) + 0.0722 * toLinear(rgb.b)
    }

    fun contrastRatio(a: RgbColor, b: RgbColor): Double {
        val l1 = relativeLuminance(a)
        val l2 = relativeLuminance(b)
        val lighter = maxOf(l1, l2)
        val darker = minOf(l1, l2)
        return (lighter + 0.05) / (darker + 0.05)
    }

    fun ensureMinContrast(
        fg: RgbColor,
        bg: RgbColor,
        target: RgbColor,
        minRatio: Double,
    ): RgbColor {
        if (contrastRatio(fg, bg) >= minRatio) return fg
        for (step in 1..24) {
            val candidate = mixRgb(fg, target, step / 24.0)
            if (contrastRatio(candidate, bg) >= minRatio) return candidate
        }
        return target
    }

    private fun pickForeground(bg: RgbColor, white: RgbColor, darkInk: RgbColor): RgbColor {
        val whiteContrast = contrastRatio(bg, white)
        val darkContrast = contrastRatio(bg, darkInk)
        return if (whiteContrast >= darkContrast) white else darkInk
    }

    /**
     * Derives calm, WCAG AA accessible light/dark palette tokens from an arbitrary accent hex,
     * mirroring `apps/desktop/src/lib/appearance.ts`.
     */
    fun deriveAccentTokens(accentHex: String, isDark: Boolean): DerivedAccentPalette {
        val base = parseHexRgb(accentHex)
        val white = RgbColor(255, 255, 255)
        val darkInk = RgbColor(30, 29, 27)
        val lightInk = RgbColor(242, 240, 236)
        val darkCanvas = RgbColor(28, 27, 25) // DarkSurface

        return if (isDark) {
            val lifted = mixRgb(base, white, 0.16)
            val brand = ensureMinContrast(lifted, darkCanvas, white, 3.2)
            val container = mixRgb(darkCanvas, base, 0.22)
            val brandText = ensureMinContrast(
                ensureMinContrast(brand, darkCanvas, lightInk, 4.5),
                container,
                lightInk,
                4.5,
            )
            val bubbleOut = mixRgb(darkCanvas, base, 0.24)
            val bubbleOutText = ensureMinContrast(lightInk, bubbleOut, white, 7.0)
            val bannerBg = mixRgb(darkCanvas, base, 0.18)
            val bannerFg = ensureMinContrast(mixRgb(base, white, 0.45), bannerBg, lightInk, 4.5)
            DerivedAccentPalette(
                brand = brand,
                onBrand = pickForeground(brand, white, darkInk),
                brandContainer = container,
                onBrandContainer = brandText,
                brandText = brandText,
                bubbleOutgoing = bubbleOut,
                bubbleOutgoingText = bubbleOutText,
                bannerBg = bannerBg,
                bannerFg = bannerFg,
            )
        } else {
            // Prevent invisible fills when a user picks near-white custom hex.
            val brand = if (contrastRatio(base, white) < 1.35) {
                mixRgb(base, darkInk, 0.35)
            } else {
                base
            }
            val container = mixRgb(white, brand, 0.10)
            val brandText = ensureMinContrast(
                ensureMinContrast(brand, white, darkInk, 4.5),
                container,
                darkInk,
                4.5,
            )
            val bubbleOut = mixRgb(white, brand, 0.12)
            val bubbleOutText = ensureMinContrast(darkInk, bubbleOut, RgbColor(17, 17, 17), 7.0)
            val bannerBg = mixRgb(white, brand, 0.08)
            val bannerFg = ensureMinContrast(mixRgb(brand, darkInk, 0.25), bannerBg, darkInk, 4.5)
            DerivedAccentPalette(
                brand = brand,
                onBrand = pickForeground(brand, white, darkInk),
                brandContainer = container,
                onBrandContainer = brandText,
                brandText = brandText,
                bubbleOutgoing = bubbleOut,
                bubbleOutgoingText = bubbleOutText,
                bannerBg = bannerBg,
                bannerFg = bannerFg,
            )
        }
    }
}
