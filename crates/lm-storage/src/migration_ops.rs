//! Data directory migration (`<DataDir>`), receive directory migration (`recv_dir`),
//! storage space analytics, and log/database cleanup operations.
//!
//! Strictly implements `docs/03-storage-and-schema.md` Section 5.1, 5.2, and 5.4.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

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

/// Result returned by `migrate_data_dir`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataDirMigrationReport {
    pub source_dir: PathBuf,
    pub target_dir: PathBuf,
    pub files_copied: usize,
    pub bytes_copied: u64,
    pub verified_schema_version: i64,
}

/// Result returned by `migrate_recv_dir`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecvDirMigrationReport {
    pub new_recv_dir: PathBuf,
    pub files_migrated: usize,
    pub bytes_migrated: u64,
    pub db_rows_updated: usize,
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

/// Performs one-click `<DataDir>` migration (`docs/03-storage-and-schema.md` Section 5.2):
/// 1. Checkpoints WAL with `PRAGMA wal_checkpoint(TRUNCATE)` on the source database (caller should
///    quiesce background writes and drop live `Storage` handles beforehand so Windows file handles
///    are flushed and released cleanly; we also run a fresh checkpoint if `limes.db` exists).
/// 2. Checks target volume free space (`total_bytes + disk_free_reserve_mb`).
/// 3. Streams every file to `target_dir` with per-file byte count verification and progress callback.
/// 4. Opens & verifies the migrated SQLite DB (`PRAGMA quick_check` + `schema_migrations`).
/// 5. Atomically updates `bootstrap_toml_path` to point to `target_dir` ONLY after verification passes.
///
/// Never deletes `source_dir` automatically — any failure leaves `source_dir` and `bootstrap.toml` intact.
pub fn migrate_data_dir<F>(
    source_dir: &Path,
    target_dir: &Path,
    bootstrap_toml_path: &Path,
    disk_free_reserve_mb: u64,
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

    let canon_src = std::fs::canonicalize(source_dir)?;
    if target_dir.exists() {
        let canon_tgt = std::fs::canonicalize(target_dir)?;
        if canon_tgt == canon_src {
            return Err(StorageError::MigrationAborted(
                "target directory is identical to source directory".to_string(),
            ));
        }
        if canon_tgt.starts_with(&canon_src) || canon_src.starts_with(&canon_tgt) {
            return Err(StorageError::MigrationAborted(
                "target directory must not overlap source directory".to_string(),
            ));
        }
    }

    // 1. Force WAL checkpoint(TRUNCATE) on source DB before copying.
    let src_layout = DataDirLayout::new(&canon_src);
    if src_layout.db_path().is_file() {
        let conn = rusqlite::Connection::open(src_layout.db_path())?;
        crate::db::apply_writer_pragmas(&conn)?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        drop(conn);
    }

    // 2. Inventory source files & verify target disk free space.
    let files = collect_files_recursive(&canon_src)?;
    let total_files = files.len();
    let total_bytes: u64 = files.iter().map(|(_, len)| *len).sum();

    std::fs::create_dir_all(target_dir)?;
    let canon_tgt = std::fs::canonicalize(target_dir)?;
    if canon_tgt.starts_with(&canon_src) || canon_src.starts_with(&canon_tgt) {
        return Err(StorageError::MigrationAborted(
            "target directory must not overlap source directory".to_string(),
        ));
    }
    check_disk_space_for_receive(&canon_tgt, total_bytes, disk_free_reserve_mb)?;

    // 3. Stream copy all files with exact byte verification.
    let mut files_copied = 0usize;
    let mut bytes_copied = 0u64;
    for (rel, expected_len) in &files {
        let src_path = canon_src.join(rel);
        let dst_path = canon_tgt.join(rel);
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

    // 4. Reconnect and verify integrity of migrated SQLite DB.
    let tgt_layout = DataDirLayout::new(&canon_tgt);
    tgt_layout.ensure_dirs()?;
    let verified_schema_version = if tgt_layout.db_path().is_file() {
        let db = DbHandle::open(&tgt_layout.db_path(), 1)?;
        db.with_reader(|conn| {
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
        })?
    } else {
        0
    };

    // 5. Atomically flip bootstrap.toml pointer only after full verification succeeded.
    let bootstrap = BootstrapConfig {
        data_dir: canon_tgt.clone(),
    };
    bootstrap.save_atomic(bootstrap_toml_path)?;

    Ok(DataDirMigrationReport {
        source_dir: canon_src,
        target_dir: canon_tgt,
        files_copied,
        bytes_copied,
        verified_schema_version,
    })
}

/// Updates `storage.recv_dir` in `limes.toml` and optionally migrates historical received files
/// with byte verification before updating `file_transfers.local_path` in SQLite.
pub fn migrate_recv_dir_sync<F>(
    layout: &DataDirLayout,
    db: &DbHandle,
    new_recv_dir: &Path,
    move_existing_files: bool,
    disk_free_reserve_mb: u64,
    mut on_progress: F,
) -> Result<RecvDirMigrationReport, StorageError>
where
    F: FnMut(MigrationProgress),
{
    let mut cfg = LimesConfig::load_or_default(&layout.config_path())?;
    let old_recv_dir = layout.recv_files_dir(cfg.storage.recv_dir.as_deref());
    std::fs::create_dir_all(new_recv_dir)?;

    let mut files_migrated = 0usize;
    let mut bytes_migrated = 0u64;
    let mut db_rows_updated = 0usize;

    if move_existing_files {
        let completed_recvs = db.with_reader(|conn| {
            let all_done = repo::list_file_transfers_by_state(conn, &[TransferState::Done])?;
            Ok(all_done
                .into_iter()
                .filter(|ft| ft.direction == TransferDirection::Recv)
                .collect::<Vec<_>>())
        })?;

        let mut plan: Vec<(String, PathBuf, PathBuf, u64)> = Vec::new();
        for ft in completed_recvs {
            let src = PathBuf::from(&ft.local_path);
            if !src.is_file() {
                continue;
            }
            let rel = match src.strip_prefix(&old_recv_dir) {
                Ok(r) => r.to_path_buf(),
                Err(_) => match src.file_name() {
                    Some(name) => PathBuf::from(name),
                    None => continue,
                },
            };
            let dst = new_recv_dir.join(rel);
            if dst == src {
                continue;
            }
            let len = std::fs::metadata(&src)?.len();
            plan.push((ft.transfer_id, src, dst, len));
        }

        let total_files = plan.len();
        let total_bytes: u64 = plan.iter().map(|(_, _, _, l)| *l).sum();
        check_disk_space_for_receive(new_recv_dir, total_bytes, disk_free_reserve_mb)?;

        let mut updates: Vec<(String, String)> = Vec::with_capacity(plan.len());
        for (transfer_id, src, dst, expected_len) in &plan {
            let mut progress_cb = |chunk_bytes: u64| {
                bytes_migrated = bytes_migrated.saturating_add(chunk_bytes);
                on_progress(MigrationProgress {
                    files_copied: files_migrated,
                    total_files,
                    bytes_copied: bytes_migrated,
                    total_bytes,
                });
            };
            stream_copy_verified(src, dst, *expected_len, &mut progress_cb)?;
            files_migrated += 1;
            on_progress(MigrationProgress {
                files_copied: files_migrated,
                total_files,
                bytes_copied: bytes_migrated,
                total_bytes,
            });
            updates.push((transfer_id.clone(), dst.to_string_lossy().into_owned()));
        }

        if !updates.is_empty() {
            let now = now_unix_ms();
            db.with_writer(|conn| {
                let tx = conn.transaction()?;
                for (transfer_id, new_path) in &updates {
                    db_rows_updated += tx.execute(
                        "UPDATE file_transfers SET local_path = ?1, updated_at = ?2 WHERE transfer_id = ?3",
                        rusqlite::params![new_path, now, transfer_id],
                    )?;
                }
                tx.commit()?;
                Ok(())
            })?;
        }
    }

    cfg.storage.recv_dir = Some(new_recv_dir.to_path_buf());
    cfg.save_atomic(&layout.config_path())?;

    Ok(RecvDirMigrationReport {
        new_recv_dir: new_recv_dir.to_path_buf(),
        files_migrated,
        bytes_migrated,
        db_rows_updated,
    })
}
