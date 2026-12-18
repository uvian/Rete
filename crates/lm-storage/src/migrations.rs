//! Ordered, transactional SQLite schema migration runner.

use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use tracing::info;

use crate::StorageError;

/// Frozen schema migrations applied in strictly ascending version order.
pub const MIGRATIONS: &[(i64, &str)] = &[(1, include_str!("../migrations/0001_init.sql"))];

/// Current highest schema version bundled in `lm-storage`.
pub const LATEST_SCHEMA_VERSION: i64 = 1;

pub(crate) fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Applies all unapplied SQL migrations in ascending version order inside explicit transactions.
pub fn run_migrations(conn: &mut Connection) -> Result<i64, StorageError> {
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

    for &(version, sql) in MIGRATIONS {
        if applied.contains(&version) {
            continue;
        }
        let tx = conn.transaction()?;
        if let Err(err) = tx.execute_batch(sql) {
            return Err(StorageError::MigrationFailed {
                version,
                reason: err.to_string(),
            });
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
