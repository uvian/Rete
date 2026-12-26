//! Data directory migration (`<DataDir>`), receive directory migration (`recv_dir`),
//! storage space analytics, and log/database cleanup operations.
//!
//! Strictly implements `docs/03-storage-and-schema.md` Section 5.1, 5.2, and 5.4.

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::{error, info, warn};

use crate::StorageError;
use crate::config::{BootstrapConfig, DataDirLayout, LimesConfig};
use crate::db::DbHandle;
use crate::disk::check_disk_space_for_receive;
use crate::migrations::now_unix_ms;
use crate::models::{TransferDirection, TransferState};
use crate::repo;

const COPY_BUF_SIZE: usize = 256 * 1024;

/// Progress notification emitted during `<DataDir>` or `recv_dir` migration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationProgress {
    pub files_copied: usize,
    pub total_files: usize,
    pub bytes_copied: u64,
    pub total_bytes: u64,
}

/// Options controlling `<DataDir>` migration behavior.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataDirMigrationOptions {
    pub delete_source_after_restart: bool,
}

/// Result returned by `migrate_data_dir` and `migrate_data_dir_with_options`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataDirMigrationReport {
    pub source_dir: PathBuf,
    pub target_dir: PathBuf,
    pub files_copied: usize,
    pub bytes_copied: u64,
    pub verified_schema_version: i64,
    pub db_rows_updated: usize,
    pub cleanup_scheduled: bool,
}

/// Options controlling `recv_dir` migration behavior.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecvDirMigrationOptions {
    pub move_existing_files: bool,
    /// Only takes effect when `move_existing_files` is `true`.
    pub delete_source_files: bool,
}

/// Result returned by `migrate_recv_dir` and `migrate_recv_dir_with_options`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecvDirMigrationReport {
    pub new_recv_dir: PathBuf,
    pub files_migrated: usize,
    pub bytes_migrated: u64,
    pub db_rows_updated: usize,
    pub source_files_deleted: usize,
    pub source_delete_failed: usize,
}

/// Strips Windows verbatim prefixes (`\\?\X:\...` -> `X:\...` and `\\?\UNC\server\share` ->
/// `\\server\share`) so paths written into `bootstrap.toml`, `limes.toml`, SQLite, and UI DTOs
/// remain clean Win32 paths.
pub fn normalize_migration_path(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix(r"\\?\") {
        if rest
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"UNC\"))
            && let Some(unc_tail) = rest.get(4..)
        {
            return PathBuf::from(format!(r"\\{unc_tail}"));
        }
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}

fn normalize_for_compare(raw: &str) -> String {
    let cleaned = normalize_migration_path(Path::new(raw))
        .to_string_lossy()
        .into_owned();
    if cfg!(windows) {
        cleaned.replace('/', "\\")
    } else {
        cleaned
    }
}

fn strip_trailing_seps(s: &str, sep: char) -> &str {
    let mut out = s;
    while out.ends_with(sep) {
        if out.len() == sep.len_utf8() {
            break;
        }
        if cfg!(windows) && out.len() == 3 && out.as_bytes().get(1) == Some(&b':') {
            break;
        }
        out = &out[..out.len() - sep.len_utf8()];
    }
    out
}

fn strip_prefix_boundary<'a>(
    input: &'a str,
    prefix: &str,
    sep: char,
    ignore_case: bool,
) -> Option<&'a str> {
    if prefix.is_empty() {
        return None;
    }
    let mut in_chars = input.char_indices();
    let mut pre_chars = prefix.chars();
    loop {
        match (pre_chars.next(), in_chars.next()) {
            (None, None) => return Some(""),
            (None, Some((idx, ch))) => {
                if prefix.ends_with(sep) {
                    return Some(&input[idx..]);
                }
                if ch == sep {
                    return Some(&input[idx + ch.len_utf8()..]);
                }
                return None;
            }
            (Some(_), None) => return None,
            (Some(pc), Some((_, ic))) => {
                let matched = if ignore_case {
                    pc.eq_ignore_ascii_case(&ic) || pc.to_lowercase().eq(ic.to_lowercase())
                } else {
                    pc == ic
                };
                if !matched {
                    return None;
                }
            }
        }
    }
}

