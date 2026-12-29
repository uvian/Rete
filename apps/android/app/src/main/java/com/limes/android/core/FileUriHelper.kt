package com.limes.android.core

import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Matrix
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.StatFs
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import androidx.exifinterface.media.ExifInterface
import com.limes.android.ui.components.SafeBitmapLoader
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.io.InputStream
import java.io.OutputStream
import java.util.Locale
import java.util.UUID
import kotlin.math.max

internal data class CachedFileEntry(
    val path: String,
    val sizeBytes: Long,
    val lastModifiedMs: Long,
)

internal enum class OutgoingCacheTransferState {
    PENDING_MANUAL,
    QUEUED,
    TRANSFERRING,
    PAUSED,
    DONE,
    FAILED,
    CANCELED,
}

internal data class OutgoingTransferSnapshot(
    val isSend: Boolean,
    val localPath: String,
    val state: OutgoingCacheTransferState,
    val hasRemoteCopy: Boolean,
    val updatedAtMs: Long,
)

internal enum class AndroidTransferCardKind {
    ASK_OFFER,
    ON_DEMAND_SYNC,
    LOCAL_READY,
    REDOWNLOAD,
    OTHER,
}

internal const val DEFAULT_CACHE_FREE_RESERVE_BYTES = 64L * 1024L * 1024L // 64 MiB

private val EXPORT_INVALID_FILENAME_CHARS = Regex("""[\\/:*?"<>|\u0000-\u001F]""")
private val BURN_PROTECTED_PATH_SEGMENTS = setOf("burn_staging", "burn_media")
private val FALLBACK_MIME_TO_EXT = mapOf(
    "application/pdf" to "pdf",
    "text/plain" to "txt",
    "application/msword" to "doc",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document" to "docx",
    "application/vnd.ms-excel" to "xls",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" to "xlsx",
    "application/vnd.ms-powerpoint" to "ppt",
    "application/vnd.openxmlformats-officedocument.presentationml.presentation" to "pptx",
    "application/zip" to "zip",
    "image/png" to "png",
    "image/jpeg" to "jpg",
    "image/webp" to "webp",
    "image/gif" to "gif",
    "image/bmp" to "bmp",
)

/**
 * Pure security check detecting any file path located inside `burn_staging` or `burn_media`.
 * Handles both Unix `/` and Windows `\` separators case-insensitively and avoids partial-name
 * false positives such as `burn_media_notes.pdf`.
 */
internal fun isBurnProtectedLocalPath(filePath: String): Boolean {
    if (filePath.isBlank()) return false
    return filePath
        .replace('\\', '/')
        .split('/')
        .any { segment ->
            val normalized = segment.trim().lowercase(Locale.ROOT)
            normalized in BURN_PROTECTED_PATH_SEGMENTS
        }
}

/**
 * Pure filename & MIME resolver for exporting local files to Downloads or SAF destinations.
 * Sanitizes illegal characters, keeps/derives extension when available, and falls back wildcard
 * or blank MIME types to `application/octet-stream`.
 */
internal fun resolveExportFileNameAndMime(
    preferredFileName: String?,
    fallbackFileName: String,
    guessedMime: String,
    mimeToExtLookup: (String) -> String? = { mime -> FALLBACK_MIME_TO_EXT[mime.lowercase(Locale.ROOT)] },
): Pair<String, String> {
    val safeMime = guessedMime
        .trim()
        .takeIf { it.isNotEmpty() && it != "*/*" }
        ?: "application/octet-stream"
    val rawName = preferredFileName?.takeIf { it.isNotBlank() } ?: fallbackFileName
    val displayName = sanitizeFilenamePure(
        raw = rawName,
        mime = safeMime.takeIf { it != "application/octet-stream" },
        mimeToExtLookup = mimeToExtLookup,
    )
    return displayName to safeMime
}

internal fun sanitizeFilenamePure(
    raw: String,
    mime: String?,
    mimeToExtLookup: (String) -> String? = { m -> FALLBACK_MIME_TO_EXT[m.lowercase(Locale.ROOT)] },
): String {
    val cleaned = raw
        .replace(EXPORT_INVALID_FILENAME_CHARS, "_")
        .trim()
        .trimStart('.')
        .take(120)
        .ifBlank { "file_${System.currentTimeMillis()}" }
    val hasExt = cleaned.contains('.') && cleaned.substringAfterLast('.').length in 1..10
    if (hasExt || mime.isNullOrBlank()) return cleaned
    val ext = mimeToExtLookup(mime)?.trim()?.trimStart('.')
    return if (!ext.isNullOrBlank()) "$cleaned.$ext" else cleaned
}

