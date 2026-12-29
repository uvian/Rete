//! Ordered, transactional SQLite schema migration runner.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use tracing::info;

use crate::StorageError;

/// Frozen schema migrations applied in strictly ascending version order.
pub const MIGRATIONS: &[(i64, &str)] = &[
    (1, include_str!("../migrations/0001_init.sql")),
    (
        2,
        include_str!("../migrations/0002_social_and_workbench.sql"),
    ),
    (
        3,
        include_str!("../migrations/0003_file_transfer_remote_copy.sql"),
    ),
    (4, include_str!("../migrations/0004_message_sort_ts.sql")),
    (
        5,
        include_str!("../migrations/0005_conversation_hidden.sql"),
    ),
    (
        6,
        include_str!("../migrations/0006_file_transfer_hidden_in_center.sql"),
    ),
    (7, include_str!("../migrations/0007_group_profile.sql")),
];

/// Current highest schema version bundled in `lm-storage`.
pub const LATEST_SCHEMA_VERSION: i64 = 7;

fn table_has_column(conn: &Connection, table: &str, column: &str) -> Result<bool, StorageError> {
    let sql = format!("PRAGMA table_info({table})");
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name.eq_ignore_ascii_case(column) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Computes the automatic pre-migration backup file path (e.g. `limes.db` -> `limes.db.v1.bak`).
pub fn pre_migration_backup_path(db_path: &Path, from_version: i64) -> PathBuf {
    let file_name = db_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("limes.db");
    db_path.with_file_name(format!("{file_name}.v{from_version}.bak"))
}

pub(crate) fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Applies all unapplied SQL migrations in ascending version order inside explicit transactions.
pub fn run_migrations(conn: &mut Connection) -> Result<i64, StorageError> {
    run_migrations_with_backup(conn, None)
}

/// Applies pending SQL migrations in ascending version order, automatically writing a consistent
/// `<db_file>.v{N}.bak` snapshot via `VACUUM INTO` before upgrading an existing older database.
pub fn run_migrations_with_backup(
    conn: &mut Connection,
    db_path: Option<&Path>,
) -> Result<i64, StorageError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version    INTEGER PRIMARY KEY,
            applied_at INTEGER NOT NULL
        );",
    )?;

    let mut applied = HashSet::new();
    {
        let mut stmt = conn.prepare("SELECT version FROM schema_migrations")?;
        let rows = stmt.query_map([], |row| row.get::<_, i64>(0))?;
        for row in rows {
            applied.insert(row?);
        }
    }

    let mut current_version = applied.iter().copied().max().unwrap_or(0);
    let has_pending = MIGRATIONS.iter().any(|(v, _)| !applied.contains(v));

    // Automatically create a clean self-contained backup `limes.db.v{N}.bak` before upgrading
    // an existing database from an older schema version (`N >= 1`).
    if has_pending
        && current_version > 0
        && let Some(path) = db_path
        && path.is_file()
    {
        let bak_path = pre_migration_backup_path(path, current_version);
        if !bak_path.exists() {
            let bak_tmp = bak_path.with_file_name(format!(
                "{}.{}.tmp",
                bak_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("limes.db.bak"),
                ulid::Ulid::new()
            ));
            let bak_tmp_str = bak_tmp
                .to_str()
                .ok_or(StorageError::InvalidArgument("non-UTF8 backup path"))?
                .to_string();
            let _ = std::fs::remove_file(&bak_tmp);
            if let Err(err) = conn.execute("VACUUM INTO ?1", rusqlite::params![bak_tmp_str]) {
                let _ = std::fs::remove_file(&bak_tmp);
                return Err(StorageError::MigrationFailed {
                    version: LATEST_SCHEMA_VERSION,
                    reason: format!("pre-migration backup failed: {err}"),
                });
            }
            if let Err(err) = std::fs::rename(&bak_tmp, &bak_path) {
                let _ = std::fs::remove_file(&bak_tmp);
                return Err(StorageError::Io(err));
            }
            info!(
                from_version = current_version,
                to_version = LATEST_SCHEMA_VERSION,
                backup = %bak_path.display(),
                "created automatic pre-migration SQLite backup"
            );
        }
    }

    for &(version, sql) in MIGRATIONS {
        if applied.contains(&version) {
            continue;
        }
        let tx = conn.transaction()?;
        if version == 7 {
            if !table_has_column(&tx, "groups", "avatar_hash")? {
                tx.execute_batch("ALTER TABLE groups ADD COLUMN avatar_hash TEXT;")
                    .map_err(|err| StorageError::MigrationFailed {
                        version,
                        reason: err.to_string(),
                    })?;
            }
            if !table_has_column(&tx, "groups", "description")? {
                tx.execute_batch(
                    "ALTER TABLE groups ADD COLUMN description TEXT NOT NULL DEFAULT '';",
                )
                .map_err(|err| StorageError::MigrationFailed {
                    version,
                    reason: err.to_string(),
                })?;
            }
        } else {
            let skip_sql =
                version == 6 && table_has_column(&tx, "file_transfers", "hidden_in_center")?;
            if !skip_sql && let Err(err) = tx.execute_batch(sql) {
                return Err(StorageError::MigrationFailed {
                    version,
                    reason: err.to_string(),
                });
            }
        }
        let applied_at = now_unix_ms();
        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
            rusqlite::params![version, applied_at],
        )
        .map_err(|err| StorageError::MigrationFailed {
            version,
            reason: err.to_string(),
        })?;
        tx.commit()?;
        info!(version, "applied lm-storage SQLite schema migration");
        current_version = current_version.max(version);
    }

    Ok(current_version)
}
