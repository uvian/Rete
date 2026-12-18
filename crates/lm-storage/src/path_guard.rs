//! Strict path sanitization and safe non-overwriting path allocation for received files.
//!
//! Enforces `docs/03-storage-and-schema.md` Section 2.2:
//! - Rejects `..`, absolute paths, drive prefixes, UNC paths, NUL bytes, and NTFS ADS (`:`).
//! - Strips/replaces illegal characters and trailing spaces/dots.
//! - Neutralizes Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`).
//! - Verifies the final normalized path stays strictly inside the `RecvFiles` root directory.
//! - Allocates unique filenames with ` (1)`, ` (2)` suffixes without overwriting existing files or `.part` files.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use crate::StorageError;
use crate::calendar::format_year_month_local;
use crate::part_transfer::part_path_for;

const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Returns `true` if the filename stem (before the first `.`) is a Windows reserved device name.
pub fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    WINDOWS_RESERVED_NAMES
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
}

fn clean_component_chars(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_control() || matches!(ch, '<' | '>' | '"' | '|' | '?' | '*') {
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }
    let trimmed = cleaned.trim_end_matches([' ', '.']).trim_start();
    trimmed.to_string()
}

/// Sanitizes a single untrusted filename component (rejecting path separators, `..`, `:`, and NUL).
pub fn sanitize_file_name(raw: &str) -> Result<String, StorageError> {
    if raw.is_empty() {
        return Err(StorageError::UnsafePath {
            input: raw.to_string(),
            reason: "empty filename",
        });
    }
    if raw.contains('\0') {
        return Err(StorageError::UnsafePath {
            input: raw.to_string(),
            reason: "NUL byte not allowed",
        });
    }
    if raw.contains('/') || raw.contains('\\') {
        return Err(StorageError::UnsafePath {
            input: raw.to_string(),
            reason: "path separator not allowed in filename",
        });
    }
    if raw.contains(':') {
        return Err(StorageError::UnsafePath {
            input: raw.to_string(),
            reason: "colon / NTFS ADS / drive prefix not allowed",
        });
    }
    if raw == "." || raw == ".." {
        return Err(StorageError::UnsafePath {
            input: raw.to_string(),
            reason: "dot traversal segment not allowed",
        });
    }

    let cleaned = clean_component_chars(raw);
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        return Err(StorageError::UnsafePath {
            input: raw.to_string(),
            reason: "filename became empty or dot traversal after sanitization",
        });
    }

    if is_windows_reserved_name(&cleaned) {
        Ok(format!("_{cleaned}"))
    } else {
        Ok(cleaned)
    }
}

/// Sanitizes a sender's display name for use as a subdirectory name under `RecvFiles/<YYYY-MM>/`.
///
/// Never fails: falls back to `"Unknown"` if the input contains only stripped/illegal characters.
pub fn sanitize_sender_name(raw: &str) -> String {
    let mut flat = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_control()
            || matches!(
                ch,
                '/' | '\\' | ':' | '\0' | '<' | '>' | '"' | '|' | '?' | '*'
            )
        {
            flat.push('_');
        } else {
            flat.push(ch);
        }
    }
    let trimmed = flat.trim_matches([' ', '.']).to_string();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." || trimmed.chars().all(|c| c == '_')
    {
        return "Unknown".to_string();
    }
    if is_windows_reserved_name(&trimmed) {
        format!("_{trimmed}")
    } else {
        trimmed
    }
}

/// Validates and sanitizes an untrusted relative path (for folder transfers).
///
/// Rejects absolute paths, drive prefixes, UNC paths, `..`, `:`, and NUL bytes.
/// Returns an empty `PathBuf` if `raw_rel_path` is empty.
pub fn sanitize_rel_path(raw_rel_path: &str) -> Result<PathBuf, StorageError> {
    if raw_rel_path.is_empty() {
        return Ok(PathBuf::new());
    }
    if raw_rel_path.contains('\0') {
        return Err(StorageError::UnsafePath {
            input: raw_rel_path.to_string(),
            reason: "NUL byte not allowed",
        });
    }
    if raw_rel_path.starts_with('/') || raw_rel_path.starts_with('\\') {
        return Err(StorageError::UnsafePath {
            input: raw_rel_path.to_string(),
            reason: "absolute or UNC path not allowed",
        });
    }
    if raw_rel_path.contains(':') {
        return Err(StorageError::UnsafePath {
            input: raw_rel_path.to_string(),
            reason: "drive prefix or NTFS alternate data stream ':' not allowed",
        });
    }

    let mut clean_rel = PathBuf::new();
    for segment in raw_rel_path.split(['/', '\\']) {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err(StorageError::UnsafePath {
                input: raw_rel_path.to_string(),
                reason: "parent directory traversal '..' not allowed",
            });
        }
        let safe_seg = sanitize_file_name(segment)?;
        clean_rel.push(safe_seg);
    }

    Ok(clean_rel)
}