/// Rewrites `raw_path` from `old_root` to `new_root` using boundary-aware prefix matching.
///
/// On Windows, drive-letter/directory casing and `/` vs `\` separators are normalized before
/// matching, and verbatim `\\?\` prefixes are stripped. Partial segment matches such as
/// `D:\Limes` against `D:\Limes2\file.bin` return `None`.
pub fn rewrite_path_prefix(raw_path: &str, old_root: &Path, new_root: &Path) -> Option<String> {
    if raw_path.is_empty() {
        return None;
    }
    let sep = if cfg!(windows) { '\\' } else { '/' };
    let ignore_case = cfg!(windows);

    let raw_norm = normalize_for_compare(raw_path);
    let old_norm_owned = normalize_for_compare(&old_root.to_string_lossy());
    let old_norm = strip_trailing_seps(&old_norm_owned, sep);
    let new_norm_owned = normalize_for_compare(&new_root.to_string_lossy());
    let new_norm = strip_trailing_seps(&new_norm_owned, sep);

    let rel = strip_prefix_boundary(&raw_norm, old_norm, sep, ignore_case)?;
    let rel_trimmed = rel.trim_start_matches(sep);
    if rel_trimmed.is_empty() {
        return Some(new_norm.to_string());
    }

    let mut rebuilt = PathBuf::from(new_norm);
    for segment in rel_trimmed.split(sep).filter(|seg| !seg.is_empty()) {
        rebuilt.push(segment);
    }
    Some(rebuilt.to_string_lossy().into_owned())
}

fn normalize_lexical_components(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !out.has_root() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn resolve_canonical_for_compare(path: &Path) -> Result<PathBuf, StorageError> {
    if path.exists() {
        return Ok(normalize_migration_path(&std::fs::canonicalize(path)?));
    }

    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let lexical = normalize_lexical_components(&normalize_migration_path(&abs));

    let mut suffix = Vec::new();
    let mut cur = lexical.as_path();
    while !cur.exists() {
        match cur.file_name() {
            Some(name) => {
                suffix.push(name.to_os_string());
                match cur.parent() {
                    Some(parent) => cur = parent,
                    None => break,
                }
            }
            None => break,
        }
    }

    let mut base = if cur.exists() {
        normalize_migration_path(&std::fs::canonicalize(cur)?)
    } else {
        normalize_migration_path(cur)
    };
    for part in suffix.into_iter().rev() {
        base.push(part);
    }
    Ok(normalize_lexical_components(&base))
}

fn paths_equal_normalized(a: &Path, b: &Path) -> bool {
    let sep = if cfg!(windows) { '\\' } else { '/' };
    let ignore_case = cfg!(windows);
    let a_owned = normalize_for_compare(&a.to_string_lossy());
    let b_owned = normalize_for_compare(&b.to_string_lossy());
    let a_clean = strip_trailing_seps(&a_owned, sep);
    let b_clean = strip_trailing_seps(&b_owned, sep);
    if ignore_case {
        strip_prefix_boundary(a_clean, b_clean, sep, true) == Some("")
    } else {
        a_clean == b_clean
    }
}

/// Validates that `src` and `dst` are neither identical nor nested inside one another.
pub fn validate_non_overlapping_dirs(src: &Path, dst: &Path) -> Result<(), StorageError> {
    let clean_src = resolve_canonical_for_compare(src)?;
    let clean_dst = resolve_canonical_for_compare(dst)?;

    if paths_equal_normalized(&clean_src, &clean_dst) {
        return Err(StorageError::MigrationAborted(
            "target directory is identical to source directory".to_string(),
        ));
    }

    let src_str = clean_src.to_string_lossy();
    let dst_str = clean_dst.to_string_lossy();
    if rewrite_path_prefix(&dst_str, &clean_src, &clean_src).is_some()
        || rewrite_path_prefix(&src_str, &clean_dst, &clean_dst).is_some()
    {
        return Err(StorageError::MigrationAborted(
            "target directory must not overlap or nest with source directory".to_string(),
        ));
    }

    Ok(())
}

/// Disk usage breakdown returned by `compute_storage_stats`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageStats {
    pub db_bytes: u64,
    pub cas_bytes: u64,
    pub cas_pinned_bytes: u64,
    pub cas_unpinned_bytes: u64,
    pub logs_bytes: u64,
    pub recv_files_bytes: u64,
    pub total_bytes: u64,
}

/// Result returned by log cleanup.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupReport {
    pub removed_files: usize,
    pub freed_bytes: u64,
}

fn dir_size_bytes(dir: &Path) -> Result<u64, StorageError> {
    if !dir.exists() {
        return Ok(0);
    }
    let mut total = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        for entry in std::fs::read_dir(&cur)? {
            let entry = entry?;
            let ft = entry.file_type()?;
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file() {
                total = total.saturating_add(entry.metadata()?.len());
            }
        }
    }
    Ok(total)
}

