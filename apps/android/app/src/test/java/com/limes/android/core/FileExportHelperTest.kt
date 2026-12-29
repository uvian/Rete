package com.limes.android.core

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.file.Files

class FileExportHelperTest {

    @Test
    fun isBurnProtectedLocalPathHandlesSeparatorsCaseAndPartialSegments() {
        // Positive cases: Unix, Windows, mixed case, relative or nested
        assertTrue(isBurnProtectedLocalPath("/data/user/0/com.limes/cache/burn_staging/burn_123.jpg"))
        assertTrue(isBurnProtectedLocalPath("/data/user/0/com.limes/files/burn_media/abc.jpg"))
        assertTrue(isBurnProtectedLocalPath("""C:\Users\demo\cache\burn_staging\secret.jpg"""))
        assertTrue(isBurnProtectedLocalPath("""D:\LimesData\BURN_MEDIA\item.png"""))
        assertTrue(isBurnProtectedLocalPath("burn_staging/temp.jpg"))
        assertTrue(isBurnProtectedLocalPath("/tmp/Burn_Media/nested/a.webp"))
        assertTrue(isBurnProtectedLocalPath("""\\server\share\burn_staging\a.jpg"""))

        // Negative cases: empty, normal paths, partial segment matches
        assertFalse(isBurnProtectedLocalPath(""))
        assertFalse(isBurnProtectedLocalPath("   "))
        assertFalse(isBurnProtectedLocalPath("/data/user/0/com.limes/files/recv/report.pdf"))
        assertFalse(isBurnProtectedLocalPath("""D:\LimesData\recv\2026-12\contract.docx"""))
        assertFalse(isBurnProtectedLocalPath("/data/cache/my_burn_staging_backup/doc.txt"))
        assertFalse(isBurnProtectedLocalPath("/data/files/burn_media_notes.pdf"))
        assertFalse(isBurnProtectedLocalPath("/data/files/not_burn_media/image.png"))
    }

    @Test
    fun resolveExportFileNameAndMimeSanitizesAndFallsBackProperly() {
        // Preferred name overrides random fallback hash name and cleans illegal characters
        val (name1, mime1) = resolveExportFileNameAndMime(
            preferredFileName = """合同:2026*v1?.pdf""",
            fallbackFileName = "9f8e7d6c5b4a.bin",
            guessedMime = "application/pdf",
        )
        assertEquals("合同_2026_v1_.pdf", name1)
        assertEquals("application/pdf", mime1)

        // Wildcard */* and blank MIME fall back to application/octet-stream
        val (name2, mime2) = resolveExportFileNameAndMime(
            preferredFileName = "archive.customext",
            fallbackFileName = "hash123",
            guessedMime = "*/*",
        )
        assertEquals("archive.customext", name2)
        assertEquals("application/octet-stream", mime2)

        val (name3, mime3) = resolveExportFileNameAndMime(
            preferredFileName = null,
            fallbackFileName = "..hidden/report\u0007.xlsx",
            guessedMime = "   ",
        )
        assertEquals("hidden_report_.xlsx", name3)
        assertEquals("application/octet-stream", mime3)

        // Blank preferred name falls back to fallbackFileName and appends extension from MIME when missing
        val (name4, mime4) = resolveExportFileNameAndMime(
            preferredFileName = "   ",
            fallbackFileName = "季度汇报",
            guessedMime = "application/pdf",
        )
        assertEquals("季度汇报.pdf", name4)
        assertEquals("application/pdf", mime4)

        // Overlong filename is truncated safely to <= 120 chars
        val (name5, _) = resolveExportFileNameAndMime(
            preferredFileName = "a".repeat(200),
            fallbackFileName = "fallback.txt",
            guessedMime = "*/*",
        )
        assertEquals(120, name5.length)
    }

    @Test
    fun validateExportSourceFileRejectsBurnMissingAndDirectoryPaths() {
        val tempRoot = Files.createTempDirectory("limes_export_test").toFile()
        try {
            val regular = File(tempRoot, "normal.txt").apply { writeText("hello") }
            val burnStagingDir = File(tempRoot, "burn_staging").apply { mkdirs() }
            val burnStagingFile = File(burnStagingDir, "secret.jpg").apply { writeText("x") }
            val burnMediaDir = File(tempRoot, "burn_media").apply { mkdirs() }
            val burnMediaFile = File(burnMediaDir, "secret2.jpg").apply { writeText("y") }
            val missing = File(tempRoot, "does_not_exist.pdf")

            assertTrue(validateExportSourceFile(regular.absolutePath).isSuccess)
            assertTrue(validateExportSourceFile("").isFailure)
            assertTrue(validateExportSourceFile(tempRoot.absolutePath).isFailure)
            assertTrue(validateExportSourceFile(missing.absolutePath).isFailure)
            assertTrue(validateExportSourceFile(burnStagingFile.absolutePath).isFailure)
            assertTrue(validateExportSourceFile(burnMediaFile.absolutePath).isFailure)

            val err = validateExportSourceFile(burnStagingFile.absolutePath).exceptionOrNull()
            assertTrue(err?.message?.contains("阅后即焚") == true)
        } finally {
            tempRoot.deleteRecursively()
        }
    }

    @Test
    fun copyStreamWithCancelCopiesLargeMultiChunkPayloadIntact() {
        val payload = ByteArray(150 * 1024) { idx -> (idx % 251).toByte() }
        val input = ByteArrayInputStream(payload)
        val output = ByteArrayOutputStream()
        copyStreamWithCancel(input, output)
        assertArrayEquals(payload, output.toByteArray())
    }
}