/// Lexically normalizes a path without hitting the filesystem (resolves `.` and `..`).
fn lexical_normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// Verifies that `candidate` resolves strictly inside `root` (both lexically and against
/// existing canonicalized prefixes on disk to defend against symlink escapes).
pub fn ensure_strictly_within_root(root: &Path, candidate: &Path) -> Result<PathBuf, StorageError> {
    let norm_root = lexical_normalize(root);
    let norm_cand = lexical_normalize(candidate);

    if !norm_cand.starts_with(&norm_root) || norm_cand == norm_root {
        return Err(StorageError::UnsafePath {
            input: candidate.display().to_string(),
            reason: "resolved path escapes RecvFiles root",
        });
    }

    if root.exists() {
        let canon_root = std::fs::canonicalize(root)?;
        // Walk up candidate until we find the deepest existing ancestor to verify no symlink escape.
        let mut probe = norm_cand.clone();
        while !probe.exists() {
            if !probe.pop() {
                break;
            }
        }
        if probe.exists() {
            let canon_probe = std::fs::canonicalize(&probe)?;
            if !canon_probe.starts_with(&canon_root) {
                return Err(StorageError::UnsafePath {
                    input: candidate.display().to_string(),
                    reason: "canonical path escapes RecvFiles root",
                });
            }
        }
    }

    Ok(norm_cand)
}

/// Allocates a non-colliding file path by appending ` (1)`, ` (2)`, ... before the extension
/// whenever `desired` or `<desired>.part` already exists on disk.
pub fn allocate_unique_path(desired: &Path) -> PathBuf {
    if !desired.exists() && !part_path_for(desired).exists() {
        return desired.to_path_buf();
    }

    let parent = desired.parent().unwrap_or_else(|| Path::new(""));
    let stem = desired
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let ext = desired
        .extension()
        .map(|e| e.to_string_lossy().into_owned());

    let mut counter: u64 = 1;
    loop {
        let mut name = OsString::from(format!("{stem} ({counter})"));
        if let Some(ref e) = ext {
            name.push(".");
            name.push(e);
        }
        let candidate = parent.join(name);
        if !candidate.exists() && !part_path_for(&candidate).exists() {
            return candidate;
        }
        counter = counter.saturating_add(1);
    }
}

/// Builds a safe, non-overwriting destination path under:
/// `<recv_root>/<YYYY-MM>/<SanitizedSenderName>/<SanitizedRelDir>/<SanitizedFileName>`.
///
/// When `rel_path` is non-empty (folder transfer), the relative path may represent either:
/// - the relative path including the filename (e.g. `proj/sub/a.dwg`), or
/// - a parent directory when `rel_path` does not end with `file_name`.
///
/// Specifically: if `rel_path` is non-empty, its sanitized path is joined directly under
/// `<recv_root>/<YYYY-MM>/<SenderName>/` (using `sanitize_rel_path`), verifying that its leaf
/// matches a valid filename; if `rel_path` is empty, `sanitize_file_name(file_name)` is used.
pub fn resolve_safe_recv_path(
    recv_root: &Path,
    timestamp_ms: i64,
    tz_offset_minutes: i32,
    sender_name: &str,
    file_name: &str,
    rel_path: &str,
) -> Result<PathBuf, StorageError> {
    let month_dir = format_year_month_local(timestamp_ms, tz_offset_minutes);
    let safe_sender = sanitize_sender_name(sender_name);
    let safe_file = sanitize_file_name(file_name)?;

    let mut candidate = recv_root.join(month_dir).join(safe_sender);
    if !rel_path.is_empty() {
        let safe_rel = sanitize_rel_path(rel_path)?;
        if safe_rel.as_os_str().is_empty() {
            candidate.push(safe_file);
        } else {
            candidate.push(safe_rel);
        }
    } else {
        candidate.push(safe_file);
    }

    let verified = ensure_strictly_within_root(recv_root, &candidate)?;
    Ok(allocate_unique_path(&verified))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_traversal_absolute_drive_and_ads() {
        assert!(sanitize_file_name("../secret.txt").is_err());
        assert!(sanitize_file_name("..\\secret.txt").is_err());
        assert!(sanitize_file_name("..").is_err());
        assert!(sanitize_file_name("foo.txt:stream").is_err());
        assert!(sanitize_file_name("C:evil.exe").is_err());

        assert!(sanitize_rel_path("../etc/passwd").is_err());
        assert!(sanitize_rel_path("a/../../b.txt").is_err());
        assert!(sanitize_rel_path("/etc/passwd").is_err());
        assert!(sanitize_rel_path("\\\\server\\share\\x").is_err());
        assert!(sanitize_rel_path("C:\\Windows\\System32\\a.dll").is_err());
        assert!(sanitize_rel_path("dir/file.txt:zone.identifier").is_err());
    }

    #[test]
    fn neutralizes_windows_reserved_and_trailing_dots() {
        assert_eq!(sanitize_file_name("CON").unwrap(), "_CON");
        assert_eq!(sanitize_file_name("nul.txt").unwrap(), "_nul.txt");
        assert_eq!(sanitize_file_name("COM9.dwg").unwrap(), "_COM9.dwg");
        assert_eq!(sanitize_file_name("report.pdf...  ").unwrap(), "report.pdf");
        assert_eq!(sanitize_sender_name("AUX"), "_AUX");
        assert_eq!(sanitize_sender_name("..."), "Unknown");
    }
}