fn file_size_or_zero(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// Computes breakdown statistics for database, CAS cache, logs, and received files.
pub fn compute_storage_stats_sync(
    layout: &DataDirLayout,
    db: &DbHandle,
    custom_recv_dir: Option<&Path>,
) -> Result<StorageStats, StorageError> {
    let db_main = layout.db_path();
    let db_bytes = file_size_or_zero(&db_main)
        .saturating_add(file_size_or_zero(&db_main.with_extension("db-wal")))
        .saturating_add(file_size_or_zero(&db_main.with_extension("db-shm")));

    let cas_bytes = dir_size_bytes(&layout.cas_dir())?;
    let (cas_pinned_bytes, cas_unpinned_bytes) = db.with_reader(|conn| {
        let pinned: i64 = conn.query_row(
            "SELECT COALESCE(SUM(size_bytes), 0) FROM cas_objects WHERE is_pinned = 1",
            [],
            |r| r.get(0),
        )?;
        let unpinned: i64 = conn.query_row(
            "SELECT COALESCE(SUM(size_bytes), 0) FROM cas_objects WHERE is_pinned = 0",
            [],
            |r| r.get(0),
        )?;
        Ok((
            u64::try_from(pinned).unwrap_or(0),
            u64::try_from(unpinned).unwrap_or(0),
        ))
    })?;

    let logs_bytes = dir_size_bytes(&layout.logs_dir())?;
    let recv_files_bytes = dir_size_bytes(&layout.recv_files_dir(custom_recv_dir))?;
    let total_bytes = db_bytes
        .saturating_add(cas_bytes)
        .saturating_add(logs_bytes)
        .saturating_add(recv_files_bytes);

    Ok(StorageStats {
        db_bytes,
        cas_bytes,
        cas_pinned_bytes,
        cas_unpinned_bytes,
        logs_bytes,
        recv_files_bytes,
        total_bytes,
    })
}

/// Removes older log files under `<DataDir>/logs`, retaining at most `keep_newest` most recently
/// modified log files.
pub fn cleanup_old_logs_sync(
    logs_dir: &Path,
    keep_newest: usize,
) -> Result<CleanupReport, StorageError> {
    if !logs_dir.is_dir() {
        return Ok(CleanupReport::default());
    }

    let mut files = Vec::new();
    for entry in std::fs::read_dir(logs_dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let meta = entry.metadata()?;
        let modified = meta.modified().ok();
        files.push((entry.path(), meta.len(), modified));
    }

    // Sort newest first.
    files.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.0.cmp(&a.0)));

    let mut report = CleanupReport::default();
    for (path, len, _) in files.into_iter().skip(keep_newest) {
        std::fs::remove_file(&path)?;
        report.removed_files += 1;
        report.freed_bytes = report.freed_bytes.saturating_add(len);
    }

    Ok(report)
}

fn collect_files_recursive(root: &Path) -> Result<Vec<(PathBuf, u64)>, StorageError> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            let ft = entry.file_type()?;
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() {
                let name = entry.file_name();
                let name_str = name.to_string_lossy();
                // Skip transient WAL/SHM files because caller has executed wal_checkpoint(TRUNCATE).
                if name_str.ends_with(".db-wal") || name_str.ends_with(".db-shm") {
                    continue;
                }
                let rel = path
                    .strip_prefix(root)
                    .map_err(|_| {
                        StorageError::MigrationAborted("failed to strip source prefix".into())
                    })?
                    .to_path_buf();
                let len = entry.metadata()?.len();
                out.push((rel, len));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn stream_copy_verified(
    src: &Path,
    dst: &Path,
    expected_len: u64,
    on_chunk: &mut dyn FnMut(u64),
) -> Result<u64, StorageError> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let mut reader = File::open(src)?;
    let mut writer = File::create(dst)?;
    let mut buf = vec![0u8; COPY_BUF_SIZE];
    let mut copied = 0u64;

    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        copied = copied.saturating_add(n as u64);
        on_chunk(n as u64);
    }
    writer.sync_all()?;

    let dst_len = std::fs::metadata(dst)?.len();
    if copied != expected_len || dst_len != expected_len {
        return Err(StorageError::MigrationAborted(format!(
            "byte verification mismatch copying {}: expected {expected_len}B, copied {copied}B, on-disk {dst_len}B",
            src.display()
        )));
    }
    Ok(copied)
}

fn path_dedup_key(path: &Path) -> String {
    let norm = normalize_for_compare(&path.to_string_lossy());
    if cfg!(windows) {
        norm.to_lowercase()
    } else {
        norm
    }
}

