//! BLAKE3 identity derivation, team `network_hash` isolation, and streaming chunked file hashing.

use std::io::Read;

use lm_proto::{DOMAIN_NETWORK_HASH, DeviceId, HashBytes, MAX_CHUNK_SIZE, PublicKeyBytes, UserId};

use crate::CryptoError;

/// Internal reusable read buffer size for single-pass streaming BLAKE3 hashing (64 KiB).
const STREAM_BUF_SIZE: usize = 64 * 1024;

/// Computes the 32-byte BLAKE3 hash of an arbitrary byte slice.
pub fn blake3_hash(data: &[u8]) -> HashBytes {
    blake3::hash(data).into()
}

/// Derives `UserID = BLAKE3(user_pk)` (32 bytes).
pub fn derive_user_id(user_pk: &PublicKeyBytes) -> UserId {
    blake3::hash(user_pk).into()
}

/// Derives `DeviceID = BLAKE3(dev_pk)` (32 bytes).
pub fn derive_device_id(dev_pk: &PublicKeyBytes) -> DeviceId {
    blake3::hash(dev_pk).into()
}

/// Derives the team isolation digest `BLAKE3("limes-net:" || network_id)`.
///
/// An empty string `""` produces the default zero-config LAN digest shared by all
/// unconfigured clients; setting any non-empty passphrase isolates discovery and QUIC handshakes.
pub fn derive_network_hash(network_id: &str) -> HashBytes {
    let mut hasher = blake3::Hasher::new();
    hasher.update(DOMAIN_NETWORK_HASH);
    hasher.update(network_id.as_bytes());
    hasher.finalize().into()
}

/// Constant-time verification of a single chunk's BLAKE3 digest.
pub fn verify_chunk(data: &[u8], expected_hash: &HashBytes) -> bool {
    let actual = blake3::hash(data);
    actual == blake3::Hash::from(*expected_hash)
}

/// Constant-time equality comparison for two 32-byte BLAKE3 digests/MACs.
pub fn ct_eq_hash(a: &HashBytes, b: &HashBytes) -> bool {
    blake3::Hash::from(*a) == blake3::Hash::from(*b)
}

/// Per-chunk digest entry produced by [`hash_reader_chunked`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkHashInfo {
    pub chunk_index: u32,
    pub size: u32,
    pub hash: HashBytes,
}

/// Result of single-pass streaming whole-file + per-chunk BLAKE3 hashing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkedFileHash {
    pub total_size: u64,
    pub chunk_size: u32,
    pub file_hash: HashBytes,
    pub chunks: Vec<ChunkHashInfo>,
}

/// Streams `reader` in a single pass using a bounded 64 KiB buffer, computing both the
/// whole-file BLAKE3 hash and individual BLAKE3 hashes for every `chunk_size` slice.
pub fn hash_reader_chunked<R: Read>(
    mut reader: R,
    chunk_size: u32,
) -> Result<ChunkedFileHash, CryptoError> {
    if chunk_size == 0 || chunk_size > MAX_CHUNK_SIZE {
        return Err(CryptoError::InvalidChunkSize(chunk_size));
    }

    let chunk_size_usize = chunk_size as usize;
    let mut buf = vec![0u8; STREAM_BUF_SIZE.min(chunk_size_usize)];
    let mut file_hasher = blake3::Hasher::new();
    let mut chunk_hasher = blake3::Hasher::new();
    let mut chunks = Vec::new();

    let mut total_size: u64 = 0;
    let mut chunk_filled: usize = 0;
    let mut chunk_index: u32 = 0;

    loop {
        let remaining_in_chunk = chunk_size_usize - chunk_filled;
        let to_read = buf.len().min(remaining_in_chunk);
        let n = reader.read(&mut buf[..to_read])?;
        if n == 0 {
            break;
        }

        let slice = &buf[..n];
        file_hasher.update(slice);
        chunk_hasher.update(slice);
        total_size = total_size.saturating_add(n as u64);
        chunk_filled += n;

        if chunk_filled == chunk_size_usize {
            let hash: HashBytes = chunk_hasher.finalize().into();
            chunks.push(ChunkHashInfo {
                chunk_index,
                size: chunk_size,
                hash,
            });
            chunk_hasher.reset();
            chunk_filled = 0;
            chunk_index = chunk_index
                .checked_add(1)
                .ok_or(CryptoError::InvalidChunkSize(chunk_size))?;
        }
    }

    if chunk_filled > 0 {
        let hash: HashBytes = chunk_hasher.finalize().into();
        let size =
            u32::try_from(chunk_filled).map_err(|_| CryptoError::InvalidChunkSize(chunk_size))?;
        chunks.push(ChunkHashInfo {
            chunk_index,
            size,
            hash,
        });
    }

    Ok(ChunkedFileHash {
        total_size,
        chunk_size,
        file_hash: file_hasher.finalize().into(),
        chunks,
    })
}

/// Streams `reader` in bounded 64 KiB blocks to compute `(total_size, whole_file_blake3_hash)`.
///
/// Used by receivers to verify a completed `.part` file before atomic rename.
pub fn hash_reader_whole<R: Read>(mut reader: R) -> Result<(u64, HashBytes), CryptoError> {
    let mut buf = vec![0u8; STREAM_BUF_SIZE];
    let mut hasher = blake3::Hasher::new();
    let mut total_size: u64 = 0;

    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total_size = total_size.saturating_add(n as u64);
    }

    Ok((total_size, hasher.finalize().into()))
}
