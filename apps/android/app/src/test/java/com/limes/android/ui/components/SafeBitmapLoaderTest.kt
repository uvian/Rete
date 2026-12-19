package com.limes.android.ui.components

import androidx.exifinterface.media.ExifInterface
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class SafeBitmapLoaderTest {

    @Test
    fun calculateInSampleSize_returnsOneWhenAlreadyWithinLimit() {
        assertEquals(1, SafeBitmapLoader.calculateInSampleSize(640, 480, 720))
        assertEquals(1, SafeBitmapLoader.calculateInSampleSize(720, 720, 720))
        assertEquals(1, SafeBitmapLoader.calculateInSampleSize(1920, 1080, 2048))
    }

    @Test
    fun calculateInSampleSize_returnsPowerOfTwoForLargePhotos() {
        // 4000x3000 -> thumb 720: 4000/4=1000 > 720 -> 8 (4000/8=500 <= 720)
        assertEquals(8, SafeBitmapLoader.calculateInSampleSize(4000, 3000, 720))
        // 4000x3000 -> viewer 2048: 4000/1 > 2048 -> 2 (4000/2=2000 <= 2048)
        assertEquals(2, SafeBitmapLoader.calculateInSampleSize(4000, 3000, 2048))
        // 8192x6144 (~50MP) -> viewer 2048: 8192/4=2048 -> 4
        assertEquals(4, SafeBitmapLoader.calculateInSampleSize(8192, 6144, 2048))
        // 12000x9000 -> thumb 720: power of two >= 16
        val sample = SafeBitmapLoader.calculateInSampleSize(12000, 9000, 720)
        assertEquals(32, sample)
        assertEquals(0, sample and (sample - 1))
    }

    @Test
    fun calculateInSampleSize_handlesPortraitAndInvalidInputs() {
        assertEquals(4, SafeBitmapLoader.calculateInSampleSize(1080, 5000, 2048))
        assertEquals(1, SafeBitmapLoader.calculateInSampleSize(0, 1000, 720))
        assertEquals(1, SafeBitmapLoader.calculateInSampleSize(-100, -200, 720))
        assertEquals(1, SafeBitmapLoader.calculateInSampleSize(1000, 1000, 0))
    }

    @Test
    fun exifOrientationToTransform_coversAllEightOrientations() {
        assertTrue(SafeBitmapLoader.exifOrientationToTransform(ExifInterface.ORIENTATION_NORMAL).isIdentity)
        assertTrue(SafeBitmapLoader.exifOrientationToTransform(ExifInterface.ORIENTATION_UNDEFINED).isIdentity)

        val flipH = SafeBitmapLoader.exifOrientationToTransform(ExifInterface.ORIENTATION_FLIP_HORIZONTAL)
        assertEquals(0f, flipH.rotationDegrees, 0.001f)
        assertTrue(flipH.flipHorizontal)
        assertFalse(flipH.flipVertical)

        val rot180 = SafeBitmapLoader.exifOrientationToTransform(ExifInterface.ORIENTATION_ROTATE_180)
        assertEquals(180f, rot180.rotationDegrees, 0.001f)

        val flipV = SafeBitmapLoader.exifOrientationToTransform(ExifInterface.ORIENTATION_FLIP_VERTICAL)
        assertTrue(flipV.flipVertical)

        val transpose = SafeBitmapLoader.exifOrientationToTransform(ExifInterface.ORIENTATION_TRANSPOSE)
        assertEquals(90f, transpose.rotationDegrees, 0.001f)
        assertTrue(transpose.flipHorizontal)

        val rot90 = SafeBitmapLoader.exifOrientationToTransform(ExifInterface.ORIENTATION_ROTATE_90)
        assertEquals(90f, rot90.rotationDegrees, 0.001f)
        assertFalse(rot90.flipHorizontal)

        val transverse = SafeBitmapLoader.exifOrientationToTransform(ExifInterface.ORIENTATION_TRANSVERSE)
        assertEquals(270f, transverse.rotationDegrees, 0.001f)
        assertTrue(transverse.flipHorizontal)

        val rot270 = SafeBitmapLoader.exifOrientationToTransform(ExifInterface.ORIENTATION_ROTATE_270)
        assertEquals(270f, rot270.rotationDegrees, 0.001f)
    }

    @Test
    fun computePanBoundsAndClamp_keepZoomedImageInsideViewport() {
        // Unzoomed image has zero pan range.
        val unzoomed = SafeBitmapLoader.computePanBounds(1600, 900, 1080f, 1920f, 1f)
        assertEquals(0f, unzoomed.maxOffsetX, 0.01f)
        assertEquals(0f, unzoomed.maxOffsetY, 0.01f)

        // Landscape 1600x900 fitted inside 1000x2000 -> fitted size is 1000x562.5.
        // At 2x zoom -> 2000x1125 -> horizontal overflow = (2000-1000)/2 = 500, vertical overflow = 0.
        val bounds = SafeBitmapLoader.computePanBounds(1600, 900, 1000f, 2000f, 2f)
        assertEquals(500f, bounds.maxOffsetX, 0.5f)
        assertEquals(0f, bounds.maxOffsetY, 0.5f)

        val clamped = SafeBitmapLoader.clampPanOffset(999f, -150f, bounds)
        assertEquals(500f, clamped.first, 0.5f)
        assertEquals(0f, clamped.second, 0.5f)

        val clampedNeg = SafeBitmapLoader.clampPanOffset(-800f, 50f, bounds)
        assertEquals(-500f, clampedNeg.first, 0.5f)
        assertEquals(0f, clampedNeg.second, 0.5f)
    }

    @Test
    fun computePanBounds_invalidDimensionsReturnZero() {
        val zero = SafeBitmapLoader.computePanBounds(0, 100, 1080f, 1920f, 3f)
        assertEquals(0f, zero.maxOffsetX, 0.01f)
        assertEquals(0f, zero.maxOffsetY, 0.01f)
    }

    @Test
    fun buildCacheKey_distinguishesResolution() {
        val dummy = File("/tmp/example_photo.jpg")
        assertNotEquals(
            SafeBitmapLoader.buildCacheKey(dummy, SafeBitmapLoader.THUMBNAIL_MAX_DIM_PX),
            SafeBitmapLoader.buildCacheKey(dummy, SafeBitmapLoader.VIEWER_MAX_DIM_PX),
        )
    }
}