fn allocate_unique_migration_dst(
    desired: &Path,
    planned_dsts: &HashSet<String>,
    avoid_existing: bool,
) -> PathBuf {
    let desired_key = path_dedup_key(desired);
    let collides = planned_dsts.contains(&desired_key) || (avoid_existing && desired.exists());
    if !collides {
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
        let mut name = std::ffi::OsString::from(format!("{stem} ({counter})"));
        if let Some(ref e) = ext {
            name.push(".");
            name.push(e);
        }
        let candidate = parent.join(name);
        let key = path_dedup_key(&candidate);
        if !planned_dsts.contains(&key) && !candidate.exists() {
            return candidate;
        }
        counter = counter.saturating_add(1);
    }
}

fn remove_file_if_exists(path: &Path) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            warn!(path = %path.display(), %err, "failed removing stale SQLite sidecar file");
        }
    }
}

fn cleanup_empty_ancestors(start_dir: &Path, stop_root: &Path) {
    let mut cur = start_dir;
    loop {
        if paths_equal_normalized(cur, stop_root) {
            break;
        }
        let cur_str = cur.to_string_lossy();
        if rewrite_path_prefix(&cur_str, stop_root, stop_root).is_none() {
            break;
        }
        match std::fs::remove_dir(cur) {
            Ok(()) => match cur.parent() {
                Some(parent) => cur = parent,
                None => break,
            },
            Err(_) => break,
        }
    }
}

/// Fast pre-flight check executed BEFORE freezing network I/O for `<DataDir>` migration:
/// validates source existence, non-overlapping directories, target directory writability,
/// file/byte inventory, and target volume free space (`total_bytes + wal_bytes + reserve_mb`).
pub fn preflight_data_dir_migration(
    source_dir: &Path,
    target_dir: &Path,
    disk_free_reserve_mb: u64,
) -> Result<(usize, u64), StorageError> {
    if !source_dir.is_dir() {
        return Err(StorageError::MigrationAborted(
            "source data directory does not exist".to_string(),
        ));
    }

    validate_non_overlapping_dirs(source_dir, target_dir)?;

    let clean_src = normalize_migration_path(&std::fs::canonicalize(source_dir)?);
    std::fs::create_dir_all(target_dir)?;
    let clean_tgt = normalize_migration_path(&std::fs::canonicalize(target_dir)?);
    validate_non_overlapping_dirs(&clean_src, &clean_tgt)?;

    // Write and delete a tiny probe file to confirm the target directory is writable.
    let probe_path = clean_tgt.join(format!(".limes-write-probe-{}.tmp", ulid::Ulid::new()));
    let probe_res = (|| -> Result<(), std::io::Error> {
        let mut f = File::create(&probe_path)?;
        f.write_all(b"limes-probe")?;
        f.sync_all()?;
        Ok(())
    })();
    remove_file_if_exists(&probe_path);
    if let Err(err) = probe_res {
        return Err(StorageError::MigrationAborted(format!(
            "target directory is not writable: {err}"
        )));
    }

    let files = collect_files_recursive(&clean_src)?;
    let total_files = files.len();
    let total_bytes: u64 = files.iter().map(|(_, len)| *len).sum();
    let wal_bytes = file_size_or_zero(
        &DataDirLayout::new(&clean_src)
            .db_path()
            .with_extension("db-wal"),
    );
    let required_bytes = total_bytes.saturating_add(wal_bytes);
    check_disk_space_for_receive(&clean_tgt, required_bytes, disk_free_reserve_mb)?;

    Ok((total_files, total_bytes))
}

/// Performs one-click `<DataDir>` migration (`docs/03-storage-and-schema.md` Section 5.2)
/// with default options (retaining the source directory for manual review).
pub fn migrate_data_dir<F>(
    source_dir: &Path,
    target_dir: &Path,
    bootstrap_toml_path: &Path,
    disk_free_reserve_mb: u64,
    on_progress: F,
) -> Result<DataDirMigrationReport, StorageError>
where
    F: FnMut(MigrationProgress),
{
    migrate_data_dir_with_options(
        source_dir,
        target_dir,
        bootstrap_toml_path,
        disk_free_reserve_mb,
        DataDirMigrationOptions::default(),
        on_progress,
    )
}

