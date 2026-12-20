package com.limes.android.core

import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import java.io.File
import java.io.FileOutputStream
import java.util.Locale
import java.util.UUID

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
    const val DEFAULT_OUTGOING_MAX_AGE_MS = 24L * 60L * 60L * 1000L // 24 hours once remote copy exists
    const val DEFAULT_OUTGOING_UNCLAIMED_MAX_AGE_MS = 7L * 24L * 60L * 60L * 1000L // 7 days safety cap
    const val DEFAULT_OUTGOING_MIN_GRACE_MS = 60L * 60L * 1000L // 1 hour
    const val DEFAULT_OUTGOING_MAX_TOTAL_BYTES = 512L * 1024L * 1024L // 512 MB

    private val INVALID_FILENAME_CHARS = Regex("""[\\/:*?"<>|\u0000-\u001F]""")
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

    private fun sanitizeFilename(raw: String, mime: String?): String {
        val cleaned = raw
            .replace(INVALID_FILENAME_CHARS, "_")
            .trim()
            .trimStart('.')
            .take(120)
            .ifBlank { "file_${System.currentTimeMillis()}" }
        val hasExt = cleaned.contains('.') && cleaned.substringAfterLast('.').length in 1..10
        if (hasExt || mime.isNullOrBlank()) return cleaned
        val ext = MimeTypeMap.getSingleton().getExtensionFromMimeType(mime)
        return if (!ext.isNullOrBlank()) "$cleaned.$ext" else cleaned
    }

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