/**
 * Pure source-file validation before exporting a local file. Rejects blank paths, any path
 * residing in `burn_staging` / `burn_media` (raw or canonical), and non-existent or non-file paths.
 */
internal fun validateExportSourceFile(filePath: String): Result<File> = runCatching {
    require(filePath.isNotBlank()) { "文件路径为空" }
    require(!isBurnProtectedLocalPath(filePath)) { "阅后即焚文件禁止保存到本地" }
    val file = File(filePath)
    val canonical = runCatching { file.canonicalPath }.getOrNull()
    if (canonical != null) {
        require(!isBurnProtectedLocalPath(canonical)) { "阅后即焚文件禁止保存到本地" }
    }
    require(file.exists() && file.isFile) { "文件不存在或已被移动" }
    file
}

internal fun copyStreamWithCancel(input: InputStream, output: OutputStream) {
    val buffer = ByteArray(64 * 1024)
    while (true) {
        if (Thread.currentThread().isInterrupted) {
            throw InterruptedException("文件复制已取消")
        }
        val read = input.read(buffer)
        if (read < 0) break
        if (read > 0) output.write(buffer, 0, read)
    }
    output.flush()
}

/**
 * Pure overflow-safe precheck deciding whether [availableBytes] has room to copy [fileSizeBytes]
 * while keeping at least [reserveBytes] free on disk.
 */
internal fun hasEnoughCacheSpace(
    fileSizeBytes: Long?,
    availableBytes: Long,
    reserveBytes: Long = DEFAULT_CACHE_FREE_RESERVE_BYTES,
): Boolean {
    val safeReserve = reserveBytes.coerceAtLeast(0L)
    if (availableBytes < 0L) return false
    if (fileSizeBytes != null && fileSizeBytes > 0L) {
        if (fileSizeBytes > Long.MAX_VALUE - safeReserve) return false
        return availableBytes >= fileSizeBytes + safeReserve
    }
    return availableBytes >= safeReserve
}

internal fun classifyAndroidTransferCard(
    isSend: Boolean,
    isDone: Boolean,
    isPendingManual: Boolean,
    localPath: String,
    localExists: Boolean,
    isPrompted: Boolean,
    isDismissed: Boolean,
): AndroidTransferCardKind {
    val hasLocalPath = localPath.isNotBlank()
    if (isDone && hasLocalPath && localExists) {
        return AndroidTransferCardKind.LOCAL_READY
    }
    if (!isSend && isDone && !localExists) {
        return AndroidTransferCardKind.REDOWNLOAD
    }
    if (!isSend && isPendingManual) {
        return if (isPrompted || (!isDismissed && hasLocalPath)) {
            AndroidTransferCardKind.ASK_OFFER
        } else {
            AndroidTransferCardKind.ON_DEMAND_SYNC
        }
    }
    return AndroidTransferCardKind.OTHER
}

object FileUriHelper {
    private const val OUTGOING_CACHE_DIR = "outgoing_picks"
    private const val BURN_STAGING_DIR = "burn_staging"
    const val MAX_BURN_IMAGE_INPUT_BYTES = 8L * 1024L * 1024L // 8 MiB
    const val MAX_BURN_IMAGE_WIRE_BYTES = 2_621_440L // 2.5 MiB
    const val DEFAULT_OUTGOING_MAX_AGE_MS = 24L * 60L * 60L * 1000L // 24 hours once remote copy exists
    const val DEFAULT_OUTGOING_UNCLAIMED_MAX_AGE_MS = 7L * 24L * 60L * 60L * 1000L // 7 days safety cap
    const val DEFAULT_OUTGOING_MIN_GRACE_MS = 60L * 60L * 1000L // 1 hour
    const val DEFAULT_OUTGOING_MAX_TOTAL_BYTES = 512L * 1024L * 1024L // 512 MB

    private val IMAGE_EXTENSIONS = setOf("png", "jpg", "jpeg", "webp", "gif", "bmp")

    fun peekDisplayName(context: Context, uri: Uri): String {
        val raw = queryDisplayName(context, uri)
            ?: uri.lastPathSegment?.substringAfterLast('/')
            ?: "共享文件"
        return sanitizeFilename(raw, runCatching { context.contentResolver.getType(uri) }.getOrNull())
    }

