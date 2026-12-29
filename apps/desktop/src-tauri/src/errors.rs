//! Centralized user-friendly Chinese error translation for desktop IPC commands.
//!
//! Ensures raw Rust `Display`/`Debug` internals (such as `SQLite error:`, `os error N`,
//! `blocking task join error:`, or internal English enum messages) never leak directly to
//! end users while preserving concise Chinese validation messages emitted by `lm-core` or
//! the host shell.

use lm_core::CoreError;
use lm_storage::StorageError;

/// Returns `true` when `msg` already contains CJK characters and no obvious raw Rust prefix.
fn is_already_friendly_chinese(msg: &str) -> bool {
    let has_cjk = msg.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
    if !has_cjk {
        return false;
    }
    let lower = msg.to_ascii_lowercase();
    !lower.contains("sqlite error:")
        && !lower.contains("storage error:")
        && !lower.contains("network error:")
        && !lower.contains("crypto error:")
        && !lower.contains("protocol error:")
        && !lower.contains("i/o error:")
        && !lower.contains("os error ")
        && !lower.contains("blocking task join error:")
        && !lower.contains("background task join error:")
}

/// Converts a `std::io::Error` into a concise, plain-Chinese message.
pub fn humanize_io_error(err: &std::io::Error) -> String {
    match err.kind() {
        std::io::ErrorKind::NotFound => "目标文件或目录不存在，可能已被移动或删除".to_string(),
        std::io::ErrorKind::PermissionDenied => "没有权限访问目标文件或目录".to_string(),
        std::io::ErrorKind::AlreadyExists => "目标位置已存在同名文件或目录".to_string(),
        std::io::ErrorKind::InvalidInput => "路径或参数格式无效".to_string(),
        std::io::ErrorKind::TimedOut => "操作超时，请稍后重试".to_string(),
        std::io::ErrorKind::WriteZero | std::io::ErrorKind::UnexpectedEof => {
            "读写文件未完成，请确认磁盘空间充足后重试".to_string()
        }
        std::io::ErrorKind::StorageFull => "磁盘空间不足，请清理空间后重试".to_string(),
        _ => match err.raw_os_error() {
            Some(5) => "没有权限访问目标文件或目录".to_string(),
            Some(32) | Some(33) => "文件正被其他程序占用，请关闭后重试".to_string(),
            Some(112) => "磁盘空间不足，请清理空间后重试".to_string(),
            Some(206) => "文件路径过长，请尝试将文件移至更短路径".to_string(),
            _ => "文件读写失败，请检查路径与磁盘状态后重试".to_string(),
        },
    }
}

/// Converts a `StorageError` into a concise, user-facing Chinese message.
pub fn humanize_storage_error(err: &StorageError) -> String {
    match err {
        StorageError::Io(io) => humanize_io_error(io),
        StorageError::Sqlite(_) | StorageError::Pool(_) => {
            "本地数据读取或保存失败，请稍后重试".to_string()
        }
        StorageError::Crypto(_) => "安全校验或加解密失败，请检查口令是否正确".to_string(),
        StorageError::Json(_) | StorageError::TomlDe(_) | StorageError::TomlSer(_) => {
            "本地配置或数据格式异常，请稍后重试".to_string()
        }
        StorageError::TaskJoin(_) | StorageError::LockPoisoned => {
            "后台任务执行异常，请稍后重试".to_string()
        }
        StorageError::UnsafePath { .. } => "路径不安全或包含非法字符，已拒绝操作".to_string(),
        StorageError::InsufficientDiskSpace {
            available_bytes,
            required_bytes,
            ..
        } => {
            let avail_mb = available_bytes / (1024 * 1024);
            let req_mb = required_bytes / (1024 * 1024);
            format!("目标磁盘空间不足（可用约 {avail_mb} MB，至少需要 {req_mb} MB）")
        }
        StorageError::InvalidChunkIndex { .. }
        | StorageError::InvalidChunkSize { .. }
        | StorageError::TransferIncomplete { .. } => "文件分片数据不完整，请重新传输".to_string(),
        StorageError::ChunkHashMismatch { .. } | StorageError::FileHashMismatch { .. } => {
            "文件校验未通过，内容可能已损坏，请重新传输".to_string()
        }
        StorageError::FileSizeMismatch { .. } => "文件大小与发送端不一致，请重新传输".to_string(),
        StorageError::InvalidHash(_) => "无效的文件标识".to_string(),
        StorageError::NotFound(_) => "目标记录不存在或已被删除".to_string(),
        StorageError::InvalidArgument(_) => "输入参数无效，请检查后重试".to_string(),
        StorageError::InvalidDbEnum { .. } => "本地记录格式不受支持，请尝试更新软件".to_string(),
        StorageError::MigrationFailed { .. } => "本地数据库升级失败，已保留原数据备份".to_string(),
        StorageError::BackupFormat(_) => "备份文件格式无效或已损坏".to_string(),
        StorageError::MigrationAborted(detail) => {
            if is_already_friendly_chinese(detail) {
                detail.clone()
            } else {
                let lower = detail.to_ascii_lowercase();
                if lower.contains("identical") {
                    "目标目录与原目录相同，请选择其他目录".to_string()
                } else if lower.contains("overlap") || lower.contains("nested") {
                    "目标目录不能位于原目录内部，也不能包含原目录".to_string()
                } else if lower.contains("not writable") || lower.contains("write probe") {
                    "目标目录不可写，请检查目录权限后重试".to_string()
                } else {
                    "数据目录迁移已取消，请检查目标目录权限与剩余空间".to_string()
                }
            }
        }
        StorageError::AppLockNotConfigured => {
            "尚未设置访问密码，请先在「设置 → 账号与存储」中启用安全锁屏".to_string()
        }
    }
}

