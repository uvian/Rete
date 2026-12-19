//! Same-volume resumable `.part` file transfer writer with chunk verification & atomic rename.
//!
//! Enforces `docs/03-storage-and-schema.md` Section 2.2–2.4:
//! - Always writes `<final_path>.part` in the exact same directory as `final_path` (same volume).
//! - Pre-checks target disk free space against remaining bytes + `disk_free_reserve_mb`.
//! - Verifies every chunk's BLAKE3 digest before writing to disk.
//! - Tracks verified chunks in `chunk_bitmap` so interrupted transfers resume cleanly.
//! - Streams the complete `.part` file through BLAKE3 to verify `expected_file_hash` and
//!   `total_size` before executing an atomic rename to `final_path`.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{BufReader, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use lm_crypto::{ct_eq_hash, hash_reader_whole, verify_chunk};
use lm_proto::{
    HashBytes, MAX_CHUNK_SIZE, bitmap_all_received, bitmap_byte_len, bitmap_has_chunk,
    bitmap_set_chunk, chunk_count,
};

use crate::StorageError;
use crate::disk::check_disk_space_for_receive;
use crate::path_guard::allocate_unique_path;

/// Returns `<final_path>.part` by appending `.part` to the filename without stripping extensions.
pub fn part_path_for(final_path: &Path) -> PathBuf {
    let mut os: OsString = final_path.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

/// Computes the exact expected byte length of chunk `chunk_index`.
pub fn expected_chunk_len(
    total_size: u64,
    chunk_size: u32,
    chunk_index: u32,
) -> Result<usize, StorageError> {
    let total_chunks = chunk_count(total_size, chunk_size);
    if chunk_index >= total_chunks {
        return Err(StorageError::InvalidChunkIndex {
            chunk_index,
            total_chunks,
        });
    }
    let offset = u64::from(chunk_index).saturating_mul(u64::from(chunk_size));
    let remaining = total_size.saturating_sub(offset);
    let len = remaining.min(u64::from(chunk_size));
    usize::try_from(len).map_err(|_| StorageError::InvalidArgument("chunk length overflows usize"))
}

/// Computes total verified bytes represented by `bitmap` for `(total_size, chunk_size)`.
pub fn verified_bytes_from_bitmap(bitmap: &[u8], total_size: u64, chunk_size: u32) -> u64 {
    let total_chunks = chunk_count(total_size, chunk_size);
    let mut sum = 0u64;
    for idx in 0..total_chunks {
        if bitmap_has_chunk(bitmap, idx)
            && let Ok(len) = expected_chunk_len(total_size, chunk_size, idx)
        {
            sum = sum.saturating_add(len as u64);
        }
    }
    sum
}

/// Counts how many chunks in `0..total_chunks` are not yet set in `bitmap`.
pub fn missing_chunk_count(bitmap: &[u8], total_size: u64, chunk_size: u32) -> u32 {
    let total_chunks = chunk_count(total_size, chunk_size);
    (0..total_chunks)
        .filter(|&idx| !bitmap_has_chunk(bitmap, idx))
        .count() as u32
}

/// Active receiver-side `.part` writer supporting crash/restart resumption and atomic commit.
pub struct PartTransferWriter {
    final_path: PathBuf,
    part_path: PathBuf,
    file: File,
    total_size: u64,
    chunk_size: u32,
    expected_file_hash: HashBytes,
    chunk_bitmap: Vec<u8>,
}

impl PartTransferWriter {
    /// Opens or resumes `<final_path>.part`, checking target disk free space against remaining bytes.
    pub fn open_or_resume(
        final_path: PathBuf,
        total_size: u64,
        chunk_size: u32,
        expected_file_hash: HashBytes,
        existing_bitmap: Vec<u8>,
        disk_free_reserve_mb: u64,
    ) -> Result<Self, StorageError> {
        if chunk_size == 0 || chunk_size > MAX_CHUNK_SIZE {
            return Err(StorageError::InvalidArgument(
                "chunk_size must be in 1..=MAX_CHUNK_SIZE",
            ));
        }

        let parent = final_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or(StorageError::InvalidArgument(
                "final_path must have a parent directory",
            ))?;
        std::fs::create_dir_all(parent)?;

        let total_chunks = chunk_count(total_size, chunk_size);
        let mut chunk_bitmap = existing_bitmap;
        let min_len = bitmap_byte_len(total_chunks);
        if chunk_bitmap.len() < min_len {
            chunk_bitmap.resize(min_len, 0);
        }

        let part_path = part_path_for(&final_path);
        let on_disk_len = std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
        let already_written =
            verified_bytes_from_bitmap(&chunk_bitmap, total_size, chunk_size).min(on_disk_len);
        let remaining_bytes = total_size.saturating_sub(already_written);
        check_disk_space_for_receive(parent, remaining_bytes, disk_free_reserve_mb)?;

        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&part_path)?;

        Ok(Self {
            final_path,
            part_path,
            file,
            total_size,
            chunk_size,
            expected_file_hash,
            chunk_bitmap,
        })
    }

    pub fn final_path(&self) -> &Path {
        &self.final_path
    }

    pub fn part_path(&self) -> &Path {
        &self.part_path
    }

    pub fn chunk_bitmap(&self) -> &[u8] {
        &self.chunk_bitmap
    }

    pub fn total_chunks(&self) -> u32 {
        chunk_count(self.total_size, self.chunk_size)
    }

    pub fn transferred_bytes(&self) -> u64 {
        verified_bytes_from_bitmap(&self.chunk_bitmap, self.total_size, self.chunk_size)
    }

    pub fn is_complete(&self) -> bool {
        bitmap_all_received(&self.chunk_bitmap, self.total_chunks())
    }

    /// Verifies `data` against `expected_chunk_hash`, writes it at the chunk's byte offset in
    /// `<final_path>.part`, marks the chunk bit, and returns total verified bytes so far.
    pub fn write_verified_chunk(
        &mut self,
        chunk_index: u32,
        data: &[u8],
        expected_chunk_hash: &HashBytes,
    ) -> Result<u64, StorageError> {
        let expected_len = expected_chunk_len(self.total_size, self.chunk_size, chunk_index)?;
        if data.len() != expected_len {
            return Err(StorageError::InvalidChunkSize {
                chunk_index,
                expected: expected_len,
                actual: data.len(),
            });
        }
        if !verify_chunk(data, expected_chunk_hash) {
            return Err(StorageError::ChunkHashMismatch { chunk_index });
        }

        let offset = u64::from(chunk_index).saturating_mul(u64::from(self.chunk_size));
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.write_all(data)?;
        self.file.flush()?;

        bitmap_set_chunk(&mut self.chunk_bitmap, chunk_index);
        Ok(self.transferred_bytes())
    }

    /// Flushes and syncs `.part` data to disk so a subsequent process restart can resume cleanly.
    pub fn sync_data(&self) -> Result<(), StorageError> {
        self.file.sync_data()?;
        Ok(())
    }

    /// Verifies that every chunk is present, performs a full streaming BLAKE3 verification of the
    /// `.part` file against `expected_file_hash` and `total_size`, closes the handle, and executes
    /// a same-volume atomic rename to the final destination path.
    pub fn finalize_and_rename(mut self) -> Result<PathBuf, StorageError> {
        let total_chunks = self.total_chunks();
        if !bitmap_all_received(&self.chunk_bitmap, total_chunks) {
            let missing = missing_chunk_count(&self.chunk_bitmap, self.total_size, self.chunk_size);
            return Err(StorageError::TransferIncomplete {
                missing_chunks: missing,
            });
        }

        // Ensure exact file length (also handles 0-byte empty files cleanly).
        self.file.set_len(self.total_size)?;
        self.file.sync_all()?;

        self.file.seek(SeekFrom::Start(0))?;
        let (actual_size, actual_hash) = hash_reader_whole(BufReader::new(&mut self.file))?;
        if actual_size != self.total_size {
            return Err(StorageError::FileSizeMismatch {
                expected: self.total_size,
                actual: actual_size,
            });
        }
        if !ct_eq_hash(&actual_hash, &self.expected_file_hash) {
            return Err(StorageError::FileHashMismatch {
                expected: blake3::Hash::from(self.expected_file_hash)
                    .to_hex()
                    .to_string(),
                actual: blake3::Hash::from(actual_hash).to_hex().to_string(),
            });
        }

        // Explicitly drop file handle before rename (required on Windows).
        let part_path = self.part_path;
        let desired_final = self.final_path;
        drop(self.file);

        let target_final = if desired_final.exists() {
            allocate_unique_path(&desired_final)
        } else {
            desired_final
        };

        std::fs::rename(&part_path, &target_final)?;
        Ok(target_final)
    }

    /// Cancels and removes the `.part` file on disk.
    pub fn abort_and_remove(self) -> Result<(), StorageError> {
        let part_path = self.part_path;
        drop(self.file);
        match std::fs::remove_file(&part_path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(StorageError::Io(err)),
        }
    }
}