    fun copyUriToCache(context: Context, uri: Uri): Result<File> = runCatching {
        if (uri.scheme.equals("file", ignoreCase = true)) {
            val privateDirs = listOfNotNull(
                context.filesDir?.canonicalPath,
                context.cacheDir?.canonicalPath,
                context.applicationInfo?.dataDir,
            )
            val resolvedPath = uri.path?.let { p ->
                runCatching { File(p).canonicalPath }.getOrNull() ?: p
            }
            require(ShareIntentSanitizer.isSafeExternalFilePath(resolvedPath, privateDirs)) {
                "拒绝访问应用私有或受保护路径"
            }
        } else {
            require(uri.scheme.equals("content", ignoreCase = true) && !uri.authority.isNullOrBlank()) {
                "不支持的文件来源"
            }
        }

        val resolver = context.contentResolver
        val rawName = queryDisplayName(context, uri)
            ?: uri.lastPathSegment?.substringAfterLast('/')
            ?: "attachment_${System.currentTimeMillis()}"
        val mime = runCatching { resolver.getType(uri) }.getOrNull()
        val safeName = sanitizeFilename(rawName, mime)
        val targetDir = File(context.cacheDir, OUTGOING_CACHE_DIR).apply { mkdirs() }
        val fileSizeBytes = queryFileSizeBytes(context, uri)
        val availableBytes = runCatching { StatFs(targetDir.absolutePath).availableBytes }.getOrNull()
        if (availableBytes != null && !hasEnoughCacheSpace(fileSizeBytes, availableBytes)) {
            val msg = if (fileSizeBytes != null &&
                fileSizeBytes > 0L &&
                fileSizeBytes <= Long.MAX_VALUE - DEFAULT_CACHE_FREE_RESERVE_BYTES
            ) {
                val neededMb = (fileSizeBytes + DEFAULT_CACHE_FREE_RESERVE_BYTES) / (1024L * 1024L)
                val availMb = (availableBytes.coerceAtLeast(0L)) / (1024L * 1024L)
                "本地存储空间不足（需至少 ${neededMb} MB 可用空间，当前仅剩 ${availMb} MB）"
            } else {
                val reserveMb = DEFAULT_CACHE_FREE_RESERVE_BYTES / (1024L * 1024L)
                val availMb = (availableBytes.coerceAtLeast(0L)) / (1024L * 1024L)
                "本地存储空间不足（需至少预留 ${reserveMb} MB 可用空间，当前仅剩 ${availMb} MB）"
            }
            error(msg)
        }
        val uniqueFile = uniqueChildFile(targetDir, safeName)

        try {
            resolver.openInputStream(uri)?.use { input ->
                FileOutputStream(uniqueFile).use { output ->
                    val buffer = ByteArray(64 * 1024)
                    while (true) {
                        if (Thread.currentThread().isInterrupted) {
                            throw InterruptedException("文件复制已取消")
                        }
                        val read = input.read(buffer)
                        if (read < 0) break
                        if (read > 0) output.write(buffer, 0, read)
                    }
                    output.flush()
                }
            } ?: error("无法读取所选文件")
        } catch (t: Throwable) {
            runCatching { if (uniqueFile.exists()) uniqueFile.delete() }
            throw t
        }

        uniqueFile
    }