/// Converts a `CoreError` into a concise, user-facing Chinese message.
pub fn humanize_core_error(err: &CoreError) -> String {
    match err {
        CoreError::Storage(s) => humanize_storage_error(s),
        CoreError::Io(io) => humanize_io_error(io),
        CoreError::Net(_) => "网络连接失败，请确认对方在线且处于同一局域网".to_string(),
        CoreError::Crypto(_) => "安全校验失败，请确认双方版本一致或重试".to_string(),
        CoreError::Proto(_) | CoreError::UnexpectedReply { .. } => {
            "通信数据格式不兼容，请确认对方已更新至较新版本".to_string()
        }
        CoreError::Json(_) => "数据解析失败，请稍后重试".to_string(),
        CoreError::InvalidArgument(detail) => {
            if is_already_friendly_chinese(detail) {
                detail.clone()
            } else {
                humanize_error_msg(detail)
            }
        }
        CoreError::NotPrimaryDevice => {
            "此安全操作需在持有主身份密钥的设备（初始电脑）上执行".to_string()
        }
        CoreError::PeerBlocked => "已本地屏蔽该联系人，解除屏蔽后再试".to_string(),
        CoreError::PeerOffline => "对方当前不在线，无法立即发送".to_string(),
        CoreError::NudgeRateLimited { retry_after_secs } => {
            format!("提醒发送过于频繁，请 {retry_after_secs} 秒后再试")
        }
        CoreError::GroupNotFound(_) => "未找到对应群聊，可能已被移除".to_string(),
        CoreError::NotGroupOwner => "仅群主可执行此操作".to_string(),
        CoreError::TransferNotFound(_) => "传输任务不存在或已结束".to_string(),
        CoreError::PairingExpired => "配对二维码已过期或已使用，请重新生成".to_string(),
        CoreError::PairingRejected(detail) => {
            if is_already_friendly_chinese(detail) {
                detail.clone()
            } else {
                "设备配对请求被拒绝，请重新扫码重试".to_string()
            }
        }
        CoreError::AppLockNotConfigured => {
            "尚未设置访问密码，请先在「设置 → 账号与存储」中启用安全锁屏".to_string()
        }
        CoreError::TaskJoin(_) => "后台任务执行异常，请稍后重试".to_string(),
        CoreError::ShuttingDown => "应用正在退出，请稍后再试".to_string(),
    }
}