/// Performs one-click `<DataDir>` migration with configurable post-restart source cleanup:
/// 1. Validates non-overlapping directories and checkpoints WAL (`TRUNCATE`) on the source DB.
/// 2. Checks target volume free space (`total_bytes + disk_free_reserve_mb`).
/// 3. Streams every file to `target_dir` with per-file byte count verification and progress callback.
/// 4. Rewrites `file_transfers.local_path` and `limes.toml` `storage.recv_dir` entries pointing
///    inside the old `<DataDir>` to their new paths under `target_dir`, checkpoints WAL, and
///    verifies the migrated SQLite DB (`PRAGMA quick_check` + `schema_migrations`).
/// 5. Atomically updates `bootstrap_toml_path` with clean (verbatim-stripped) paths ONLY after
///    verification passes, optionally scheduling `pending_cleanup_dir` for safe deferred removal
///    after restart.
pub fn migrate_data_dir_with_options<F>(
    source_dir: &Path,
    target_dir: &Path,
    bootstrap_toml_path: &Path,
    disk_free_reserve_mb: u64,
    options: DataDirMigrationOptions,
    mut on_progress: F,
) -> Result<DataDirMigrationReport, StorageError>
where
    F: FnMut(MigrationProgress),
{
    if !source_dir.is_dir() {
        return Err(StorageError::MigrationAborted(
            "source data directory does not exist".to_string(),
        ));
    }

    validate_non_overlapping_dirs(source_dir, target_dir)?;
    let clean_src = normalize_migration_path(&std::fs::canonicalize(source_dir)?);

    // 1. Force WAL checkpoint(TRUNCATE) on source DB before copying.
    let src_layout = DataDirLayout::new(&clean_src);
    if src_layout.db_path().is_file() {
        let conn = rusqlite::Connection::open(src_layout.db_path())?;
        crate::db::apply_writer_pragmas(&conn)?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        drop(conn);
    }

    // 2. Inventory source files & verify target disk free space.
    let files = collect_files_recursive(&clean_src)?;
    let total_files = files.len();
    let total_bytes: u64 = files.iter().map(|(_, len)| *len).sum();
    let copied_db = files.iter().any(|(rel, _)| rel == Path::new("limes.db"));

    std::fs::create_dir_all(target_dir)?;
    let clean_tgt = normalize_migration_path(&std::fs::canonicalize(target_dir)?);
    validate_non_overlapping_dirs(&clean_src, &clean_tgt)?;
    check_disk_space_for_receive(&clean_tgt, total_bytes, disk_free_reserve_mb)?;

    // 3. Stream copy all files with exact byte verification.
    let mut files_copied = 0usize;
    let mut bytes_copied = 0u64;
    for (rel, expected_len) in &files {
        let src_path = clean_src.join(rel);
        let dst_path = clean_tgt.join(rel);
        let mut progress_cb = |chunk_bytes: u64| {
            bytes_copied = bytes_copied.saturating_add(chunk_bytes);
            on_progress(MigrationProgress {
                files_copied,
                total_files,
                bytes_copied,
                total_bytes,
            });
        };
        stream_copy_verified(&src_path, &dst_path, *expected_len, &mut progress_cb)?;
        files_copied += 1;
        on_progress(MigrationProgress {
            files_copied,
            total_files,
            bytes_copied,
            total_bytes,
        });
    }

    // 4. Rewrite target path indexes (`limes.toml` + `file_transfers.local_path`) and verify DB.
    let tgt_layout = DataDirLayout::new(&clean_tgt);
    tgt_layout.ensure_dirs()?;

    if tgt_layout.config_path().is_file() {
        let mut tgt_cfg = LimesConfig::load_or_default(&tgt_layout.config_path())?;
        if let Some(ref recv_dir) = tgt_cfg.storage.recv_dir {
            let raw_recv = recv_dir.to_string_lossy();
            if let Some(rewritten) = rewrite_path_prefix(&raw_recv, &clean_src, &clean_tgt) {
                tgt_cfg.storage.recv_dir = Some(PathBuf::from(rewritten));
                tgt_cfg.save_atomic(&tgt_layout.config_path())?;
            }
        }
    }

    let mut db_rows_updated = 0usize;
    let verified_schema_version = if tgt_layout.db_path().is_file() {
        if copied_db {
            // Drop any stale sidecar files left in target from an earlier aborted attempt.
            remove_file_if_exists(&tgt_layout.db_path().with_extension("db-wal"));
            remove_file_if_exists(&tgt_layout.db_path().with_extension("db-shm"));
        }

        let db = DbHandle::open(&tgt_layout.db_path(), 1)?;
        db_rows_updated = db.with_writer(|conn| {
            let now = now_unix_ms();
            let tx = conn.transaction()?;
            let updates: Vec<(String, String)> = {
                let mut stmt = tx.prepare(
                    "SELECT transfer_id, local_path FROM file_transfers WHERE local_path != ''",
                )?;
                let rows = stmt.query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                let mut matched = Vec::new();
                for row in rows {
                    let (transfer_id, local_path) = row?;
                    if let Some(rewritten) =
                        rewrite_path_prefix(&local_path, &clean_src, &clean_tgt)
                        && rewritten != local_path
                    {
                        matched.push((transfer_id, rewritten));
                    }
                }
                matched
            };

            let mut updated = 0usize;
            for (transfer_id, new_path) in &updates {
                updated += tx.execute(
                    "UPDATE file_transfers SET local_path = ?1, updated_at = ?2 WHERE transfer_id = ?3",
                    rusqlite::params![new_path, now, transfer_id],
                )?;
            }
            tx.commit()?;
            Ok(updated)
        })?;

        db.checkpoint_wal_truncate()?;
        let version = db.with_reader(|conn| {
            let check: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
            if !check.eq_ignore_ascii_case("ok") {
                return Err(StorageError::MigrationAborted(format!(
                    "migrated database failed quick_check: {check}"
                )));
            }
            let version: i64 = conn.query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
                [],
                |r| r.get(0),
            )?;
            Ok(version)
        })?;
        drop(db);
        version
    } else {
        0
    };

    // 5. Atomically flip bootstrap.toml pointer only after full verification succeeded.
    let cleanup_scheduled = options.delete_source_after_restart;
    let bootstrap = BootstrapConfig {
        data_dir: clean_tgt.clone(),
        pending_cleanup_dir: if cleanup_scheduled {
            Some(clean_src.clone())
        } else {
            None
        },
    };
    bootstrap.save_atomic(bootstrap_toml_path)?;

    Ok(DataDirMigrationReport {
        source_dir: clean_src,
        target_dir: clean_tgt,
        files_copied,
        bytes_copied,
        verified_schema_version,
        db_rows_updated,
        cleanup_scheduled,
    })
}

