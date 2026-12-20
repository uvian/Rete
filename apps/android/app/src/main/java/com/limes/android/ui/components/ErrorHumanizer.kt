package com.limes.android.ui.components

import com.limes.android.ffi.FfiException
import java.io.FileNotFoundException
import java.io.IOException
import java.net.ConnectException
import java.net.SocketTimeoutException
import java.net.UnknownHostException
import java.util.Locale

/**
 * Translates raw Rust / UniFFI / JNA / IO / OS error objects and English messages into clear,
 * non-technical Chinese hints suitable for office users. Never leaks raw stack traces or
 * internal terms (e.g., `FfiException`, `os error`, `IOException`, `QUIC`, `SQLite`).
 */
object ErrorHumanizer {
    private val TECH_PREFIXES = listOf(
        "invalid argument:",
        "transfer error:",
        "pairing error:",
        "network error:",
        "storage error:",
        "app lock error:",
        "internal error:",
        "ffi error:",
        "io error:",
        "core error:",
        "caused by:",
    )

    private val TECH_JARGON_REGEX = Regex(
        pattern = """(ffiexception|uniffi|jna|ioexception|nullpointer|illegalstate|illegalargument|securityexception|os error\s*\d+|errno\s*\d+|tokio|sqlite|sqlx|quic|quinn|panicked|backtrace|stack trace|rustls|serde|json error)""",
        option = RegexOption.IGNORE_CASE,
    )

    private val CJK_REGEX = Regex("""[\u4E00-\u9FFF]""")

    fun humanize(error: Throwable?, fallback: String = "操作失败，请重试"): String {
        if (error == null) return fallback
        return when (error) {
            is FfiException.NotRunning -> "局域网服务正在启动中，请稍候再试"
            is FfiException.PeerUnavailable -> "对方当前不在线或已被屏蔽"
            is FfiException.RateLimited -> "操作过于频繁，请稍后再试"
            is SocketTimeoutException -> "连接超时，请确认对方在线且在同一局域网"
            is ConnectException -> "无法连接对方设备，请检查 IP、端口与对方是否已启动 Rete"
            is UnknownHostException -> "无法解析目标地址，请检查 IP 格式是否正确"
            is FileNotFoundException -> "找不到对应文件，可能已被移动或删除"
            is SecurityException -> "没有访问权限，请检查系统存储或文件权限"
            is OutOfMemoryError -> "设备内存不足，请关闭部分后台应用后重试"
            is IOException -> humanizeMessage(error.message, "文件读写或网络异常，请重试")
            else -> humanizeMessage(error.message, fallback)
        }
    }

    fun humanizeMessage(raw: String?, fallback: String = "操作失败，请重试"): String {
        if (raw.isNullOrBlank()) return fallback

        var cleaned = raw.trim().lineSequence().firstOrNull()?.trim().orEmpty()
        var stripped = true
        while (stripped) {
            stripped = false
            val lower = cleaned.lowercase(Locale.ROOT)
            for (prefix in TECH_PREFIXES) {
                if (lower.startsWith(prefix)) {
                    cleaned = cleaned.substring(prefix.length).trim()
                    stripped = true
                    break
                }
            }
        }
        if (cleaned.isBlank()) return fallback

        val lower = cleaned.lowercase(Locale.ROOT)

        // Known English / mixed system errors -> clear Chinese guidance
        val mapped = when {
            "引擎尚未就绪" in cleaned || "核心引擎" in cleaned || "后台引擎已停止" in cleaned ||
                "not running" in lower || "engine not" in lower ->
                "局域网服务正在启动中，请稍候再试"

            "timed out" in lower || "timeout" in lower || "deadline elapsed" in lower ->
                "连接超时，请确认对方在线且在同一局域网"

            "connection refused" in lower || "actively refused" in lower ->
                "对方拒绝连接，请检查 IP、端口及对方是否已启动 Rete"

            "network is unreachable" in lower || "no route to host" in lower ||
                "host unreachable" in lower || "unreachable" in lower ->
                "无法访问该地址，请确认处于同一局域网后重试"

            "connection reset" in lower || "broken pipe" in lower || "unexpected eof" in lower ->
                "连接已中断，请稍后重试"

            "no space left" in lower || "enospc" in lower || "disk full" in lower ||
                "insufficient space" in lower ->
                "设备存储空间不足，请清理空间后重试"

            "permission denied" in lower || "eacces" in lower || "eperm" in lower ||
                "read-only file system" in lower ->
                "没有访问权限，请检查系统存储或文件权限"

            "no such file" in lower || "file not found" in lower || "enoent" in lower ||
                "cannot find the path" in lower ->
                "找不到对应文件，可能已被移动或删除"

            "is a directory" in lower || "not a regular file" in lower ->
                "所选路径不是普通文件，暂无法直接操作"

            "peer unavailable" in lower || "peer is offline" in lower || "not online" in lower ->
                "对方当前不在线，请稍后重试"

            "blocked" in lower ->
                "已屏蔽该同事，解除屏蔽后才能继续操作"

            "invalid ip" in lower || "invalid socket address" in lower || "addrparse" in lower ->
                "IP 地址格式不正确，请输入有效的 IPv4 地址（例如 192.168.1.50）"

            "port must be" in lower || "invalid port" in lower ->
                "端口号需在 1–65535 之间"

            "pairing qr payload is empty" in lower ->
                "配对码内容为空，请重新扫描或粘贴"

            "incompatible pairing" in lower || "protocol version" in lower ->
                "配对码版本不兼容，请将两端 Rete 更新到最新版本"

            "no active pairing session" in lower ->
                "电脑端当前未开启配对二维码（或已被使用/作废），请在电脑端重新生成"

            "pairing auth failed" in lower ->
                "配对口令校验失败，请确认扫描的是电脑端最新二维码"

            "pairing qr code expired" in lower || "pairing expired" in lower ->
                "配对二维码已过期，请在电脑端重新生成后重试"

            "invalid pairing" in lower || "pairing qr" in lower ->
                "配对码格式无效，请在电脑端重新生成二维码"

            "expired" in lower ->
                "内容已过期，请在电脑端重新生成后重试"

            "passcode" in lower || "wrong password" in lower || "invalid password" in lower ||
                "invalid pin" in lower || "incorrect pin" in lower || "unauthorized" in lower ->
                "口令或密码不正确，请核对后重试"

            "rate limit" in lower || "too frequent" in lower || "too many requests" in lower ||
                "cooldown" in lower ->
                "操作过于频繁，请稍后再试"

            "already exists" in lower ->
                "目标已存在，无需重复操作"

            "out of memory" in lower || "oom" in lower ->
                "设备内存不足，请关闭部分后台应用后重试"

            "hash mismatch" in lower || "blake3" in lower || "corrupt" in lower ||
                "checksum" in lower ->
                "文件校验未通过，建议重新传输"

            "cancel" in lower && "not" !in lower ->
                "操作已取消"

            "too large" in lower || "exceeds" in lower ->
                "文件或内容超出大小限制"

            "no activity found" in lower || "activitynotfound" in lower ->
                "未找到可打开此类文件的应用"

            else -> null
        }
        if (mapped != null) return mapped

        // Never leak raw technical jargon or untranslated English exception messages.
        if (TECH_JARGON_REGEX.containsMatchIn(cleaned)) {
            return fallback
        }
        if (CJK_REGEX.containsMatchIn(cleaned)) {
            return cleaned
        }
        return fallback
    }
}