    /**
     * Reads a picked burn-after-reading image strictly within [MAX_BURN_IMAGE_INPUT_BYTES] (8 MiB),
     * applies EXIF orientation rotation, flattens alpha onto white, re-encodes to JPEG (stripping
     * all EXIF privacy metadata), and iteratively scales/compresses until `<= maxBytes` (2.5 MiB).
     * Writes to a short-lived private staging file under `cacheDir/burn_staging/` (never
     * `outgoing_picks/`). Callers MUST delete the returned file inside a `finally` block.
     */
    fun prepareBurnImageTempFile(
        context: Context,
        uri: Uri,
        maxBytes: Long = MAX_BURN_IMAGE_WIRE_BYTES,
    ): Result<File> = runCatching {
        validateIncomingUri(context, uri)
        val rawBytes = readUriBytesBounded(context, uri, MAX_BURN_IMAGE_INPUT_BYTES)
        require(rawBytes.isNotEmpty()) { "图片内容为空" }

        val orientation = runCatching {
            ExifInterface(ByteArrayInputStream(rawBytes)).getAttributeInt(
                ExifInterface.TAG_ORIENTATION,
                ExifInterface.ORIENTATION_NORMAL,
            )
        }.getOrDefault(ExifInterface.ORIENTATION_NORMAL)
        val transform = SafeBitmapLoader.exifOrientationToTransform(orientation)

        val boundsOpts = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(rawBytes, 0, rawBytes.size, boundsOpts)
        val rawW = boundsOpts.outWidth
        val rawH = boundsOpts.outHeight
        require(rawW > 0 && rawH > 0) { "无法解析所选图片，请选择 PNG/JPG/WebP/GIF/BMP 格式" }

        val sample = SafeBitmapLoader.calculateInSampleSize(rawW, rawH, SafeBitmapLoader.VIEWER_MAX_DIM_PX)
        val decodeOpts = BitmapFactory.Options().apply {
            inSampleSize = sample
            inPreferredConfig = Bitmap.Config.ARGB_8888
        }
        val decoded = BitmapFactory.decodeByteArray(rawBytes, 0, rawBytes.size, decodeOpts)
            ?: error("无法解码所选图片")

        var working = applyBurnOrientationAndCap(decoded, transform, SafeBitmapLoader.VIEWER_MAX_DIM_PX)
        try {
            if (working.hasAlpha()) {
                val flattened = Bitmap.createBitmap(working.width, working.height, Bitmap.Config.ARGB_8888)
                val canvas = Canvas(flattened)
                canvas.drawColor(Color.WHITE)
                canvas.drawBitmap(working, 0f, 0f, null)
                if (working !== flattened) working.recycle()
                working = flattened
            }

            val encodedBytes = compressBitmapToJpegWithinLimit(working, maxBytes)
            val stagingDir = File(context.cacheDir, BURN_STAGING_DIR).apply { mkdirs() }
            val stagingFile = File(stagingDir, "burn_${UUID.randomUUID()}.jpg")
            try {
                FileOutputStream(stagingFile).use { output ->
                    output.write(encodedBytes)
                    output.flush()
                }
            } catch (t: Throwable) {
                runCatching { if (stagingFile.exists()) stagingFile.delete() }
                throw t
            }
            stagingFile
        } finally {
            if (!working.isRecycled) {
                working.recycle()
            }
        }
    }

    /** Removes any orphaned staging files left in `cacheDir/burn_staging/` after a crash/kill. */
    fun clearBurnStagingCache(context: Context): Int {
        val dir = File(context.cacheDir, BURN_STAGING_DIR)
        if (!dir.exists() || !dir.isDirectory) return 0
        var removed = 0
        dir.listFiles()?.forEach { child ->
            if (child.isFile && runCatching { child.delete() }.getOrDefault(false)) {
                removed++
            }
        }
        return removed
    }

    private fun validateIncomingUri(context: Context, uri: Uri) {
        if (uri.scheme.equals("file", ignoreCase = true)) {
            val privateDirs = listOfNotNull(
                context.filesDir?.canonicalPath,
                context.cacheDir?.canonicalPath,
                context.applicationInfo?.dataDir,
            )
            val resolvedPath = uri.path?.let { p ->
                runCatching { File(p).canonicalPath }.getOrNull() ?: p
            }
            require(ShareIntentSanitizer.isSafeExternalFilePath(resolvedPath, privateDirs)) {
                "拒绝访问应用私有或受保护路径"
            }
        } else {
            require(uri.scheme.equals("content", ignoreCase = true) && !uri.authority.isNullOrBlank()) {
                "不支持的文件来源"
            }
        }
    }

    private fun readUriBytesBounded(context: Context, uri: Uri, maxBytes: Long): ByteArray {
        val stream = context.contentResolver.openInputStream(uri) ?: error("无法读取所选图片")
        return stream.use { input ->
            val out = ByteArrayOutputStream()
            val buffer = ByteArray(32 * 1024)
            var total = 0L
            while (true) {
                if (Thread.currentThread().isInterrupted) {
                    throw InterruptedException("图片读取已取消")
                }
                val read = input.read(buffer)
                if (read < 0) break
                total += read
                require(total <= maxBytes) { "阅后即焚图片不能超过 8 MB" }
                out.write(buffer, 0, read)
            }
            out.toByteArray()
        }
    }