/// Safely removes the previous `<DataDir>` recorded in `bootstrap.toml` after the new `<DataDir>`
/// has booted cleanly.
///
/// Multiple safety guards prevent accidental deletion of arbitrary directories:
/// 1. Target must exist and be a directory.
/// 2. Target must not equal or overlap `active_data_dir` (nor `bootstrap.data_dir`).
/// 3. Target must not be a filesystem or drive root (`parent().is_some()`).
/// 4. Target must contain characteristic Limes marker files (`limes.db` or `limes.toml`).
///
/// When guards skip cleanup or deletion succeeds, `pending_cleanup_dir` is atomically cleared in
/// `bootstrap.toml`. On deletion I/O errors, the error is logged and returned without clearing the
/// marker so the user can retry on a later restart.
pub fn cleanup_pending_old_data_dir(
    bootstrap_toml_path: &Path,
    active_data_dir: &Path,
) -> Result<Option<PathBuf>, StorageError> {
    let Some(mut bootstrap) = BootstrapConfig::load(bootstrap_toml_path)? else {
        return Ok(None);
    };
    let Some(raw_old_dir) = bootstrap.pending_cleanup_dir.clone() else {
        return Ok(None);
    };

    let clear_pending = |cfg: &mut BootstrapConfig| -> Result<(), StorageError> {
        cfg.pending_cleanup_dir = None;
        cfg.save_atomic(bootstrap_toml_path)
    };

    let old_dir = normalize_migration_path(&raw_old_dir);
    let active_clean = normalize_migration_path(active_data_dir);

    // Guard 1: must exist and be a directory.
    if !old_dir.exists() || !old_dir.is_dir() {
        warn!(
            old_dir = %old_dir.display(),
            "Skipping deferred cleanup: old data directory does not exist"
        );
        clear_pending(&mut bootstrap)?;
        return Ok(None);
    }

    // Guard 3 (pre-canonicalize): never delete a filesystem or drive root.
    if old_dir.parent().is_none() {
        warn!(
            old_dir = %old_dir.display(),
            "Refusing deferred cleanup on filesystem root"
        );
        clear_pending(&mut bootstrap)?;
        return Ok(None);
    }

    let old_canon = match std::fs::canonicalize(&old_dir) {
        Ok(p) => normalize_migration_path(&p),
        Err(err) => {
            error!(
                old_dir = %old_dir.display(),
                %err,
                "Failed canonicalizing pending cleanup directory"
            );
            return Err(StorageError::Io(err));
        }
    };

    // Guard 3 (post-canonicalize): protect drive roots behind symlinks/junctions.
    if old_canon.parent().is_none() {
        warn!(
            old_dir = %old_canon.display(),
            "Refusing deferred cleanup on canonical filesystem root"
        );
        clear_pending(&mut bootstrap)?;
        return Ok(None);
    }

    // Guard 2: must not equal or nest with active_data_dir or bootstrap.data_dir.
    let boot_clean = normalize_migration_path(&bootstrap.data_dir);
    if validate_non_overlapping_dirs(&old_canon, &active_clean).is_err()
        || validate_non_overlapping_dirs(&old_canon, &boot_clean).is_err()
    {
        warn!(
            old_dir = %old_canon.display(),
            active_dir = %active_clean.display(),
            "Refusing deferred cleanup overlapping active data directory"
        );
        clear_pending(&mut bootstrap)?;
        return Ok(None);
    }

    // Guard 4: must contain characteristic Limes data files (`limes.db` or `limes.toml`).
    let old_layout = DataDirLayout::new(&old_canon);
    if !old_layout.db_path().is_file() && !old_layout.config_path().is_file() {
        warn!(
            old_dir = %old_canon.display(),
            "Refusing deferred cleanup: missing limes.db or limes.toml marker file"
        );
        clear_pending(&mut bootstrap)?;
        return Ok(None);
    }

    if let Err(err) = std::fs::remove_dir_all(&old_canon) {
        error!(
            old_dir = %old_canon.display(),
            %err,
            "Deferred cleanup of previous <DataDir> failed"
        );
        return Err(StorageError::Io(err));
    }

    clear_pending(&mut bootstrap)?;
    info!(
        removed_dir = %old_canon.display(),
        "Cleaned up previous <DataDir> after restart verification"
    );
    Ok(Some(old_canon))
}

