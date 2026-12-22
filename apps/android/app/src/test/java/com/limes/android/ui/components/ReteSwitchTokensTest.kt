package com.limes.android.ui.components

import androidx.compose.ui.graphics.Color
import com.limes.android.ui.theme.DarkSurface
import com.limes.android.ui.theme.WarmSurface
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow

class ReteSwitchTokensTest {

    private fun linearize(channel: Float): Double {
        val c = channel.toDouble()
        return if (c <= 0.04045) c / 12.92 else ((c + 0.055) / 1.055).pow(2.4)
    }

    private fun relativeLuminance(color: Color): Double =
        0.2126 * linearize(color.red) +
            0.7152 * linearize(color.green) +
            0.0722 * linearize(color.blue)

    private fun contrastRatio(a: Color, b: Color): Double {
        val la = relativeLuminance(a)
        val lb = relativeLuminance(b)
        val bright = max(la, lb)
        val dark = min(la, lb)
        return (bright + 0.05) / (dark + 0.05)
    }

    @Test
    fun lightSwitchUncheckedHasClearThreeLayerContrast() {
        val thumbVsTrack = contrastRatio(ReteSwitchTokens.LightUncheckedThumb, ReteSwitchTokens.LightUncheckedTrack)
        val borderVsSurface = contrastRatio(ReteSwitchTokens.LightUncheckedBorder, WarmSurface)
        val thumbVsSurface = contrastRatio(ReteSwitchTokens.LightUncheckedThumb, WarmSurface)
        assertTrue("Light thumb vs track contrast $thumbVsTrack must be >= 3.0", thumbVsTrack >= 3.0)
        assertTrue("Light border vs surface contrast $borderVsSurface must be >= 3.0", borderVsSurface >= 3.0)
        assertTrue("Light thumb vs surface contrast $thumbVsSurface must be >= 3.0", thumbVsSurface >= 3.0)
    }

    @Test
    fun darkSwitchUncheckedHasClearThreeLayerContrast() {
        val thumbVsTrack = contrastRatio(ReteSwitchTokens.DarkUncheckedThumb, ReteSwitchTokens.DarkUncheckedTrack)
        val borderVsSurface = contrastRatio(ReteSwitchTokens.DarkUncheckedBorder, DarkSurface)
        val thumbVsSurface = contrastRatio(ReteSwitchTokens.DarkUncheckedThumb, DarkSurface)
        assertTrue("Dark thumb vs track contrast $thumbVsTrack must be >= 3.0", thumbVsTrack >= 3.0)
        assertTrue("Dark border vs surface contrast $borderVsSurface must be >= 3.0", borderVsSurface >= 3.0)
        assertTrue("Dark thumb vs surface contrast $thumbVsSurface must be >= 3.0", thumbVsSurface >= 3.0)
    }
}