    private fun applyBurnOrientationAndCap(
        source: Bitmap,
        transform: com.limes.android.ui.components.ExifTransformSpec,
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
        val transformed = Bitmap.createBitmap(source, 0, 0, source.width, source.height, matrix, true)
        if (transformed !== source) {
            source.recycle()
        }
        return transformed
    }

    private fun compressBitmapToJpegWithinLimit(initial: Bitmap, maxBytes: Long): ByteArray {
        var current = initial
        var ownedScaled: Bitmap? = null
        try {
            val qualitySchedule = intArrayOf(90, 82, 70, 58, 46)
            for (round in 0 until 5) {
                for (q in qualitySchedule) {
                    val out = ByteArrayOutputStream()
                    check(current.compress(Bitmap.CompressFormat.JPEG, q, out)) { "压缩阅后即焚图片失败" }
                    val bytes = out.toByteArray()
                    if (bytes.isNotEmpty() && bytes.size.toLong() <= maxBytes) {
                        return bytes
                    }
                }
                val nextW = ((current.width * 3) / 4).coerceAtLeast(1)
                val nextH = ((current.height * 3) / 4).coerceAtLeast(1)
                if (nextW == current.width && nextH == current.height) break
                val scaled = Bitmap.createScaledBitmap(current, nextW, nextH, true)
                if (scaled !== current) {
                    if (ownedScaled != null && !ownedScaled.isRecycled) {
                        ownedScaled.recycle()
                    }
                    ownedScaled = scaled
                    current = scaled
                }
            }
            error("阅后即焚图片压缩后仍超过传输上限（2.5 MB），请选择更小的图片")
        } finally {
            if (ownedScaled != null && ownedScaled !== initial && !ownedScaled.isRecycled) {
                ownedScaled.recycle()
            }
        }
    }

    /**
     * Deletes expired or over-quota cached outgoing files under `cacheDir/outgoing_picks`, while
     * never deleting files referenced by [protectedPaths] or files newer than [minGraceMs].
     */
    fun pruneOutgoingCache(
        context: Context,
        protectedPaths: Set<String>,
        nowMs: Long = System.currentTimeMillis(),
        maxAgeMs: Long = DEFAULT_OUTGOING_MAX_AGE_MS,
        minGraceMs: Long = DEFAULT_OUTGOING_MIN_GRACE_MS,
        maxTotalBytes: Long = DEFAULT_OUTGOING_MAX_TOTAL_BYTES,
    ): Int {
        val targetDir = File(context.cacheDir, OUTGOING_CACHE_DIR)
        if (!targetDir.exists() || !targetDir.isDirectory) return 0

        val normalizedProtected = protectedPaths
            .filter { it.isNotBlank() }
            .map { normalizeFilePath(it) }
            .toSet()

        val files = targetDir.listFiles()?.filter { it.isFile }.orEmpty()
        if (files.isEmpty()) return 0

        val byNormalizedPath = HashMap<String, File>(files.size)
        val entries = files.map { file ->
            val norm = normalizeFilePath(file.absolutePath)
            byNormalizedPath[norm] = file
            CachedFileEntry(
                path = norm,
                sizeBytes = file.length().coerceAtLeast(0L),
                lastModifiedMs = file.lastModified(),
            )
        }

        val toDelete = selectOutgoingFilesToPrune(
            entries = entries,
            protectedPaths = normalizedProtected,
            nowMs = nowMs,
            maxAgeMs = maxAgeMs,
            minGraceMs = minGraceMs,
            maxTotalBytes = maxTotalBytes,
        )
        var deleted = 0
        for (path in toDelete) {
            val file = byNormalizedPath[path] ?: continue
            if (runCatching { file.delete() }.getOrDefault(false)) {
                deleted++
            }
        }
        return deleted
    }

    /**
     * Collects outgoing cache paths that must NOT be deleted:
     * 1. Any non-terminal send transfer (`state != DONE && state != CANCELED`).
     * 2. Any completed send transfer where `hasRemoteCopy == false` and age < [unclaimedMaxAgeMs] (7-day cap).
     * Once `hasRemoteCopy == true`, the path leaves [protectedPaths] and follows the normal 24h/quota policy.
     */
    internal fun collectProtectedOutgoingPaths(
        transfers: List<OutgoingTransferSnapshot>,
        nowMs: Long,
        unclaimedMaxAgeMs: Long = DEFAULT_OUTGOING_UNCLAIMED_MAX_AGE_MS,
    ): Set<String> {
        val protectedPaths = HashSet<String>()
        for (tr in transfers) {
            if (!tr.isSend || tr.localPath.isBlank()) continue
            val isNotTerminal = tr.state != OutgoingCacheTransferState.DONE &&
                tr.state != OutgoingCacheTransferState.CANCELED
            val isUnclaimedWithinCap = tr.state == OutgoingCacheTransferState.DONE &&
                !tr.hasRemoteCopy &&
                (nowMs - tr.updatedAtMs).coerceAtLeast(0L) < unclaimedMaxAgeMs
            if (isNotTerminal || isUnclaimedWithinCap) {
                protectedPaths.add(tr.localPath)
            }
        }
        return protectedPaths
    }