/// Updates `storage.recv_dir` in `limes.toml` and optionally migrates historical received files
/// with byte verification before updating `file_transfers.local_path` in SQLite (retaining source
/// files by default).
pub fn migrate_recv_dir_sync<F>(
    layout: &DataDirLayout,
    db: &DbHandle,
    new_recv_dir: &Path,
    move_existing_files: bool,
    disk_free_reserve_mb: u64,
    on_progress: F,
) -> Result<RecvDirMigrationReport, StorageError>
where
    F: FnMut(MigrationProgress),
{
    migrate_recv_dir_with_options(
        layout,
        db,
        new_recv_dir,
        RecvDirMigrationOptions {
            move_existing_files,
            delete_source_files: false,
        },
        disk_free_reserve_mb,
        on_progress,
    )
}

/// Updates `storage.recv_dir` in `limes.toml` using strict ordering:
/// 1. Validates non-overlapping source and target directories.
/// 2. Checks target disk space.
/// 3. Streams & verifies historical received files into `new_recv_dir`.
/// 4. Batch-updates `file_transfers.local_path` inside a SQLite transaction.
/// 5. Atomically persists the clean (verbatim-stripped) `storage.recv_dir` in `limes.toml`.
/// 6. Only if all prior steps succeed and `move_existing_files && delete_source_files`, removes
///    migrated source files inside the old receive directory and prunes empty subdirectories
///    without ever removing the old receive directory root or unrelated files.
pub fn migrate_recv_dir_with_options<F>(
    layout: &DataDirLayout,
    db: &DbHandle,
    new_recv_dir: &Path,
    options: RecvDirMigrationOptions,
    disk_free_reserve_mb: u64,
    mut on_progress: F,
) -> Result<RecvDirMigrationReport, StorageError>
where
    F: FnMut(MigrationProgress),
{
    let mut cfg = LimesConfig::load_or_default(&layout.config_path())?;
    let old_recv_dir = layout.recv_files_dir(cfg.storage.recv_dir.as_deref());
    validate_non_overlapping_dirs(&old_recv_dir, new_recv_dir)?;

    std::fs::create_dir_all(new_recv_dir)?;
    let clean_new_recv = normalize_migration_path(&std::fs::canonicalize(new_recv_dir)?);
    let clean_old_recv = if old_recv_dir.exists() {
        normalize_migration_path(&std::fs::canonicalize(&old_recv_dir)?)
    } else {
        normalize_migration_path(&old_recv_dir)
    };
    validate_non_overlapping_dirs(&clean_old_recv, &clean_new_recv)?;

    let mut files_migrated = 0usize;
    let mut bytes_migrated = 0u64;
    let mut db_rows_updated = 0usize;
    let mut source_files_deleted = 0usize;
    let mut source_delete_failed = 0usize;
    let mut deletable_sources: Vec<PathBuf> = Vec::new();

    if options.move_existing_files {
        let completed_recvs = db.with_reader(|conn| {
            let all_done = repo::list_file_transfers_by_state(conn, &[TransferState::Done])?;
            Ok(all_done
                .into_iter()
                .filter(|ft| ft.direction == TransferDirection::Recv)
                .collect::<Vec<_>>())
        })?;

        let mut plan: Vec<(String, PathBuf, PathBuf, u64, bool)> = Vec::new();
        let mut planned_dsts: HashSet<String> = HashSet::new();
        for ft in completed_recvs {
            let src = normalize_migration_path(Path::new(&ft.local_path));
            if !src.is_file() {
                continue;
            }
            let (raw_dst, in_old_recv) =
                match rewrite_path_prefix(&ft.local_path, &clean_old_recv, &clean_new_recv) {
                    Some(rewritten) => (PathBuf::from(rewritten), true),
                    None => match src.file_name() {
                        Some(name) => (clean_new_recv.join(name), false),
                        None => continue,
                    },
                };
            if paths_equal_normalized(&src, &raw_dst) {
                continue;
            }
            let dst = allocate_unique_migration_dst(&raw_dst, &planned_dsts, !in_old_recv);
            planned_dsts.insert(path_dedup_key(&dst));
            let len = std::fs::metadata(&src)?.len();
            plan.push((ft.transfer_id, src, dst, len, in_old_recv));
        }

        let total_files = plan.len();
        let total_bytes: u64 = plan.iter().map(|(_, _, _, l, _)| *l).sum();
        check_disk_space_for_receive(&clean_new_recv, total_bytes, disk_free_reserve_mb)?;

        let mut updates: Vec<(String, PathBuf, PathBuf, bool)> = Vec::with_capacity(plan.len());
        for (transfer_id, src, dst, expected_len, in_old_recv) in plan {
            let mut progress_cb = |chunk_bytes: u64| {
                bytes_migrated = bytes_migrated.saturating_add(chunk_bytes);
                on_progress(MigrationProgress {
                    files_copied: files_migrated,
                    total_files,
                    bytes_copied: bytes_migrated,
                    total_bytes,
                });
            };
            stream_copy_verified(&src, &dst, expected_len, &mut progress_cb)?;
            files_migrated += 1;
            on_progress(MigrationProgress {
                files_copied: files_migrated,
                total_files,
                bytes_copied: bytes_migrated,
                total_bytes,
            });
            updates.push((transfer_id, src, dst, in_old_recv));
        }

        if !updates.is_empty() {
            let now = now_unix_ms();
            let updated_sources = db.with_writer(|conn| {
                let tx = conn.transaction()?;
                let mut confirmed_sources = Vec::new();
                for (transfer_id, src, dst, in_old_recv) in &updates {
                    let new_path = dst.to_string_lossy().into_owned();
                    let affected = tx.execute(
                        "UPDATE file_transfers SET local_path = ?1, updated_at = ?2 WHERE transfer_id = ?3",
                        rusqlite::params![new_path, now, transfer_id],
                    )?;
                    db_rows_updated += affected;
                    if affected > 0 && *in_old_recv {
                        confirmed_sources.push(src.clone());
                    }
                }
                tx.commit()?;
                Ok(confirmed_sources)
            })?;
            deletable_sources = updated_sources;
        }
    }

    cfg.storage.recv_dir = Some(clean_new_recv.clone());
    cfg.save_atomic(&layout.config_path())?;

    if options.move_existing_files && options.delete_source_files && !deletable_sources.is_empty() {
        let mut seen = HashSet::new();
        for src in deletable_sources {
            let dedup_key = path_dedup_key(&src);
            if !seen.insert(dedup_key) {
                continue;
            }
            match std::fs::remove_file(&src) {
                Ok(()) => {
                    source_files_deleted += 1;
                    if let Some(parent) = src.parent() {
                        cleanup_empty_ancestors(parent, &clean_old_recv);
                    }
                }
                Err(err) => {
                    source_delete_failed += 1;
                    warn!(
                        src = %src.display(),
                        %err,
                        "Failed deleting migrated source file after verified copy"
                    );
                }
            }
        }
    }

    Ok(RecvDirMigrationReport {
        new_recv_dir: clean_new_recv,
        files_migrated,
        bytes_migrated,
        db_rows_updated,
        source_files_deleted,
        source_delete_failed,
    })
}
