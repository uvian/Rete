package com.limes.android.ui.components

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.net.Uri
import android.util.LruCache
import androidx.exifinterface.media.ExifInterface
import com.limes.android.core.FileUriHelper
import java.io.ByteArrayOutputStream
import java.io.File
import kotlin.math.max
import kotlin.math.min

/**
 * Pure rotation/mirror specification derived from EXIF orientation tag values.
 * Kept Android-free so every orientation branch can be verified by JVM unit tests.
 */
internal data class ExifTransformSpec(
    val rotationDegrees: Float = 0f,
    val flipHorizontal: Boolean = false,
    val flipVertical: Boolean = false,
) {
    val isIdentity: Boolean
        get() = rotationDegrees == 0f && !flipHorizontal && !flipVertical
}

/**
 * Computed pan bounds (in pixels) for an image rendered with `ContentScale.Fit` inside a viewport.
 */
internal data class PanBounds(
    val maxOffsetX: Float,
    val maxOffsetY: Float,
)

/**
 * Offline, memory-bounded bitmap decoder with power-of-two `inSampleSize`, EXIF orientation
 * correction, thumbnail `LruCache`, and single-step OOM retry.
 */
object SafeBitmapLoader {
    const val THUMBNAIL_MAX_DIM_PX = 720
    const val VIEWER_MAX_DIM_PX = 2048
    const val AVATAR_MAX_DIM_PX = 512
    const val MAX_AVATAR_BYTES = 512 * 1024

    private val maxCacheBytes: Int = run {
        val maxMemKb = (Runtime.getRuntime().maxMemory() / 1024L).toInt().coerceAtLeast(16 * 1024)
        // Use at most 1/8 of heap, clamped to [4 MB, 24 MB].
        val targetBytes = (maxMemKb / 8).coerceIn(4 * 1024, 24 * 1024) * 1024
        targetBytes
    }

    private val thumbnailCache = object : LruCache<String, Bitmap>(maxCacheBytes) {
        override fun sizeOf(key: String, value: Bitmap): Int =
            value.byteCount.coerceAtLeast(1)
    }

    /**
     * Loads a sampled, EXIF-corrected chat thumbnail (capped at [maxDimPx], default 720px) backed
     * by an in-memory [LruCache]. Call on a background dispatcher (`Dispatchers.IO`).
     */
    fun loadThumbnail(filePath: String, maxDimPx: Int = THUMBNAIL_MAX_DIM_PX): Bitmap? {
        val safeMaxDim = maxDimPx.coerceIn(64, THUMBNAIL_MAX_DIM_PX)
        val file = File(filePath)
        if (!file.exists() || !file.isFile) return null
        val cacheKey = buildCacheKey(file, safeMaxDim)
        synchronized(thumbnailCache) {
            thumbnailCache.get(cacheKey)?.takeIf { !it.isRecycled }?.let { return it }
        }
        val decoded = decodeSampledWithExif(filePath, safeMaxDim) ?: return null
        if (decoded.byteCount <= maxCacheBytes / 4) {
            synchronized(thumbnailCache) {
                thumbnailCache.put(cacheKey, decoded)
            }
        }
        return decoded
    }

    /**
     * Loads a sampled, EXIF-corrected bitmap for fullscreen viewing (capped at [maxDimPx],
     * default 2048px) without evicting chat thumbnails from the LRU cache.
     */
    fun loadViewerBitmap(filePath: String, maxDimPx: Int = VIEWER_MAX_DIM_PX): Bitmap? {
        val safeMaxDim = maxDimPx.coerceIn(256, VIEWER_MAX_DIM_PX)
        val file = File(filePath)
        if (!file.exists() || !file.isFile) return null
        return decodeSampledWithExif(filePath, safeMaxDim)
    }

    /**
     * Clears cached thumbnail references (does not recycle bitmaps that may still be drawn).
     */
    fun clearThumbnailCache() {
        synchronized(thumbnailCache) {
            thumbnailCache.evictAll()
        }
    }

    internal fun buildCacheKey(file: File, maxDimPx: Int): String =
        "${file.absolutePath}|$maxDimPx|${file.lastModified()}|${file.length()}"

    /**
     * Returns the smallest power-of-two `inSampleSize >= 1` such that `ceil(max(w, h) / sample)`
     * fits within [maxDimPx] (or close to it without overshrinking). Returns `1` for invalid inputs.
     */
    internal fun calculateInSampleSize(rawWidth: Int, rawHeight: Int, maxDimPx: Int): Int {
        if (rawWidth <= 0 || rawHeight <= 0 || maxDimPx <= 0) return 1
        var sample = 1
        val maxEdge = max(rawWidth, rawHeight)
        while (sample < (Int.MAX_VALUE / 2) && (maxEdge / sample) > maxDimPx) {
            sample *= 2
        }
        return sample
    }

    internal fun exifOrientationToTransform(orientation: Int): ExifTransformSpec = when (orientation) {
        ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> ExifTransformSpec(flipHorizontal = true)
        ExifInterface.ORIENTATION_ROTATE_180 -> ExifTransformSpec(rotationDegrees = 180f)
        ExifInterface.ORIENTATION_FLIP_VERTICAL -> ExifTransformSpec(flipVertical = true)
        ExifInterface.ORIENTATION_TRANSPOSE -> ExifTransformSpec(rotationDegrees = 90f, flipHorizontal = true)
        ExifInterface.ORIENTATION_ROTATE_90 -> ExifTransformSpec(rotationDegrees = 90f)
        ExifInterface.ORIENTATION_TRANSVERSE -> ExifTransformSpec(rotationDegrees = 270f, flipHorizontal = true)
        ExifInterface.ORIENTATION_ROTATE_270 -> ExifTransformSpec(rotationDegrees = 270f)
        else -> ExifTransformSpec()
    }