    fun localFileExists(filePath: String): Boolean {
        if (filePath.isBlank()) return false
        return runCatching {
            val file = File(filePath)
            file.exists() && file.isFile
        }.getOrDefault(false)
    }

    /**
     * Pure selection algorithm for pruning `outgoing_picks`:
     * 1. Never prune any path in [protectedPaths] (active/paused/failed/unclaimed send transfers).
     * 2. Never prune any file modified within [minGraceMs] (protects in-flight copies/enqueues).
     * 3. Prune eligible files older than [maxAgeMs] (default 24h once remote copy is confirmed).
     * 4. If total remaining cache size exceeds [maxTotalBytes], evict oldest eligible files first.
     */
    internal fun selectOutgoingFilesToPrune(
        entries: List<CachedFileEntry>,
        protectedPaths: Set<String>,
        nowMs: Long,
        maxAgeMs: Long = DEFAULT_OUTGOING_MAX_AGE_MS,
        minGraceMs: Long = DEFAULT_OUTGOING_MIN_GRACE_MS,
        maxTotalBytes: Long = DEFAULT_OUTGOING_MAX_TOTAL_BYTES,
    ): List<String> {
        val selected = LinkedHashSet<String>()
        val eligibleRemaining = ArrayList<CachedFileEntry>()
        var remainingTotalBytes = 0L

        for (entry in entries) {
            val ageMs = (nowMs - entry.lastModifiedMs).coerceAtLeast(0L)
            val isProtected = entry.path in protectedPaths
            val isInGrace = ageMs < minGraceMs

            if (!isProtected && !isInGrace && ageMs >= maxAgeMs) {
                selected.add(entry.path)
            } else {
                remainingTotalBytes += entry.sizeBytes.coerceAtLeast(0L)
                if (!isProtected && !isInGrace) {
                    eligibleRemaining.add(entry)
                }
            }
        }

        if (remainingTotalBytes > maxTotalBytes && eligibleRemaining.isNotEmpty()) {
            eligibleRemaining.sortBy { it.lastModifiedMs }
            for (entry in eligibleRemaining) {
                if (remainingTotalBytes <= maxTotalBytes) break
                selected.add(entry.path)
                remainingTotalBytes -= entry.sizeBytes.coerceAtLeast(0L)
            }
        }

        return selected.toList()
    }

    private fun normalizeFilePath(raw: String): String =
        runCatching { File(raw).canonicalPath }.getOrDefault(File(raw).absolutePath)