/// Fallback sanitizer for generic `Display` errors (e.g. `JoinError`, hex parse errors,
/// or errors already stringified by upstream helpers).
pub fn humanize_error_msg(raw: impl std::fmt::Display) -> String {
    let text = raw.to_string();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return "操作失败，请稍后重试".to_string();
    }
    if is_already_friendly_chinese(trimmed) {
        return trimmed.to_string();
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("app lock is not configured") {
        return "尚未设置访问密码，请先在「设置 → 账号与存储」中启用安全锁屏".to_string();
    }
    if lower.contains("peer is blocked") {
        return "已本地屏蔽该联系人，解除屏蔽后再试".to_string();
    }
    if lower.contains("no reachable online devices") || lower.contains("peer offline") {
        return "对方当前不在线，无法立即发送".to_string();
    }
    if lower.contains("nudge rate limited") {
        return "提醒发送过于频繁，请稍后再试".to_string();
    }
    if lower.contains("not primary") || lower.contains("primary account master key") {
        return "此安全操作需在持有主身份密钥的设备（初始电脑）上执行".to_string();
    }
    if lower.contains("group owner") {
        return "仅群主可执行此操作".to_string();
    }
    if lower.contains("group not found") {
        return "未找到对应群聊，可能已被移除".to_string();
    }
    if lower.contains("transfer not found") {
        return "传输任务不存在或已结束".to_string();
    }
    if lower.contains("pairing qr code expired") {
        return "配对二维码已过期或已使用，请重新生成".to_string();
    }
    if lower.contains("insufficient disk space") {
        return "目标磁盘空间不足，请清理空间后重试".to_string();
    }
    if lower.contains("database is locked") || lower.contains("sqlite error") {
        return "本地数据读写繁忙，请稍后重试".to_string();
    }
    if lower.contains("permission denied") || lower.contains("os error 5") {
        return "没有权限执行此操作，请检查目录权限".to_string();
    }
    if lower.contains("os error 32") || lower.contains("os error 33") {
        return "文件正被其他程序占用，请关闭后重试".to_string();
    }
    if lower.contains("os error 206") || lower.contains("filename too long") {
        return "文件路径过长，请尝试将文件移至更短路径".to_string();
    }
    if lower.contains("cannot find the path")
        || lower.contains("cannot find the file")
        || lower.contains("no such file")
        || lower.contains("os error 2")
        || lower.contains("os error 3")
    {
        return "目标文件或目录不存在，可能已被移动或删除".to_string();
    }
    if lower.contains("invalid hex") || lower.contains("hex") && lower.contains("length") {
        return "无效的联系人或设备标识".to_string();
    }
    if lower.contains("invalid backup") {
        return "备份文件格式无效或已损坏".to_string();
    }
    if lower.contains("task") && (lower.contains("panic") || lower.contains("cancelled")) {
        return "后台任务执行异常，请稍后重试".to_string();
    }
    if lower.contains("shutting down") {
        return "应用正在退出，请稍后再试".to_string();
    }
    if lower.contains("network error")
        || lower.contains("connection refused")
        || lower.contains("timed out")
    {
        return "网络连接失败，请确认对方在线且处于同一局域网".to_string();
    }
    if lower.contains("crypto error")
        || lower.contains("decryption")
        || lower.contains("wrong passphrase")
    {
        return "安全校验或口令验证失败，请核对后重试".to_string();
    }
    if lower.contains("unsafe path") {
        return "路径不安全或包含非法字符，已拒绝操作".to_string();
    }
    if lower.contains("untrusted")
        || lower.contains("signature")
        || lower.contains("integrity")
        || lower.contains("mismatch")
    {
        return "安全校验未通过，内容可能被篡改或已损坏".to_string();
    }

    "操作失败，请稍后重试".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_already_chinese_validation_messages() {
        assert_eq!(humanize_error_msg("通知正文不能为空"), "通知正文不能为空");
        assert_eq!(
            humanize_core_error(&CoreError::InvalidArgument("群名称不能为空".to_string())),
            "群名称不能为空"
        );
    }

    #[test]
    fn hides_raw_rust_and_os_debug_errors() {
        let sqlite_err = StorageError::MigrationAborted("SQLite error: database is locked".into());
        let out = humanize_storage_error(&sqlite_err);
        assert!(!out.contains("SQLite"));
        assert!(!out.contains("locked"));

        let core_lock = humanize_core_error(&CoreError::AppLockNotConfigured);
        assert!(core_lock.contains("访问密码"));

        let core_rate = humanize_core_error(&CoreError::NudgeRateLimited {
            retry_after_secs: 18,
        });
        assert!(core_rate.contains("18"));

        let os_err = humanize_error_msg("The system cannot find the path specified. (os error 3)");
        assert!(os_err.contains("不存在"));

        let mixed = humanize_error_msg("保存失败：SQLite error: busy");
        assert!(!mixed.contains("SQLite"));

        let unknown = humanize_error_msg("internal panic at crates/foo.rs:42");
        assert_eq!(unknown, "操作失败，请稍后重试");
    }

    #[test]
    fn maps_io_error_kinds_cleanly() {
        let not_found = std::io::Error::new(std::io::ErrorKind::NotFound, "no file");
        assert!(humanize_io_error(&not_found).contains("不存在"));

        let denied = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
        assert!(humanize_io_error(&denied).contains("权限"));
    }
}
