//! SQLite single-writer + `r2d2_sqlite` read-pool engine with mandatory WAL/FTS5 PRAGMAs.

use std::path::Path;
use std::sync::{Arc, Mutex};

use r2d2::{CustomizeConnection, Pool};
use r2d2_sqlite::SqliteConnectionManager;
use rusqlite::{Connection, OpenFlags};

use crate::StorageError;
use crate::migrations::run_migrations_with_backup;

/// Required SQLite PRAGMAs applied to every writer connection.
const WRITER_PRAGMAS: &str = "
    PRAGMA journal_mode = WAL;
    PRAGMA synchronous = NORMAL;
    PRAGMA foreign_keys = ON;
    PRAGMA busy_timeout = 5000;
    PRAGMA temp_store = MEMORY;
";

/// Required SQLite PRAGMAs applied to every pooled read-only connection.
const READER_PRAGMAS: &str = "
    PRAGMA journal_mode = WAL;
    PRAGMA synchronous = NORMAL;
    PRAGMA foreign_keys = ON;
    PRAGMA busy_timeout = 5000;
    PRAGMA temp_store = MEMORY;
    PRAGMA query_only = ON;
";

/// Connection customizer ensuring every pooled reader sets the frozen PRAGMAs.
#[derive(Debug, Default)]
struct ReaderPragmaCustomizer;

impl CustomizeConnection<Connection, rusqlite::Error> for ReaderPragmaCustomizer {
    fn on_acquire(&self, conn: &mut Connection) -> Result<(), rusqlite::Error> {
        conn.execute_batch(READER_PRAGMAS)
    }
}

/// Applies the frozen Limes PRAGMAs to a standalone writable SQLite connection.
pub fn apply_writer_pragmas(conn: &Connection) -> Result<(), StorageError> {
    conn.execute_batch(WRITER_PRAGMAS)?;
    Ok(())
}

/// Cloneable handle encapsulating a serialized single writer and concurrent read pool.
#[derive(Clone)]
pub struct DbHandle {
    writer: Arc<Mutex<Connection>>,
    readers: Pool<SqliteConnectionManager>,
}

impl DbHandle {
    /// Opens (or initializes) a Limes SQLite database at `db_path`, applies all PRAGMAs,
    /// runs schema migrations, and creates the `r2d2_sqlite` reader pool.
    pub fn open(db_path: &Path, max_read_conns: u32) -> Result<Self, StorageError> {
        if let Some(parent) = db_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }

        let mut writer_conn = Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        apply_writer_pragmas(&writer_conn)?;
        run_migrations_with_backup(&mut writer_conn, Some(db_path))?;
        crate::repo::ensure_workbench_fts(&mut writer_conn)?;

        let manager = SqliteConnectionManager::file(db_path);
        let readers = Pool::builder()
            .max_size(max_read_conns.max(1))
            .connection_customizer(Box::new(ReaderPragmaCustomizer))
            .build(manager)?;

        Ok(Self {
            writer: Arc::new(Mutex::new(writer_conn)),
            readers,
        })
    }

    /// Executes a synchronous closure holding the serialized writer connection.
    pub fn with_writer<F, T>(&self, f: F) -> Result<T, StorageError>
    where
        F: FnOnce(&mut Connection) -> Result<T, StorageError>,
    {
        let mut guard = self.writer.lock().map_err(|_| StorageError::LockPoisoned)?;
        f(&mut guard)
    }

    /// Executes a synchronous closure using a pooled read-only connection.
    pub fn with_reader<F, T>(&self, f: F) -> Result<T, StorageError>
    where
        F: FnOnce(&Connection) -> Result<T, StorageError>,
    {
        let conn = self.readers.get()?;
        f(&conn)
    }

    /// Offloads a write transaction onto Tokio's blocking thread pool.
    pub async fn with_writer_async<F, T>(&self, f: F) -> Result<T, StorageError>
    where
        F: FnOnce(&mut Connection) -> Result<T, StorageError> + Send + 'static,
        T: Send + 'static,
    {
        let handle = self.clone();
        tokio::task::spawn_blocking(move || handle.with_writer(f))
            .await
            .map_err(|e| StorageError::TaskJoin(e.to_string()))?
    }

    /// Offloads a read query onto Tokio's blocking thread pool.
    pub async fn with_reader_async<F, T>(&self, f: F) -> Result<T, StorageError>
    where
        F: FnOnce(&Connection) -> Result<T, StorageError> + Send + 'static,
        T: Send + 'static,
    {
        let handle = self.clone();
        tokio::task::spawn_blocking(move || handle.with_reader(f))
            .await
            .map_err(|e| StorageError::TaskJoin(e.to_string()))?
    }

    /// Flushes and truncates the WAL journal into the main database file.
    pub fn checkpoint_wal_truncate(&self) -> Result<(), StorageError> {
        self.with_writer(|conn| {
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
            Ok(())
        })
    }

    /// Compacts the database file via SQLite `VACUUM`.
    pub fn vacuum(&self) -> Result<(), StorageError> {
        self.with_writer(|conn| {
            conn.execute_batch("VACUUM;")?;
            Ok(())
        })
    }

    /// Produces a consistent online snapshot of the database using `VACUUM INTO`.
    pub fn vacuum_into(&self, destination: &Path) -> Result<(), StorageError> {
        let dest_str = destination
            .to_str()
            .ok_or(StorageError::InvalidArgument("non-UTF8 snapshot path"))?
            .to_string();
        if destination.exists() {
            std::fs::remove_file(destination)?;
        }
        self.with_writer(|conn| {
            conn.execute("VACUUM INTO ?1", rusqlite::params![dest_str])?;
            Ok(())
        })
    }
}