    fun openFileWithSystemApp(context: Context, filePath: String): Result<Unit> = runCatching {
        val file = File(filePath)
        require(file.exists() && file.isFile) { "文件不存在或已被移动" }
        val uri = fileToProviderUri(context, file)
        val mime = guessMimeType(file.name)
        val intent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, mime)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        context.startActivity(Intent.createChooser(intent, "选择应用打开"))
    }

    fun shareFileWithSystemSheet(context: Context, filePath: String): Result<Unit> = runCatching {
        val file = File(filePath)
        require(file.exists() && file.isFile) { "文件不存在或已被移动" }
        val uri = fileToProviderUri(context, file)
        val mime = guessMimeType(file.name)
        val intent = Intent(Intent.ACTION_SEND).apply {
            type = mime
            putExtra(Intent.EXTRA_STREAM, uri)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        context.startActivity(Intent.createChooser(intent, "分享文件"))
    }

    /**
     * Exports a non-burn local file into `Download/Rete` using a 64KB streaming copy.
     * On Android 10+ uses `MediaStore.Downloads` with `IS_PENDING` atomic commit and cleans up
     * partial entries on failure. On Android 8–9 writes under app-scoped `Downloads/Rete` after
     * a disk-space precheck.
     */
    fun saveFileToDownloads(
        context: Context,
        filePath: String,
        preferredFileName: String? = null,
    ): Result<String> = runCatching {
        val file = validateExportSourceFile(filePath).getOrThrow()
        val rawCandidate = preferredFileName?.takeIf { it.isNotBlank() } ?: file.name
        val guessed = guessMimeType(rawCandidate).let { m ->
            if (m == "*/*") guessMimeType(file.name) else m
        }
        val (displayName, mime) = resolveExportFileNameAndMime(
            preferredFileName = preferredFileName,
            fallbackFileName = file.name,
            guessedMime = guessed,
            mimeToExtLookup = ::lookupExtensionForMime,
        )

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val values = ContentValues().apply {
                put(MediaStore.Downloads.DISPLAY_NAME, displayName)
                put(MediaStore.Downloads.MIME_TYPE, mime)
                put(MediaStore.Downloads.RELATIVE_PATH, "${Environment.DIRECTORY_DOWNLOADS}/Rete")
                put(MediaStore.Downloads.IS_PENDING, 1)
            }
            val resolver = context.contentResolver
            val destUri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                ?: error("无法创建下载目录条目")
            try {
                resolver.openOutputStream(destUri)?.use { output ->
                    file.inputStream().use { input ->
                        copyStreamWithCancel(input, output)
                    }
                } ?: error("无法写入下载目录")
                values.clear()
                values.put(MediaStore.Downloads.IS_PENDING, 0)
                resolver.update(destUri, values, null, null)
            } catch (t: Throwable) {
                runCatching { resolver.delete(destUri, null, null) }
                throw t
            }
            val finalName = queryDisplayName(context, destUri)?.takeIf { it.isNotBlank() } ?: displayName
            "已保存至下载目录 Download/Rete/$finalName"
        } else {
            val baseDir = context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS)
                ?: error("无法访问下载目录")
            val dir = File(baseDir, "Rete").apply { mkdirs() }
            val fileSizeBytes = file.length().coerceAtLeast(0L)
            val availableBytes = runCatching { StatFs(dir.absolutePath).availableBytes }.getOrNull()
            if (availableBytes != null && !hasEnoughCacheSpace(fileSizeBytes, availableBytes)) {
                val neededMb = (fileSizeBytes.coerceAtMost(Long.MAX_VALUE - DEFAULT_CACHE_FREE_RESERVE_BYTES) +
                    DEFAULT_CACHE_FREE_RESERVE_BYTES) / (1024L * 1024L)
                val availMb = availableBytes.coerceAtLeast(0L) / (1024L * 1024L)
                error("本地存储空间不足（需至少 ${neededMb} MB 可用空间，当前仅剩 ${availMb} MB）")
            }
            val dst = uniqueChildFile(dir, displayName)
            try {
                file.inputStream().use { input ->
                    FileOutputStream(dst).use { output ->
                        copyStreamWithCancel(input, output)
                    }
                }
            } catch (t: Throwable) {
                runCatching { if (dst.exists()) dst.delete() }
                throw t
            }
            "已保存至 ${dst.absolutePath}"
        }
    }

    /**
     * Streams a non-burn local file into a user-selected SAF destination [destUri]
     * (for `ActivityResultContracts.CreateDocument` "另存为…").
     */
    fun copyFileToUri(context: Context, filePath: String, destUri: Uri): Result<Unit> = runCatching {
        val file = validateExportSourceFile(filePath).getOrThrow()
        context.contentResolver.openOutputStream(destUri, "w")?.use { output ->
            file.inputStream().use { input ->
                copyStreamWithCancel(input, output)
            }
        } ?: error("无法写入所选位置")
    }

    fun saveImageToGallery(context: Context, filePath: String): Result<String> = runCatching {
        val file = File(filePath)
        require(file.exists() && file.isFile) { "图片文件不存在" }
        val mime = guessMimeType(file.name).let { if (it.startsWith("image/")) it else "image/png" }
        val displayName = sanitizeFilename(file.name, mime)

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val values = ContentValues().apply {
                put(MediaStore.Images.Media.DISPLAY_NAME, displayName)
                put(MediaStore.Images.Media.MIME_TYPE, mime)
                put(MediaStore.Images.Media.RELATIVE_PATH, "${Environment.DIRECTORY_PICTURES}/Rete")
                put(MediaStore.Images.Media.IS_PENDING, 1)
            }
            val resolver = context.contentResolver
            val destUri = resolver.insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, values)
                ?: error("无法创建相册条目")
            try {
                resolver.openOutputStream(destUri)?.use { output ->
                    file.inputStream().use { input -> input.copyTo(output) }
                } ?: error("无法写入相册")
                values.clear()
                values.put(MediaStore.Images.Media.IS_PENDING, 0)
                resolver.update(destUri, values, null, null)
            } catch (t: Throwable) {
                resolver.delete(destUri, null, null)
                throw t
            }
            "已保存至相册 Pictures/Rete"
        } else {
            val dir = File(
                context.getExternalFilesDir(Environment.DIRECTORY_PICTURES),
                "Rete",
            ).apply { mkdirs() }
            val dst = uniqueChildFile(dir, displayName)
            file.copyTo(dst, overwrite = true)
            "已保存至 ${dst.absolutePath}"
        }
    }

    fun isImageFilename(name: String): Boolean {
        val ext = name.substringAfterLast('.', "").lowercase(Locale.ROOT)
        return ext in IMAGE_EXTENSIONS
    }

    fun guessMimeType(fileName: String): String {
        val ext = fileName.substringAfterLast('.', "").lowercase(Locale.ROOT)
        if (ext.isNotEmpty()) {
            MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)?.let { return it }
        }
        return when (ext) {
            "pdf" -> "application/pdf"
            "txt", "md", "log" -> "text/plain"
            "doc" -> "application/msword"
            "docx" -> "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            "xls" -> "application/vnd.ms-excel"
            "xlsx" -> "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
            "ppt" -> "application/vnd.ms-powerpoint"
            "pptx" -> "application/vnd.openxmlformats-officedocument.presentationml.presentation"
            "zip" -> "application/zip"
            "png" -> "image/png"
            "jpg", "jpeg" -> "image/jpeg"
            "webp" -> "image/webp"
            "gif" -> "image/gif"
            else -> "*/*"
        }
    }

    private fun fileToProviderUri(context: Context, file: File): Uri {
        val authority = "${context.packageName}.fileprovider"
        return FileProvider.getUriForFile(context, authority, file)
    }

    private fun queryDisplayName(context: Context, uri: Uri): String? {
        if (uri.scheme != "content") return null
        return runCatching {
            context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
                ?.use { cursor ->
                    if (cursor.moveToFirst()) {
                        val idx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                        if (idx >= 0) cursor.getString(idx) else null
                    } else {
                        null
                    }
                }
        }.getOrNull()
    }

    private fun queryFileSizeBytes(context: Context, uri: Uri): Long? {
        if (uri.scheme.equals("file", ignoreCase = true)) {
            return runCatching {
                uri.path?.let { File(it).takeIf(File::isFile)?.length() }
            }.getOrNull()?.takeIf { it >= 0L }
        }
        if (uri.scheme != "content") return null
        return runCatching {
            context.contentResolver.query(uri, arrayOf(OpenableColumns.SIZE), null, null, null)
                ?.use { cursor ->
                    if (cursor.moveToFirst()) {
                        val idx = cursor.getColumnIndex(OpenableColumns.SIZE)
                        if (idx >= 0 && !cursor.isNull(idx)) cursor.getLong(idx) else null
                    } else {
                        null
                    }
                }
        }.getOrNull()?.takeIf { it >= 0L }
    }

    private fun lookupExtensionForMime(mime: String): String? =
        runCatching { MimeTypeMap.getSingleton().getExtensionFromMimeType(mime) }.getOrNull()
            ?: FALLBACK_MIME_TO_EXT[mime.lowercase(Locale.ROOT)]

    private fun sanitizeFilename(raw: String, mime: String?): String =
        sanitizeFilenamePure(raw, mime, ::lookupExtensionForMime)

    private fun uniqueChildFile(dir: File, safeName: String): File {
        var candidate = File(dir, safeName)
        if (!candidate.exists()) return candidate
        val dot = safeName.lastIndexOf('.')
        val stem = if (dot > 0) safeName.substring(0, dot) else safeName
        val ext = if (dot > 0) safeName.substring(dot) else ""
        var i = 1
        while (candidate.exists() && i < 1000) {
            candidate = File(dir, "${stem}_$i$ext")
            i++
        }
        if (candidate.exists()) {
            candidate = File(dir, "${stem}_${UUID.randomUUID().toString().take(8)}$ext")
        }
        return candidate
    }
}