    internal fun computePanBounds(
        imageWidth: Int,
        imageHeight: Int,
        viewportWidth: Float,
        viewportHeight: Float,
        scale: Float,
    ): PanBounds {
        if (imageWidth <= 0 || imageHeight <= 0 || viewportWidth <= 0f || viewportHeight <= 0f || scale <= 1f) {
            return PanBounds(0f, 0f)
        }
        val fitScale = min(viewportWidth / imageWidth.toFloat(), viewportHeight / imageHeight.toFloat())
        val renderedWidth = imageWidth * fitScale * scale
        val renderedHeight = imageHeight * fitScale * scale
        return PanBounds(
            maxOffsetX = max(0f, (renderedWidth - viewportWidth) / 2f),
            maxOffsetY = max(0f, (renderedHeight - viewportHeight) / 2f),
        )
    }

    internal fun clampPanOffset(
        x: Float,
        y: Float,
        bounds: PanBounds,
    ): Pair<Float, Float> = (
        x.coerceIn(-bounds.maxOffsetX, bounds.maxOffsetX) to
            y.coerceIn(-bounds.maxOffsetY, bounds.maxOffsetY)
        )

    private fun decodeSampledWithExif(filePath: String, maxDimPx: Int): Bitmap? {
        val boundsOpts = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        runCatching { BitmapFactory.decodeFile(filePath, boundsOpts) }.getOrNull()
        val rawW = boundsOpts.outWidth
        val rawH = boundsOpts.outHeight
        if (rawW <= 0 || rawH <= 0) return null

        val orientation = readExifOrientation(filePath)
        val transform = exifOrientationToTransform(orientation)
        var sample = calculateInSampleSize(rawW, rawH, maxDimPx)

        // Attempt decode, backing off by 2x sample once if the device runs tight on heap.
        for (attempt in 0..1) {
            val decodeOpts = BitmapFactory.Options().apply {
                inSampleSize = sample
                inPreferredConfig = Bitmap.Config.ARGB_8888
            }
            val rawBitmap = try {
                BitmapFactory.decodeFile(filePath, decodeOpts)
            } catch (_: OutOfMemoryError) {
                sample = (sample * 2).coerceAtMost(64)
                continue
            } catch (_: Throwable) {
                return null
            } ?: return null

            return applyTransformAndCap(rawBitmap, transform, maxDimPx)
        }
        return null
    }

    private fun readExifOrientation(filePath: String): Int = runCatching {
        ExifInterface(filePath).getAttributeInt(
            ExifInterface.TAG_ORIENTATION,
            ExifInterface.ORIENTATION_NORMAL,
        )
    }.getOrDefault(ExifInterface.ORIENTATION_NORMAL)

    private fun applyTransformAndCap(
        source: Bitmap,
        transform: ExifTransformSpec,
        maxDimPx: Int,
    ): Bitmap {
        val srcMax = max(source.width, source.height)
        val needsScale = srcMax > maxDimPx
        if (transform.isIdentity && !needsScale) return source

        val matrix = Matrix()
        if (transform.flipHorizontal) matrix.postScale(-1f, 1f)
        if (transform.flipVertical) matrix.postScale(1f, -1f)
        if (transform.rotationDegrees != 0f) matrix.postRotate(transform.rotationDegrees)
        if (needsScale) {
            val factor = maxDimPx.toFloat() / srcMax.toFloat()
            matrix.postScale(factor, factor)
        }

        return try {
            val transformed = Bitmap.createBitmap(source, 0, 0, source.width, source.height, matrix, true)
            if (transformed !== source) {
                source.recycle()
            }
            transformed
        } catch (_: OutOfMemoryError) {
            source
        } catch (_: Throwable) {
            source
        }
    }

    /**
     * Copies a picked avatar [uri] temporarily, decodes with EXIF orientation correction,
     * scales proportionally to at most [AVATAR_MAX_DIM_PX]x[AVATAR_MAX_DIM_PX], and compresses
     * as JPEG until size <= [MAX_AVATAR_BYTES] (512 KiB). Must be called on `Dispatchers.IO`.
     */
    fun encodeAvatarBytes(context: Context, uri: Uri): Result<ByteArray> = runCatching {
        val tempFile = FileUriHelper.copyUriToCache(context, uri).getOrThrow()
        try {
            val decoded = decodeSampledWithExif(tempFile.absolutePath, AVATAR_MAX_DIM_PX)
                ?: error("无法解析所选头像图片")
            var current = decoded
            val qualitySteps = intArrayOf(88, 78, 66, 54, 42, 32)
            try {
                for (q in qualitySteps) {
                    val out = ByteArrayOutputStream()
                    current.compress(Bitmap.CompressFormat.JPEG, q, out)
                    val bytes = out.toByteArray()
                    if (bytes.isNotEmpty() && bytes.size <= MAX_AVATAR_BYTES) {
                        return@runCatching bytes
                    }
                }
                val w = (current.width * 2 / 3).coerceAtLeast(128)
                val h = (current.height * 2 / 3).coerceAtLeast(128)
                val smaller = Bitmap.createScaledBitmap(current, w, h, true)
                if (smaller !== current) {
                    current.recycle()
                    current = smaller
                }
                val out = ByteArrayOutputStream()
                current.compress(Bitmap.CompressFormat.JPEG, 70, out)
                val bytes = out.toByteArray()
                require(bytes.isNotEmpty() && bytes.size <= MAX_AVATAR_BYTES) {
                    "压缩后头像仍超过 512 KB，请选择其他图片"
                }
                bytes
            } finally {
                if (!current.isRecycled) {
                    current.recycle()
                }
            }
        } finally {
            runCatching { tempFile.delete() }
        }
    }
}
