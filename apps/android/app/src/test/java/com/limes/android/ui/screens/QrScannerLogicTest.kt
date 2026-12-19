package com.limes.android.ui.screens

import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeWriter
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.ByteBuffer
import java.util.EnumMap

class QrScannerLogicTest {

    @Test
    fun extractsTightlyPackedAndReusesBuffer() {
        val src = ByteBuffer.wrap(byteArrayOf(1, 2, 3, 4, 5, 6))
        val reusable = ByteArray(6)
        val extracted = YuvPlaneExtractor.extract(
            source = src,
            width = 3,
            height = 2,
            rowStride = 3,
            pixelStride = 1,
            reusableOut = reusable,
        )
        assertNotNull(extracted)
        assertSame(reusable, extracted!!.data)
        assertEquals(3, extracted.width)
        assertEquals(2, extracted.height)
        assertArrayEquals(byteArrayOf(1, 2, 3, 4, 5, 6), extracted.data)
    }

    @Test
    fun extractsPaddedRowStrideWithUnpaddedHalLastRow() {
        // Snapdragon / MediaTek HAL layout: buffer length = (height - 1) * rowStride + width.
        val width = 4
        val height = 3
        val rowStride = 7
        val raw = ByteArray((height - 1) * rowStride + width) { 0x7F.toByte() }
        val expected = ByteArray(width * height)
        for (r in 0 until height) {
            for (c in 0 until width) {
                val v = (r * 10 + c + 1).toByte()
                raw[r * rowStride + c] = v
                expected[r * width + c] = v
            }
        }
        val buf = ByteBuffer.wrap(raw)
        buf.position(5) // non-zero incoming position must be handled safely
        val extracted = YuvPlaneExtractor.extract(buf, width, height, rowStride, pixelStride = 1)
        assertNotNull(extracted)
        assertArrayEquals(expected, extracted!!.data)
    }

    @Test
    fun extractsInterleavedPixelStrideWithPaddingAndCropRect() {
        val width = 4
        val height = 3
        val pixelStride = 2
        val rowStride = 10
        val raw = ByteArray(height * rowStride) { 0x55.toByte() }
        for (r in 0 until height) {
            for (c in 0 until width) {
                raw[r * rowStride + c * pixelStride] = (r * 10 + c).toByte()
            }
        }
        val extracted = YuvPlaneExtractor.extract(
            source = ByteBuffer.wrap(raw),
            width = width,
            height = height,
            rowStride = rowStride,
            pixelStride = pixelStride,
            cropLeft = 1,
            cropTop = 1,
            cropRight = 4,
            cropBottom = 3,
        )
        assertNotNull(extracted)
        assertEquals(3, extracted!!.width)
        assertEquals(2, extracted.height)
        assertArrayEquals(byteArrayOf(11, 12, 13, 21, 22, 23), extracted.data)
    }

    @Test
    fun rejectsInvalidDimensionsAndEmptyBuffers() {
        val buf = ByteBuffer.wrap(byteArrayOf(1, 2, 3, 4))
        assertNull(YuvPlaneExtractor.extract(buf, 0, 2, 2, 1))
        assertNull(YuvPlaneExtractor.extract(buf, 2, -1, 2, 1))
        assertNull(YuvPlaneExtractor.extract(buf, 2, 2, 0, 1))
        assertNull(YuvPlaneExtractor.extract(buf, 2, 2, 2, 0))
        assertNull(YuvPlaneExtractor.extract(ByteBuffer.allocate(0), 2, 2, 2, 1))
    }

    @Test
    fun decodesRealQrFromStridePaddedYPlaneWithUnpaddedLastRow() {
        val payload = "rete://pair?v=1&uid=0123456789abcdef"
        val matrix = QRCodeWriter().encode(payload, BarcodeFormat.QR_CODE, 220, 220)
        val width = matrix.width
        val height = matrix.height
        val rowStride = width + 37 // odd padding simulating OEM HAL alignment
        val raw = ByteArray((height - 1) * rowStride + width) { 128.toByte() }
        for (y in 0 until height) {
            for (x in 0 until width) {
                raw[y * rowStride + x] = if (matrix.get(x, y)) 16.toByte() else 235.toByte()
            }
        }

        val extracted = YuvPlaneExtractor.extract(
            source = ByteBuffer.wrap(raw),
            width = width,
            height = height,
            rowStride = rowStride,
            pixelStride = 1,
        )
        assertNotNull(extracted)

        val reader = MultiFormatReader().apply {
            setHints(
                EnumMap<DecodeHintType, Any>(DecodeHintType::class.java).apply {
                    put(DecodeHintType.POSSIBLE_FORMATS, listOf(BarcodeFormat.QR_CODE))
                    put(DecodeHintType.TRY_HARDER, true)
                },
            )
        }
        val source = PlanarYUVLuminanceSource(
            extracted!!.data,
            extracted.width,
            extracted.height,
            0,
            0,
            extracted.width,
            extracted.height,
            false,
        )
        val decoded = reader.decodeWithState(BinaryBitmap(HybridBinarizer(source))).text
        assertEquals(payload, decoded)
    }

    @Test
    fun scanDebouncerSuppressesDuplicatesWithinCooldownAndResetsCleanly() {
        var now = 1_000L
        val debouncer = ScanDebouncer(cooldownMs = 1_500L, clockMs = { now })

        assertTrue(debouncer.shouldAccept("qr-a"))
        now = 2_000L
        assertFalse(debouncer.shouldAccept("qr-a"))
        assertTrue(debouncer.shouldAccept("qr-b"))
        now = 3_600L
        assertTrue(debouncer.shouldAccept("qr-b"))
        debouncer.reset()
        assertTrue(debouncer.shouldAccept("qr-b"))
    }
}
