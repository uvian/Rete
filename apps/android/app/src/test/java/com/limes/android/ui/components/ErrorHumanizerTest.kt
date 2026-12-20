package com.limes.android.ui.components

import com.limes.android.ffi.FfiException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.FileNotFoundException
import java.io.IOException
import java.net.ConnectException
import java.net.SocketTimeoutException
import java.net.UnknownHostException

class ErrorHumanizerTest {

    @Test
    fun humanize_mapsTypedFfiAndIoExceptions() {
        assertEquals("局域网服务正在启动中，请稍候再试", ErrorHumanizer.humanize(FfiException.NotRunning("not running")))
        assertEquals("对方当前不在线或已被屏蔽", ErrorHumanizer.humanize(FfiException.PeerUnavailable("peer offline")))
        assertEquals("操作过于频繁，请稍后再试", ErrorHumanizer.humanize(FfiException.RateLimited("cooldown")))
        assertEquals("连接超时，请确认对方在线且在同一局域网", ErrorHumanizer.humanize(SocketTimeoutException("timed out")))
        assertTrue(ErrorHumanizer.humanize(ConnectException("refused")).contains("无法连接"))
        assertTrue(ErrorHumanizer.humanize(UnknownHostException("bad host")).contains("无法解析"))
        assertTrue(ErrorHumanizer.humanize(FileNotFoundException("/a/b")).contains("找不到"))
        assertTrue(ErrorHumanizer.humanize(SecurityException("denied")).contains("权限"))
        assertTrue(ErrorHumanizer.humanize(OutOfMemoryError("heap")).contains("内存不足"))
    }

    @Test
    fun humanizeMessage_translatesCommonRustAndOsErrors() {
        assertTrue(ErrorHumanizer.humanizeMessage("transfer error: No space left on device (os error 28)").contains("存储空间不足"))
        assertTrue(ErrorHumanizer.humanizeMessage("network error: Connection refused (os error 111)").contains("拒绝连接"))
        assertTrue(ErrorHumanizer.humanizeMessage("storage error: No such file or directory (os error 2)").contains("找不到对应文件"))
        assertTrue(ErrorHumanizer.humanizeMessage("invalid argument: invalid IP address: foo").contains("IP 地址格式不正确"))
        assertTrue(ErrorHumanizer.humanizeMessage("invalid argument: port must be in 1..=65535").contains("1–65535"))
        assertTrue(ErrorHumanizer.humanizeMessage("pairing error: incompatible pairing protocol version: got 2, expected 1").contains("版本不兼容"))
        assertTrue(ErrorHumanizer.humanizeMessage("pairing error: invalid pairing QR format: expected value").contains("配对码格式无效"))
        assertTrue(ErrorHumanizer.humanizeMessage("pairing rejected: no active pairing session").contains("未开启配对"))
        assertTrue(ErrorHumanizer.humanizeMessage("pairing rejected: pairing auth failed: hmac mismatch").contains("校验失败"))
        val qrExpired = ErrorHumanizer.humanizeMessage("pairing rejected: pairing QR code expired")
        assertTrue(qrExpired.contains("配对二维码已过期"))
        assertFalse(qrExpired.contains("格式无效"))
        assertTrue(ErrorHumanizer.humanizeMessage("pairing expired").contains("配对二维码已过期"))
        assertTrue(ErrorHumanizer.humanizeMessage("pairing error: pairing request timed out").contains("连接超时"))
        assertTrue(ErrorHumanizer.humanizeMessage("pairing token expired").contains("已过期"))
        assertTrue(ErrorHumanizer.humanizeMessage("wrong passcode").contains("口令或密码不正确"))
        assertTrue(ErrorHumanizer.humanizeMessage("BLAKE3 hash mismatch").contains("校验未通过"))
        assertTrue(ErrorHumanizer.humanizeMessage("io error: Permission denied (os error 13)").contains("权限"))
        assertTrue(ErrorHumanizer.humanizeMessage("引擎尚未就绪，请稍候重试").contains("局域网服务正在启动"))
    }

    @Test
    fun humanizeMessage_neverLeaksRawTechnicalJargon() {
        val leaked = listOf(
            "FfiException.Internal: something exploded",
            "NullPointerException at Foo.kt:42",
            "java.io.IOException: weird state",
            "UniFFI contract mismatch",
            "SQLite constraint failed: UNIQUE",
            "quinn QUIC stream reset",
            "thread 'tokio-rt' panicked at src/main.rs:12",
        )
        for (raw in leaked) {
            val result = ErrorHumanizer.humanizeMessage(raw, "操作失败，请重试")
            assertEquals("Expected fallback for: $raw", "操作失败，请重试", result)
            assertFalse(result.contains("FfiException", ignoreCase = true))
            assertFalse(result.contains("SQLite", ignoreCase = true))
            assertFalse(result.contains("QUIC", ignoreCase = true))
            assertFalse(result.contains("UniFFI", ignoreCase = true))
        }
    }

    @Test
    fun humanizeMessage_preservesCleanChineseError() {
        assertEquals("共享柜口令错误，请重新输入", ErrorHumanizer.humanizeMessage("共享柜口令错误，请重新输入"))
        assertEquals("文件读写或网络异常，请重试", ErrorHumanizer.humanize(IOException(""), "兜底提示"))
        assertEquals("兜底提示", ErrorHumanizer.humanize(RuntimeException(""), "兜底提示"))
        assertEquals("兜底提示", ErrorHumanizer.humanizeMessage(null, "兜底提示"))
    }
}
