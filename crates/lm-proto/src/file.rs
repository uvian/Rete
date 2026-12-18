//! Stream `0x02` resumable file and folder transfer frames and chunk bitmap helpers.

use serde::{Deserialize, Serialize};

use crate::{HashBytes, MAX_CHUNK_SIZE, ProtoError};

/// Top-level enum for all frames exchanged over Stream `0x02` (File Transfer).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileTransferFrame {
    Offer(FileOffer),
    Accept(FileAccept),
    Reject(FileReject),
    Chunk(FileChunk),
    Complete(FileComplete),
    Cancel { file_id: String },
}

/// Metadata offer initiating a file (or folder entry) transfer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOffer {
    pub transfer_id: String,
    pub msg_id: String,
    pub file_id: String,
    pub file_name: String,
    /// Relative path inside a folder transfer (empty for single-file transfers).
    pub rel_path: String,
    pub size: u64,
    pub blake3_file_hash: HashBytes,
    pub chunk_size: u32,
    pub is_cas_media: bool,
    pub mime_type: String,
}

impl FileOffer {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.file_id.is_empty() {
            return Err(ProtoError::InvalidField {
                field: "file_id",
                reason: "must not be empty",
            });
        }
        if self.file_name.is_empty() {
            return Err(ProtoError::InvalidField {
                field: "file_name",
                reason: "must not be empty",
            });
        }
        if self.chunk_size == 0 || self.chunk_size > MAX_CHUNK_SIZE {
            return Err(ProtoError::InvalidField {
                field: "chunk_size",
                reason: "must be in 1..=MAX_CHUNK_SIZE",
            });
        }
        Ok(())
    }

    /// Number of chunks required for this offer (0 for an empty 0-byte file).
    pub fn chunk_count(&self) -> u32 {
        chunk_count(self.size, self.chunk_size)
    }
}

/// Receiver acceptance with optional resume `chunk_bitmap` or instant-match flag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileAccept {
    pub file_id: String,
    /// Bit `i == 1` indicates chunk `i` is already verified on disk.
    pub chunk_bitmap: Vec<u8>,
    /// True when the receiver matched an existing verified local copy by BLAKE3 hash.
    pub instant_matched: bool,
}

/// Reason a receiver rejected a `FileOffer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FileRejectReason {
    /// Target volume free space `< file_size + disk_free_reserve_mb`.
    DiskFull,
    UserDeclined,
    TooLargeForAutoAccept,
    Blocked,
    InvalidPath,
    UnsupportedChunkSize,
    Canceled,
    IoError,
}

/// Rejection frame sent in reply to a `FileOffer`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileReject {
    pub file_id: String,
    pub reason: FileRejectReason,
    pub detail: String,
}

/// Individual verified chunk of a file stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChunk {
    pub file_id: String,
    pub chunk_index: u32,
    pub blake3_chunk: HashBytes,
    pub data: Vec<u8>,
}

/// Final completion confirmation after all chunks are sent/verified.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileComplete {
    pub file_id: String,
    pub blake3_file_hash: HashBytes,
    pub verified_size: u64,
}

/// Computes the number of chunks for `total_size` bytes given `chunk_size` (returns 0 if either is 0).
pub fn chunk_count(total_size: u64, chunk_size: u32) -> u32 {
    if total_size == 0 || chunk_size == 0 {
        return 0;
    }
    let cs = u64::from(chunk_size);
    let count = total_size.div_ceil(cs);
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// Minimum byte length of a chunk bitmap holding `total_chunks` bits.
pub fn bitmap_byte_len(total_chunks: u32) -> usize {
    (total_chunks as usize).div_ceil(8)
}

/// Marks `chunk_index` as received in `bitmap`, growing the bitmap if necessary.
pub fn bitmap_set_chunk(bitmap: &mut Vec<u8>, chunk_index: u32) {
    let byte_idx = (chunk_index / 8) as usize;
    let bit_idx = (chunk_index % 8) as u8;
    if bitmap.len() <= byte_idx {
        bitmap.resize(byte_idx + 1, 0);
    }
    bitmap[byte_idx] |= 1u8 << bit_idx;
}

/// Returns `true` if `chunk_index` is marked as received in `bitmap`.
pub fn bitmap_has_chunk(bitmap: &[u8], chunk_index: u32) -> bool {
    let byte_idx = (chunk_index / 8) as usize;
    let bit_idx = (chunk_index % 8) as u8;
    bitmap
        .get(byte_idx)
        .is_some_and(|byte| (byte & (1u8 << bit_idx)) != 0)
}

/// Returns `true` if every chunk in `0..total_chunks` is marked received in `bitmap`.
pub fn bitmap_all_received(bitmap: &[u8], total_chunks: u32) -> bool {
    (0..total_chunks).all(|idx| bitmap_has_chunk(bitmap, idx))
}
