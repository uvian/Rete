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

object FileUriHelper {
    private val INVALID_FILENAME_CHARS = Regex("""[\\/:*?"<>|\u0000-\u001F]""")
    private val IMAGE_EXTENSIONS = setOf("png", "jpg", "jpeg", "webp", "gif", "bmp")

    fun peekDisplayName(context: Context, uri: Uri): String {
        val raw = queryDisplayName(context, uri)
            ?: uri.lastPathSegment?.substringAfterLast('/')
            ?: "共享文件"
        return sanitizeFilename(raw, runCatching { context.contentResolver.getType(uri) }.getOrNull())
    }

    fun copyUriToCache(context: Context, uri: Uri): Result<File> = runCatching {
        val resolver = context.contentResolver
        val rawName = queryDisplayName(context, uri)
            ?: uri.lastPathSegment?.substringAfterLast('/')
            ?: "attachment_${System.currentTimeMillis()}"
        val safeName = sanitizeFilename(rawName, resolver.getType(uri))
        val targetDir = File(context.cacheDir, "outgoing_picks").apply { mkdirs() }
        val uniqueFile = uniqueChildFile(targetDir, safeName)

        resolver.openInputStream(uri)?.use { input ->
            FileOutputStream(uniqueFile).use { output ->
                val buffer = ByteArray(64 * 1024)
                while (true) {
                    val read = input.read(buffer)
                    if (read <= 0) break
                    output.write(buffer, 0, read)
                }
                output.flush()
            }
        } ?: error("无法读取所选文件")

        uniqueFile
    }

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
        return candidate
    }
}
