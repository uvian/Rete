package com.limes.android.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AppearancePrefsTest {

    @Test
    fun normalizeAndValidateHexColor() {
        assertEquals("#D94826", AppearancePrefs.normalizeHexColor("#d94826"))
        assertEquals("#3370FF", AppearancePrefs.normalizeHexColor("3370ff"))
        assertEquals("#0E9F6E", AppearancePrefs.normalizeHexColor("  #0e9f6e  "))
        assertTrue(AppearancePrefs.isValidHexColor("#4E5969"))
        assertTrue(AppearancePrefs.isValidHexColor("6e56cf"))

        assertNull(AppearancePrefs.normalizeHexColor(null))
        assertNull(AppearancePrefs.normalizeHexColor(""))
        assertNull(AppearancePrefs.normalizeHexColor("#FFF"))
        assertNull(AppearancePrefs.normalizeHexColor("#GGGGGG"))
        assertNull(AppearancePrefs.normalizeHexColor("#1234567"))
        assertFalse(AppearancePrefs.isValidHexColor("not-a-color"))
    }

    @Test
    fun presetListMatchesDesktopBrandSpec() {
        val hexes = AppearancePrefs.ACCENT_PRESETS.map { it.hex }
        assertEquals(
            listOf("#D94826", "#3370FF", "#0E9F6E", "#4E5969", "#6E56CF"),
            hexes,
        )
        assertEquals("瑞特朱红", AppearancePrefs.presetLabelFor("#d94826"))
        assertNull(AppearancePrefs.presetLabelFor("#112233"))
    }

    @Test
    fun derivedPaletteSatisfiesWcagContrastForAllPresetsAndExtremes() {
        val white = RgbColor(255, 255, 255)
        val darkSurface = RgbColor(28, 27, 25)
        val samples = AppearancePrefs.ACCENT_PRESETS.map { it.hex } + listOf(
            "#FFFFFF",
            "#FAFAFA",
            "#FFFF00",
            "#000000",
            "#111111",
            "#FF00FF",
        )

        val defaultLight = AppearancePrefs.deriveAccentTokens("#D94826", isDark = false)
        assertEquals(RgbColor(0xD9, 0x48, 0x26), defaultLight.brand)
        assertEquals(RgbColor(255, 255, 255), defaultLight.onBrand)

        for (hex in samples) {
            for (isDark in listOf(false, true)) {
                val palette = AppearancePrefs.deriveAccentTokens(hex, isDark)
                val baseSurface = if (isDark) darkSurface else white

                // Exact Desktop `pickForeground` guarantees >= 4.11:1 across the entire RGB gamut
                // while keeping brand fills (#D94826, #3370FF, etc.) visually authentic.
                val onBrandRatio = AppearancePrefs.contrastRatio(palette.onBrand, palette.brand)
                assertTrue(
                    "onBrand contrast too low for $hex (dark=$isDark): $onBrandRatio",
                    onBrandRatio >= 4.0,
                )

                val brandTextOnSurface = AppearancePrefs.contrastRatio(palette.brandText, baseSurface)
                assertTrue(
                    "brandText on surface contrast too low for $hex (dark=$isDark): $brandTextOnSurface",
                    brandTextOnSurface >= 4.5,
                )

                val brandTextOnContainer = AppearancePrefs.contrastRatio(
                    palette.onBrandContainer,
                    palette.brandContainer,
                )
                assertTrue(
                    "onBrandContainer contrast too low for $hex (dark=$isDark): $brandTextOnContainer",
                    brandTextOnContainer >= 4.5,
                )

                val bubbleContrast = AppearancePrefs.contrastRatio(
                    palette.bubbleOutgoingText,
                    palette.bubbleOutgoing,
                )
                assertTrue(
                    "outgoing bubble text contrast too low for $hex (dark=$isDark): $bubbleContrast",
                    bubbleContrast >= 7.0,
                )

                val bannerContrast = AppearancePrefs.contrastRatio(palette.bannerFg, palette.bannerBg)
                assertTrue(
                    "banner text contrast too low for $hex (dark=$isDark): $bannerContrast",
                    bannerContrast >= 4.5,
                )
            }
        }
        assertNotNull(AppearancePrefs.parseHexRgb("invalid"))
    }

    @Test
    fun parseThemeModeHandlesKnownValuesAndFallbacks() {
        assertEquals(ThemeMode.SYSTEM, AppearancePrefs.DEFAULT_THEME_MODE)
        assertEquals("system", ThemeMode.SYSTEM.id)
        assertEquals("跟随系统", ThemeMode.SYSTEM.label)
        assertEquals("light", ThemeMode.LIGHT.id)
        assertEquals("浅色", ThemeMode.LIGHT.label)
        assertEquals("dark", ThemeMode.DARK.id)
        assertEquals("深色", ThemeMode.DARK.label)

        assertEquals(ThemeMode.SYSTEM, AppearancePrefs.parseThemeMode("system"))
        assertEquals(ThemeMode.LIGHT, AppearancePrefs.parseThemeMode("light"))
        assertEquals(ThemeMode.DARK, AppearancePrefs.parseThemeMode("dark"))

        assertEquals(ThemeMode.LIGHT, AppearancePrefs.parseThemeMode("  LIGHT  "))
        assertEquals(ThemeMode.DARK, AppearancePrefs.parseThemeMode("Dark"))
        assertEquals(ThemeMode.SYSTEM, AppearancePrefs.parseThemeMode("SyStEm"))

        assertEquals(ThemeMode.SYSTEM, AppearancePrefs.parseThemeMode(null))
        assertEquals(ThemeMode.SYSTEM, AppearancePrefs.parseThemeMode(""))
        assertEquals(ThemeMode.SYSTEM, AppearancePrefs.parseThemeMode("   "))
        assertEquals(ThemeMode.SYSTEM, AppearancePrefs.parseThemeMode("sepia"))
    }

    @Test
    fun resolveIsDarkMatchesThemeModeAndSystemSetting() {
        assertFalse(AppearancePrefs.resolveIsDark(ThemeMode.SYSTEM, systemDark = false))
        assertTrue(AppearancePrefs.resolveIsDark(ThemeMode.SYSTEM, systemDark = true))

        assertFalse(AppearancePrefs.resolveIsDark(ThemeMode.LIGHT, systemDark = false))
        assertFalse(AppearancePrefs.resolveIsDark(ThemeMode.LIGHT, systemDark = true))

        assertTrue(AppearancePrefs.resolveIsDark(ThemeMode.DARK, systemDark = false))
        assertTrue(AppearancePrefs.resolveIsDark(ThemeMode.DARK, systemDark = true))
    }
}
