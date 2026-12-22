//! Stream `0x02` resumable chunked large-file transfer integrated with `lm-storage`.
//!
//! Enforces `docs/02-protocol-and-relay-spec.md` Section 4 (`0x02`) and
//! `docs/03-storage-and-schema.md` Section 2.2–2.4:
//! - Single-pass streaming BLAKE3 hashing on sender (`spawn_blocking`, bounded RAM).
//! - Receiver strict path sanitization (`resolve_safe_recv_path`), disk-free-space pre-check
//!   (`available >= remaining + disk_free_reserve_mb`, replying `FileReject(DiskFull)`), verified
//!   instant-match deduplication, and resumable `.part` transfer via `PartTransferWriter` +
//!   SQLite `file_transfers.chunk_bitmap`.
//! - Pipelined blocking disk I/O so QUIC network streaming and disk/BLAKE3 verification overlap
//!   without ever blocking Tokio executor threads.
//! - Full-file streaming BLAKE3 verification on `.part` followed by same-volume atomic rename.

use std::fs::File;
use std::future::Future;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use lm_crypto::{blake3_hash, ct_eq_hash, hash_reader_whole};
use lm_proto::{
    DEFAULT_CHUNK_SIZE, DeviceId, FileAccept, FileChunk, FileComplete, FileOffer, FileReject,
    FileRejectReason, FileTransferFrame, HashBytes, MAX_CHUNK_SIZE, StreamTag, bitmap_has_chunk,
    chunk_count,
};
use lm_storage::{
    ConversationRecord, ConversationType, DEFAULT_DISK_FREE_RESERVE_MB, FileTransferRecord,
    MessageRecord, MessageStatus, MessageType, PartTransferWriter, Storage, StorageError,
    TransferDirection, TransferState, check_disk_space_against, check_disk_space_for_receive,
    expected_chunk_len, part_path_for, resolve_safe_recv_path, verified_bytes_from_bitmap,
};
use quinn::Connection;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::{Notify, mpsc, oneshot};
use tracing::{debug, info, warn};

use crate::NetError;
use crate::discovery::now_unix_ms;
use crate::framing::{read_frame, write_frame, write_stream_tag};

/// Maximum Stream `0x02` serialized frame payload (`MAX_CHUNK_SIZE` + metadata overhead).
pub const MAX_FILE_FRAME_BYTES: usize = (MAX_CHUNK_SIZE as usize) + 64 * 1024;

/// Default interval (in verified chunks) between SQLite `chunk_bitmap` checkpoint commits.
pub const DEFAULT_CHECKPOINT_INTERVAL_CHUNKS: u32 = 4;

/// Live progress snapshot emitted during send or receive of a Stream `0x02` transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferProgress {
    pub transfer_id: String,
    pub file_id: String,
    pub file_name: String,
    pub transferred_bytes: u64,
    pub total_bytes: u64,
    pub resumed_bytes: u64,
    pub chunk_index: u32,
    pub total_chunks: u32,
}

/// Outbound file transfer request passed to [`send_file`].
#[derive(Debug, Clone)]
pub struct SendFileRequest {
    pub source_path: PathBuf,
    pub transfer_id: String,
    pub msg_id: String,
    pub file_id: String,
    pub file_name: String,
    pub rel_path: String,
    pub chunk_size: u32,
    pub is_cas_media: bool,
    pub mime_type: String,
}

impl SendFileRequest {
    /// Builds a single-file transfer request from `source_path` using default 1 MiB chunks.
    pub fn from_path(source_path: impl Into<PathBuf>) -> Result<Self, NetError> {
        let source_path = source_path.into();
        let file_name = source_path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .ok_or(NetError::InvalidConfig(
                "source_path must end in a valid UTF-8 filename",
            ))?
            .to_string();

        let id = ulid::Ulid::new().to_string();
        Ok(Self {
            source_path,
            transfer_id: id.clone(),
            msg_id: ulid::Ulid::new().to_string(),
            file_id: id,
            file_name,
            rel_path: String::new(),
            chunk_size: DEFAULT_CHUNK_SIZE,
            is_cas_media: false,
            mime_type: "application/octet-stream".to_string(),
        })
    }
}

/// Completion summary returned by [`send_file`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSendResult {
    pub transfer_id: String,
    pub file_id: String,
    pub file_name: String,
    pub total_size: u64,
    pub bytes_sent: u64,
    pub resumed_bytes: u64,
    pub instant_matched: bool,
    pub blake3_file_hash: HashBytes,
}

/// Boxed `Send` future alias used by [`FileOfferPolicy`].
pub type FilePolicyFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Receiver decision returned by [`FileOfferPolicy::decide_offer`].
#[derive(Debug, Clone)]
pub enum FileOfferDecision {
    /// Proceed receiving the file (optionally overriding the target save path, e.g., "Save As...").
    Accept { custom_final_path: Option<PathBuf> },
    /// Proceed receiving a non-chat system file (e.g., signed LAN update installer) directly into
    /// `final_path` with `.part` chunk resumption backed by an optional sidecar bitmap file instead
    /// of persisting into SQLite `messages`/`file_transfers`.
    AcceptCustomNoDb {
        final_path: PathBuf,
        resume_bitmap: Vec<u8>,
        bitmap_sidecar_path: Option<PathBuf>,
    },
    /// Reject the offer with a typed wire reason and human-readable detail.
    Reject {
        reason: FileRejectReason,
        detail: String,
    },
}

/// Cooperative interruption mode for an active Stream `0x02` file transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferAbortKind {
    None = 0,
    Pause = 1,
    Cancel = 2,
}

/// Shared cooperative stop token allowing `pause_transfer` / `cancel_transfer` to immediately
/// halt active send/receive chunk loops while preserving `.part` and `chunk_bitmap` on pause.
#[derive(Debug, Clone, Default)]
pub struct TransferStopToken {
    inner: Arc<TransferStopInner>,
}

#[derive(Debug, Default)]
struct TransferStopInner {
    state: AtomicU8,
    notify: Notify,
}

impl TransferStopToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn request_pause(&self) {
        self.inner
            .state
            .store(TransferAbortKind::Pause as u8, Ordering::Release);
        self.inner.notify.notify_waiters();
    }

    pub fn request_cancel(&self) {
        self.inner
            .state
            .store(TransferAbortKind::Cancel as u8, Ordering::Release);
        self.inner.notify.notify_waiters();
    }

    pub fn kind(&self) -> TransferAbortKind {
        match self.inner.state.load(Ordering::Acquire) {
            1 => TransferAbortKind::Pause,
            2 => TransferAbortKind::Cancel,
            _ => TransferAbortKind::None,
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.kind() != TransferAbortKind::None
    }

    /// Returns `true` if both handles reference the exact same stop token instance.
    pub fn same_instance(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    pub async fn wait_stopped(&self) -> TransferAbortKind {
        loop {
            let notified = self.inner.notify.notified();
            let k = self.kind();
            if k != TransferAbortKind::None {
                return k;
            }
            notified.await;
        }
    }
}

async fn wait_stop_opt(token: &Option<TransferStopToken>) -> TransferAbortKind {
    match token {
        Some(t) => t.wait_stopped().await,
        None => std::future::pending().await,
    }
}

/// Optional receiver policy hook for blocked-peer enforcement and desktop/Android large-file
/// manual confirmation thresholds (`pending_manual`).
pub trait FileOfferPolicy: Send + Sync {
    /// Fast pre-check invoked before path sanitization or disk probing (e.g. blocked peer filter).
    fn check_peer_allowed(&self, _peer_device_id: DeviceId) -> Result<(), FileRejectReason> {
        Ok(())
    }

    /// Invoked after path sanitization and disk-space pre-check pass. May auto-accept, wait for
    /// desktop user `[Accept]/[Save As]/[Decline]`, or reject with `TooLargeForAutoAccept`.
    fn decide_offer<'a>(
        &'a self,
        _peer_device_id: DeviceId,
        _offer: &'a FileOffer,
        _default_final_path: &'a Path,
        _is_resumed: bool,
    ) -> FilePolicyFuture<'a, FileOfferDecision> {
        Box::pin(async {
            FileOfferDecision::Accept {
                custom_final_path: None,
            }
        })
    }

    /// Optional cooperative stop token hook registered right before streaming chunks for an
    /// accepted incoming transfer, enabling live pause/resume and cancel.
    fn register_receive_stop_token(&self, _transfer_id: &str) -> Option<TransferStopToken> {
        None
    }

    /// Atomically registers a receive stop token, returning `Err(reason)` if another active
    /// stream already owns `transfer_id` (preventing concurrent `.part` writes and token clobber).
    fn try_register_receive_stop_token(
        &self,
        transfer_id: &str,
    ) -> Result<Option<TransferStopToken>, FileRejectReason> {
        Ok(self.register_receive_stop_token(transfer_id))
    }

    /// Called when an active incoming transfer exits so the policy can remove its stop token.
    fn unregister_receive_stop_token(&self, _transfer_id: &str, _token: &TransferStopToken) {}
}

/// Receiver policy and persistence hooks for [`accept_file_transfer`].
#[derive(Clone)]
pub struct FileReceiveConfig {
    pub recv_root: PathBuf,
    pub disk_free_reserve_mb: u64,
    pub tz_offset_minutes: i32,
    pub storage: Option<Storage>,
    pub checkpoint_interval_chunks: u32,
    /// Optional synthetic free-space override used ONLY by tests to exercise `DiskFull` rejection
    /// without filling a real volume. Always `None` in production.
    pub override_available_disk_bytes: Option<u64>,
    /// Optional application policy hook for blocklist checks & large-file threshold confirmation.
    pub offer_policy: Option<Arc<dyn FileOfferPolicy>>,
}

impl FileReceiveConfig {
    pub fn new(recv_root: impl Into<PathBuf>) -> Self {
        Self {
            recv_root: recv_root.into(),
            disk_free_reserve_mb: DEFAULT_DISK_FREE_RESERVE_MB,
            tz_offset_minutes: 0,
            storage: None,
            checkpoint_interval_chunks: DEFAULT_CHECKPOINT_INTERVAL_CHUNKS,
            override_available_disk_bytes: None,
            offer_policy: None,
        }
    }

    pub fn with_storage(mut self, storage: Storage) -> Self {
        self.storage = Some(storage);
        self
    }

    pub fn with_offer_policy(mut self, policy: Arc<dyn FileOfferPolicy>) -> Self {
        self.offer_policy = Some(policy);
        self
    }
}

/// Completion summary returned by [`accept_file_transfer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileReceiveResult {
    pub transfer_id: String,
    pub file_id: String,
    pub file_name: String,
    pub final_path: PathBuf,
    pub total_size: u64,
    pub resumed_bytes: u64,
    pub instant_matched: bool,
    pub blake3_file_hash: HashBytes,
}

// ---------------------------------------------------------------------------
// Sender (Stream 0x02)
// ---------------------------------------------------------------------------

/// Sends a file over a dedicated direct QUIC Stream `0x02`, honoring receiver resume
/// `chunk_bitmap` and instant-match deduplication.
pub async fn send_file<F>(
    conn: &Connection,
    req: SendFileRequest,
    on_progress: F,
) -> Result<FileSendResult, NetError>
where
    F: Fn(TransferProgress) + Send + Sync + 'static,
{
    send_file_with_stop(conn, req, None, on_progress).await
}

/// Same as [`send_file`] with an optional cooperative [`TransferStopToken`] for live pause/cancel.
pub async fn send_file_with_stop<F>(
    conn: &Connection,
    req: SendFileRequest,
    stop_token: Option<TransferStopToken>,
    on_progress: F,
) -> Result<FileSendResult, NetError>
where
    F: Fn(TransferProgress) + Send + Sync + 'static,
{
    let (send, recv) = conn.open_bi().await?;
    send_file_on_with_stop(send, recv, req, stop_token, on_progress).await
}

/// Sends a file over any bidirectional stream (`SendStream`/`RecvStream` or an E2EE relayed
/// stream), writing `StreamTag::FileTransfer` and executing the full resumable chunked protocol.
pub async fn send_file_on<S, R, F>(
    send: S,
    recv: R,
    req: SendFileRequest,
    on_progress: F,
) -> Result<FileSendResult, NetError>
where
    S: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: Fn(TransferProgress) + Send + Sync + 'static,
{
    send_file_on_with_stop(send, recv, req, None, on_progress).await
}

/// Same as [`send_file_on`] with an optional cooperative [`TransferStopToken`] for live pause/cancel.
pub async fn send_file_on_with_stop<S, R, F>(
    mut send: S,
    mut recv: R,
    req: SendFileRequest,
    stop_token: Option<TransferStopToken>,
    on_progress: F,
) -> Result<FileSendResult, NetError>
where
    S: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: Fn(TransferProgress) + Send + Sync + 'static,
{
    if req.chunk_size == 0 || req.chunk_size > MAX_CHUNK_SIZE {
        return Err(NetError::InvalidConfig(
            "chunk_size must be in 1..=MAX_CHUNK_SIZE",
        ));
    }

    if let Some(tok) = &stop_token {
        match tok.kind() {
            TransferAbortKind::Pause => return Err(NetError::TransferPaused { transferred: 0 }),
            TransferAbortKind::Cancel => {
                return Err(NetError::TransferCanceled {
                    file_id: req.file_id,
                });
            }
            TransferAbortKind::None => {}
        }
    }

    // 1. Stream whole-file BLAKE3 hash off the async runtime.
    let path_for_hash = req.source_path.clone();
    let (total_size, blake3_file_hash) = tokio::task::spawn_blocking(move || {
        let file = File::open(&path_for_hash)?;
        let reader = BufReader::new(file);
        hash_reader_whole(reader).map_err(NetError::from)
    })
    .await
    .map_err(|e| NetError::TaskJoin(e.to_string()))??;

    // 2. Write StreamTag::FileTransfer and FileOffer.
    write_stream_tag(&mut send, StreamTag::FileTransfer).await?;

    let offer = FileOffer {
        transfer_id: req.transfer_id.clone(),
        msg_id: req.msg_id.clone(),
        file_id: req.file_id.clone(),
        file_name: req.file_name.clone(),
        rel_path: req.rel_path.clone(),
        size: total_size,
        blake3_file_hash,
        chunk_size: req.chunk_size,
        is_cas_media: req.is_cas_media,
        mime_type: req.mime_type.clone(),
    };
    offer.validate()?;
    write_frame(
        &mut send,
        &FileTransferFrame::Offer(offer),
        MAX_FILE_FRAME_BYTES,
    )
    .await?;

    // 3. Await FileAccept or FileReject (cooperatively interruptible via stop_token).
    let accept_frame = tokio::select! {
        biased;
        stop_kind = wait_stop_opt(&stop_token) => {
            if stop_kind == TransferAbortKind::Cancel {
                let _ = write_frame(
                    &mut send,
                    &FileTransferFrame::Cancel { file_id: req.file_id.clone() },
                    MAX_FILE_FRAME_BYTES,
                )
                .await;
                let _ = send.shutdown().await;
                return Err(NetError::TransferCanceled { file_id: req.file_id });
            }
            let _ = send.shutdown().await;
            return Err(NetError::TransferPaused { transferred: 0 });
        }
        res = read_frame::<_, FileTransferFrame>(&mut recv, MAX_FILE_FRAME_BYTES) => res?,
    };
    let accept = match accept_frame {
        Some(FileTransferFrame::Accept(accept)) => accept,
        Some(FileTransferFrame::Reject(reject)) => {
            return Err(NetError::TransferRejected {
                reason: reject.reason,
                detail: reject.detail,
            });
        }
        Some(FileTransferFrame::Cancel { file_id }) => {
            return Err(NetError::TransferCanceled { file_id });
        }
        Some(other) => {
            return Err(NetError::UnexpectedFrame {
                expected: "FileAccept/FileReject",
                actual: file_frame_name(&other),
            });
        }
        None => return Err(NetError::UnexpectedEof),
    };

    let total_chunks = chunk_count(total_size, req.chunk_size);
    let progress_cb = Arc::new(on_progress);

    if accept.instant_matched {
        write_frame(
            &mut send,
            &FileTransferFrame::Complete(FileComplete {
                file_id: req.file_id.clone(),
                blake3_file_hash,
                verified_size: total_size,
            }),
            MAX_FILE_FRAME_BYTES,
        )
        .await?;
        let _ = send.shutdown().await;

        wait_receiver_complete(&mut recv, &req.file_id, &blake3_file_hash, total_size).await?;
        progress_cb(TransferProgress {
            transfer_id: req.transfer_id.clone(),
            file_id: req.file_id.clone(),
            file_name: req.file_name.clone(),
            transferred_bytes: total_size,
            total_bytes: total_size,
            resumed_bytes: total_size,
            chunk_index: total_chunks,
            total_chunks,
        });
        return Ok(FileSendResult {
            transfer_id: req.transfer_id,
            file_id: req.file_id,
            file_name: req.file_name,
            total_size,
            bytes_sent: 0,
            resumed_bytes: total_size,
            instant_matched: true,
            blake3_file_hash,
        });
    }

    let resumed_bytes =
        verified_bytes_from_bitmap(&accept.chunk_bitmap, total_size, req.chunk_size);
    let mut transferred_bytes = resumed_bytes;
    let mut bytes_sent: u64 = 0;

    // 4. Pipeline chunk reads + per-chunk BLAKE3 hashing on a blocking worker (bounded 4-chunk queue).
    let (chunk_tx, mut chunk_rx) = mpsc::channel::<Result<(u32, HashBytes, Vec<u8>), NetError>>(4);
    let source_path = req.source_path.clone();
    let chunk_size = req.chunk_size;
    let bitmap = accept.chunk_bitmap;
    let reader_stop = stop_token.clone();

    let reader_task = tokio::task::spawn_blocking(move || {
        let mut file = match File::open(&source_path) {
            Ok(f) => f,
            Err(err) => {
                let _ = chunk_tx.blocking_send(Err(NetError::Io(err)));
                return;
            }
        };

        for chunk_index in 0..total_chunks {
            if reader_stop
                .as_ref()
                .is_some_and(TransferStopToken::is_stopped)
            {
                return;
            }
            if bitmap_has_chunk(&bitmap, chunk_index) {
                continue;
            }
            let expected_len = match expected_chunk_len(total_size, chunk_size, chunk_index) {
                Ok(n) => n,
                Err(err) => {
                    let _ = chunk_tx.blocking_send(Err(NetError::Storage(err)));
                    return;
                }
            };
            let offset = u64::from(chunk_index).saturating_mul(u64::from(chunk_size));
            if let Err(err) = file.seek(SeekFrom::Start(offset)) {
                let _ = chunk_tx.blocking_send(Err(NetError::Io(err)));
                return;
            }
            let mut data = vec![0u8; expected_len];
            if let Err(err) = file.read_exact(&mut data) {
                let _ = chunk_tx.blocking_send(Err(NetError::Io(err)));
                return;
            }
            let digest = blake3_hash(&data);
            if chunk_tx
                .blocking_send(Ok((chunk_index, digest, data)))
                .is_err()
            {
                return;
            }
        }
    });

    loop {
        let item = tokio::select! {
            biased;
            stop_kind = wait_stop_opt(&stop_token) => {
                drop(chunk_rx);
                let _ = reader_task.await;
                if stop_kind == TransferAbortKind::Cancel {
                    let _ = write_frame(
                        &mut send,
                        &FileTransferFrame::Cancel { file_id: req.file_id.clone() },
                        MAX_FILE_FRAME_BYTES,
                    )
                    .await;
                    let _ = send.shutdown().await;
                    return Err(NetError::TransferCanceled { file_id: req.file_id });
                }
                let _ = send.shutdown().await;
                return Err(NetError::TransferPaused { transferred: transferred_bytes });
            }
            maybe_item = chunk_rx.recv() => match maybe_item {
                Some(it) => it,
                None => break,
            },
        };
        let (chunk_index, blake3_chunk, data) = item?;
        let chunk_len = data.len() as u64;
        let chunk_frame = FileTransferFrame::Chunk(FileChunk {
            file_id: req.file_id.clone(),
            chunk_index,
            blake3_chunk,
            data,
        });
        let write_res = tokio::select! {
            biased;
            stop_kind = wait_stop_opt(&stop_token) => {
                drop(chunk_rx);
                let _ = reader_task.await;
                if stop_kind == TransferAbortKind::Cancel {
                    let _ = write_frame(
                        &mut send,
                        &FileTransferFrame::Cancel { file_id: req.file_id.clone() },
                        MAX_FILE_FRAME_BYTES,
                    )
                    .await;
                    let _ = send.shutdown().await;
                    return Err(NetError::TransferCanceled { file_id: req.file_id });
                }
                let _ = send.shutdown().await;
                return Err(NetError::TransferPaused { transferred: transferred_bytes });
            }
            res = write_frame(
                &mut send,
                &chunk_frame,
                MAX_FILE_FRAME_BYTES,
            ) => res,
        };
        write_res?;

        bytes_sent = bytes_sent.saturating_add(chunk_len);
        transferred_bytes = transferred_bytes.saturating_add(chunk_len);
        progress_cb(TransferProgress {
            transfer_id: req.transfer_id.clone(),
            file_id: req.file_id.clone(),
            file_name: req.file_name.clone(),
            transferred_bytes,
            total_bytes: total_size,
            resumed_bytes,
            chunk_index,
            total_chunks,
        });
    }

    let _ = reader_task.await;

    // 5. Send FileComplete and wait for receiver's full-file BLAKE3 verification confirmation.
    write_frame(
        &mut send,
        &FileTransferFrame::Complete(FileComplete {
            file_id: req.file_id.clone(),
            blake3_file_hash,
            verified_size: total_size,
        }),
        MAX_FILE_FRAME_BYTES,
    )
    .await?;
    let _ = send.shutdown().await;

    wait_receiver_complete(&mut recv, &req.file_id, &blake3_file_hash, total_size).await?;

    Ok(FileSendResult {
        transfer_id: req.transfer_id,
        file_id: req.file_id,
        file_name: req.file_name,
        total_size,
        bytes_sent,
        resumed_bytes,
        instant_matched: false,
        blake3_file_hash,
    })
}

async fn wait_receiver_complete<R>(
    recv: &mut R,
    expected_file_id: &str,
    expected_hash: &HashBytes,
    expected_size: u64,
) -> Result<(), NetError>
where
    R: AsyncRead + Unpin,
{
    match read_frame::<_, FileTransferFrame>(recv, MAX_FILE_FRAME_BYTES).await? {
        Some(FileTransferFrame::Complete(done)) => {
            if done.file_id != expected_file_id
                || done.verified_size != expected_size
                || !ct_eq_hash(&done.blake3_file_hash, expected_hash)
            {
                return Err(NetError::TransferInterrupted {
                    transferred: done.verified_size,
                    reason: "receiver completion hash/size mismatch".to_string(),
                });
            }
            Ok(())
        }
        Some(FileTransferFrame::Reject(reject)) => Err(NetError::TransferRejected {
            reason: reject.reason,
            detail: reject.detail,
        }),
        Some(FileTransferFrame::Cancel { file_id }) => Err(NetError::TransferCanceled { file_id }),
        Some(other) => Err(NetError::UnexpectedFrame {
            expected: "FileComplete",
            actual: file_frame_name(&other),
        }),
        None => Err(NetError::UnexpectedEof),
    }
}

// ---------------------------------------------------------------------------
// Receiver (Stream 0x02)
// ---------------------------------------------------------------------------

enum WriterCmd {
    WriteChunk {
        chunk_index: u32,
        data: Vec<u8>,
        expected_hash: HashBytes,
    },
    Finalize(oneshot::Sender<Result<PathBuf, StorageError>>),
    Pause(oneshot::Sender<Result<(Vec<u8>, u64), StorageError>>),
    Abort,
}

struct ChunkCommitted {
    chunk_index: u32,
    transferred_bytes: u64,
    bitmap_snapshot: Option<Vec<u8>>,
}

/// Handles an incoming Stream `0x02` file transfer (after `StreamTag::FileTransfer` has been read).
///
/// Enforces path sanitization, target volume free-space guard (`DiskFull` rejection), verified
/// instant-match deduplication, `.part` chunk resume via SQLite `chunk_bitmap`, and full-file
/// BLAKE3 verification before atomic rename.
pub async fn accept_file_transfer<S, R, F>(
    send: S,
    recv: R,
    sender_display_name: &str,
    peer_device_id_hex: &str,
    cfg: &FileReceiveConfig,
    on_progress: F,
) -> Result<FileReceiveResult, NetError>
where
    S: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: Fn(TransferProgress) + Send + Sync + 'static,
{
    accept_file_transfer_for_peer(
        send,
        recv,
        None,
        sender_display_name,
        peer_device_id_hex,
        cfg,
        on_progress,
    )
    .await
}

/// Same as [`accept_file_transfer`] with the authenticated 32-byte `peer_device_id` passed to
/// [`FileReceiveConfig::offer_policy`] for blocklist & threshold confirmation checks.
pub async fn accept_file_transfer_for_peer<S, R, F>(
    mut send: S,
    mut recv: R,
    peer_device_id: Option<DeviceId>,
    sender_display_name: &str,
    peer_device_id_hex: &str,
    cfg: &FileReceiveConfig,
    on_progress: F,
) -> Result<FileReceiveResult, NetError>
where
    S: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: Fn(TransferProgress) + Send + Sync + 'static,
{
    let offer = match read_frame::<_, FileTransferFrame>(&mut recv, MAX_FILE_FRAME_BYTES).await? {
        Some(FileTransferFrame::Offer(offer)) => offer,
        Some(other) => {
            return Err(NetError::UnexpectedFrame {
                expected: "FileOffer",
                actual: file_frame_name(&other),
            });
        }
        None => return Err(NetError::UnexpectedEof),
    };

    if let (Some(policy), Some(did)) = (&cfg.offer_policy, peer_device_id)
        && let Err(reason) = policy.check_peer_allowed(did)
    {
        return send_reject(
            &mut send,
            &offer.file_id,
            reason,
            "peer rejected by local policy".to_string(),
        )
        .await;
    }

    if offer.chunk_size == 0 || offer.chunk_size > MAX_CHUNK_SIZE {
        return send_reject(
            &mut send,
            &offer.file_id,
            FileRejectReason::UnsupportedChunkSize,
            format!(
                "chunk_size {} outside 1..={MAX_CHUNK_SIZE}",
                offer.chunk_size
            ),
        )
        .await;
    }

    if let Err(err) = offer.validate() {
        return send_reject(
            &mut send,
            &offer.file_id,
            FileRejectReason::InvalidPath,
            err.to_string(),
        )
        .await;
    }

    let now_ms = now_unix_ms() as i64;
    let blake3_hex = blake3::Hash::from(offer.blake3_file_hash)
        .to_hex()
        .to_string();
    let is_system_update_offer = offer.msg_id.starts_with("__limes_update__:");

    // 1. Strict path sanitization before any disk or DB mutation.
    let fresh_target_path = match resolve_safe_recv_path(
        &cfg.recv_root,
        now_ms,
        cfg.tz_offset_minutes,
        sender_display_name,
        &offer.file_name,
        &offer.rel_path,
    ) {
        Ok(p) => p,
        Err(err) => {
            return send_reject(
                &mut send,
                &offer.file_id,
                FileRejectReason::InvalidPath,
                err.to_string(),
            )
            .await;
        }
    };

    // 2. Check verified instant-match in SQLite (must still exist on disk with exact size).
    if !is_system_update_offer
        && let Some(storage) = &cfg.storage
        && let Some(existing) = storage
            .find_verified_instant_match(blake3_hex.clone(), offer.size)
            .await?
    {
        if let Err(err) = precheck_disk_space(cfg, &cfg.recv_root, offer.size) {
            return send_reject(
                &mut send,
                &offer.file_id,
                FileRejectReason::DiskFull,
                err.to_string(),
            )
            .await;
        }

        let mut dst_path = fresh_target_path.clone();
        if let (Some(policy), Some(did)) = (&cfg.offer_policy, peer_device_id) {
            match policy.decide_offer(did, &offer, &dst_path, false).await {
                FileOfferDecision::Accept { custom_final_path } => {
                    if let Some(custom) = custom_final_path {
                        let parent = custom
                            .parent()
                            .filter(|p| !p.as_os_str().is_empty())
                            .unwrap_or(&cfg.recv_root);
                        if let Err(err) = precheck_disk_space(cfg, parent, offer.size) {
                            return send_reject(
                                &mut send,
                                &offer.file_id,
                                FileRejectReason::DiskFull,
                                err.to_string(),
                            )
                            .await;
                        }
                        dst_path = custom;
                    }
                }
                FileOfferDecision::AcceptCustomNoDb { final_path, .. } => {
                    let parent = final_path
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or(&cfg.recv_root);
                    if let Err(err) = precheck_disk_space(cfg, parent, offer.size) {
                        return send_reject(
                            &mut send,
                            &offer.file_id,
                            FileRejectReason::DiskFull,
                            err.to_string(),
                        )
                        .await;
                    }
                    dst_path = final_path;
                }
                FileOfferDecision::Reject { reason, detail } => {
                    return send_reject(&mut send, &offer.file_id, reason, detail).await;
                }
            }
        }

        let src_path = PathBuf::from(&existing.local_path);
        let expected_size = offer.size;
        let expected_hash = offer.blake3_file_hash;
        let copied_path = tokio::task::spawn_blocking(move || {
            copy_verified_instant_match(&src_path, &dst_path, expected_size, expected_hash)
        })
        .await
        .map_err(|e| NetError::TaskJoin(e.to_string()))??;

        let transfer_id = offer.transfer_id.clone();
        ensure_transfer_record_in_storage(
            storage,
            &offer,
            &transfer_id,
            peer_device_id_hex,
            &blake3_hex,
            &copied_path,
            Vec::new(),
            offer.size,
            TransferState::Done,
            now_ms,
        )
        .await?;

        write_frame(
            &mut send,
            &FileTransferFrame::Accept(FileAccept {
                file_id: offer.file_id.clone(),
                chunk_bitmap: Vec::new(),
                instant_matched: true,
            }),
            MAX_FILE_FRAME_BYTES,
        )
        .await?;

        // Wait for sender's Complete and reply Complete.
        if let Some(FileTransferFrame::Complete(_)) =
            read_frame::<_, FileTransferFrame>(&mut recv, MAX_FILE_FRAME_BYTES).await?
        {
            write_frame(
                &mut send,
                &FileTransferFrame::Complete(FileComplete {
                    file_id: offer.file_id.clone(),
                    blake3_file_hash: offer.blake3_file_hash,
                    verified_size: offer.size,
                }),
                MAX_FILE_FRAME_BYTES,
            )
            .await?;
            let _ = send.shutdown().await;
        }

        info!(
            file = %offer.file_name,
            path = %copied_path.display(),
            "completed Stream 0x02 transfer via verified instant-match"
        );
        return Ok(FileReceiveResult {
            transfer_id,
            file_id: offer.file_id,
            file_name: offer.file_name,
            final_path: copied_path,
            total_size: offer.size,
            resumed_bytes: offer.size,
            instant_matched: true,
            blake3_file_hash: offer.blake3_file_hash,
        });
    }

    // 3. Check for an existing resumable `.part` transfer in SQLite (chat files only).
    let (active_transfer_id, active_final_path, mut existing_bitmap, resumed_record) =
        if !is_system_update_offer && let Some(storage) = &cfg.storage {
            if let Some(prev) = storage
                .find_resumable_transfer(blake3_hex.clone(), offer.size, offer.chunk_size)
                .await?
            {
                let bmp = prev.chunk_bitmap.clone();
                let path = PathBuf::from(&prev.local_path);
                info!(
                    transfer_id = %prev.transfer_id,
                    resumed_bytes = verified_bytes_from_bitmap(&bmp, offer.size, offer.chunk_size),
                    "resuming existing .part file transfer"
                );
                (prev.transfer_id.clone(), path, bmp, Some(prev))
            } else {
                (
                    offer.transfer_id.clone(),
                    fresh_target_path,
                    Vec::new(),
                    None,
                )
            }
        } else {
            (
                offer.transfer_id.clone(),
                fresh_target_path,
                Vec::new(),
                None,
            )
        };

    // 4. Consult application FileOfferPolicy (desktop/Android large-file threshold confirmation
    // or system update custom destination without chat DB storage).
    let mut active_final_path = active_final_path;
    let mut skip_db_storage = is_system_update_offer;
    let mut bitmap_sidecar_path: Option<PathBuf> = None;

    if let (Some(policy), Some(did)) = (&cfg.offer_policy, peer_device_id) {
        match policy
            .decide_offer(did, &offer, &active_final_path, resumed_record.is_some())
            .await
        {
            FileOfferDecision::Accept { custom_final_path } => {
                if let Some(custom) = custom_final_path {
                    active_final_path = custom;
                }
            }
            FileOfferDecision::AcceptCustomNoDb {
                final_path,
                resume_bitmap,
                bitmap_sidecar_path: sidecar,
            } => {
                active_final_path = final_path;
                existing_bitmap = resume_bitmap;
                bitmap_sidecar_path = sidecar;
                skip_db_storage = true;
            }
            FileOfferDecision::Reject { reason, detail } => {
                return send_reject(&mut send, &offer.file_id, reason, detail).await;
            }
        }
    }

    // 4b. Pre-check disk free space against remaining bytes + disk_free_reserve_mb on the resolved target volume.
    let resumed_bytes = verified_bytes_from_bitmap(&existing_bitmap, offer.size, offer.chunk_size);
    let remaining_bytes = offer.size.saturating_sub(resumed_bytes);
    let space_check_dir = active_final_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(&cfg.recv_root);
    if let Err(err) = precheck_disk_space(cfg, space_check_dir, remaining_bytes) {
        return send_reject(
            &mut send,
            &offer.file_id,
            FileRejectReason::DiskFull,
            err.to_string(),
        )
        .await;
    }

    // Register cooperative stop token BEFORE opening `.part` so duplicate concurrent streams for
    // the same `active_transfer_id` are rejected without racing on the file handle.
    let recv_stop_token = match &cfg.offer_policy {
        Some(policy) => match policy.try_register_receive_stop_token(&active_transfer_id) {
            Ok(tok) => tok,
            Err(reason) => {
                return send_reject(
                    &mut send,
                    &offer.file_id,
                    reason,
                    "transfer already in progress".to_string(),
                )
                .await;
            }
        },
        None => None,
    };
    struct StopTokenGuard {
        policy: Option<Arc<dyn FileOfferPolicy>>,
        transfer_id: String,
        token: Option<TransferStopToken>,
    }
    impl Drop for StopTokenGuard {
        fn drop(&mut self) {
            if let (Some(policy), Some(tok)) = (&self.policy, &self.token) {
                policy.unregister_receive_stop_token(&self.transfer_id, tok);
            }
        }
    }
    let _stop_guard = StopTokenGuard {
        policy: cfg.offer_policy.clone(),
        transfer_id: active_transfer_id.clone(),
        token: recv_stop_token.clone(),
    };

    // 5. Open or resume `<final_path>.part` via `lm_storage::PartTransferWriter`.
    let writer_final_path = active_final_path.clone();
    let offer_size = offer.size;
    let offer_chunk_size = offer.chunk_size;
    let offer_hash = offer.blake3_file_hash;
    let reserve_mb = cfg.disk_free_reserve_mb;
    let open_bitmap = existing_bitmap.clone();

    let writer = match tokio::task::spawn_blocking(move || {
        PartTransferWriter::open_or_resume(
            writer_final_path,
            offer_size,
            offer_chunk_size,
            offer_hash,
            open_bitmap,
            reserve_mb,
        )
    })
    .await
    .map_err(|e| NetError::TaskJoin(e.to_string()))?
    {
        Ok(w) => w,
        Err(StorageError::InsufficientDiskSpace {
            available_bytes,
            required_bytes,
            ..
        }) => {
            return send_reject(
                &mut send,
                &offer.file_id,
                FileRejectReason::DiskFull,
                format!("available={available_bytes}B, required={required_bytes}B"),
            )
            .await;
        }
        Err(err) => {
            return send_reject(
                &mut send,
                &offer.file_id,
                FileRejectReason::IoError,
                err.to_string(),
            )
            .await;
        }
    };

    let initial_bitmap = writer.chunk_bitmap().to_vec();
    let total_chunks = writer.total_chunks();

    let active_storage = if skip_db_storage {
        None
    } else {
        cfg.storage.clone()
    };

    if let Some(storage) = &active_storage {
        if resumed_record.is_some() {
            storage
                .update_transfer_progress(
                    active_transfer_id.clone(),
                    initial_bitmap.clone(),
                    resumed_bytes,
                    TransferState::Transferring,
                    now_ms,
                )
                .await?;
        } else {
            ensure_transfer_record_in_storage(
                storage,
                &offer,
                &active_transfer_id,
                peer_device_id_hex,
                &blake3_hex,
                &active_final_path,
                initial_bitmap.clone(),
                resumed_bytes,
                TransferState::Transferring,
                now_ms,
            )
            .await?;
        }
    }

    // 6. Send FileAccept with current verified chunk_bitmap.
    write_frame(
        &mut send,
        &FileTransferFrame::Accept(FileAccept {
            file_id: offer.file_id.clone(),
            chunk_bitmap: initial_bitmap,
            instant_matched: false,
        }),
        MAX_FILE_FRAME_BYTES,
    )
    .await?;

    // 7. Spawn dedicated blocking disk writer for pipelined chunk verification & `.part` writes.
    // `cmd_tx` is bounded (8 chunks) to cap RAM; `ack_tx` is unbounded to guarantee a cycle-free,
    // deadlock-free pipeline between the async QUIC reader and the blocking disk writer.
    let (cmd_tx, mut cmd_rx) = mpsc::channel::<WriterCmd>(8);
    let (ack_tx, mut ack_rx) = mpsc::unbounded_channel::<Result<ChunkCommitted, StorageError>>();
    let checkpoint_every = cfg.checkpoint_interval_chunks.max(1);

    let writer_handle = tokio::task::spawn_blocking(move || {
        let mut writer = writer;
        let mut chunks_since_checkpoint: u32 = 0;

        while let Some(cmd) = cmd_rx.blocking_recv() {
            match cmd {
                WriterCmd::WriteChunk {
                    chunk_index,
                    data,
                    expected_hash,
                } => match writer.write_verified_chunk(chunk_index, &data, &expected_hash) {
                    Ok(transferred_bytes) => {
                        chunks_since_checkpoint = chunks_since_checkpoint.saturating_add(1);
                        let should_snapshot = chunks_since_checkpoint == 1
                            || chunks_since_checkpoint >= checkpoint_every;
                        let bitmap_snapshot = if should_snapshot {
                            if chunks_since_checkpoint >= checkpoint_every {
                                chunks_since_checkpoint = 0;
                            }
                            Some(writer.chunk_bitmap().to_vec())
                        } else {
                            None
                        };
                        let _ = ack_tx.send(Ok(ChunkCommitted {
                            chunk_index,
                            transferred_bytes,
                            bitmap_snapshot,
                        }));
                    }
                    Err(err) => {
                        let _ = ack_tx.send(Err(err));
                        // Sync valid prior chunks before exiting worker.
                        let _ = writer.sync_data();
                        break;
                    }
                },
                WriterCmd::Finalize(reply) => {
                    let res = writer.finalize_and_rename();
                    let _ = reply.send(res);
                    return;
                }
                WriterCmd::Pause(reply) => {
                    let res = writer
                        .sync_data()
                        .map(|()| (writer.chunk_bitmap().to_vec(), writer.transferred_bytes()));
                    let _ = reply.send(res);
                    return;
                }
                WriterCmd::Abort => {
                    let _ = writer.abort_and_remove();
                    return;
                }
            }
        }
    });

    // 8. Stream chunks from QUIC into the blocking writer while draining progress checkpoints.
    let progress_cb = Arc::new(on_progress);
    let mut latest_transferred = resumed_bytes;

    let receive_outcome: Result<FileComplete, NetError> = loop {
        // Drain any ready writer acknowledgments without delaying network reads.
        let mut drained_err: Option<StorageError> = None;
        while let Ok(ack_res) = ack_rx.try_recv() {
            match ack_res {
                Ok(committed) => {
                    latest_transferred = committed.transferred_bytes;
                    if let Some(bmp) = committed.bitmap_snapshot {
                        if let Some(storage) = &active_storage {
                            let _ = storage
                                .update_transfer_progress(
                                    active_transfer_id.clone(),
                                    bmp,
                                    committed.transferred_bytes,
                                    TransferState::Transferring,
                                    now_unix_ms() as i64,
                                )
                                .await;
                        } else if let Some(sidecar) = &bitmap_sidecar_path {
                            let _ = std::fs::write(sidecar, &bmp);
                        }
                    }
                    progress_cb(TransferProgress {
                        transfer_id: active_transfer_id.clone(),
                        file_id: offer.file_id.clone(),
                        file_name: offer.file_name.clone(),
                        transferred_bytes: committed.transferred_bytes,
                        total_bytes: offer.size,
                        resumed_bytes,
                        chunk_index: committed.chunk_index,
                        total_chunks,
                    });
                }
                Err(err) => {
                    drained_err = Some(err);
                    break;
                }
            }
        }
        if let Some(err) = drained_err {
            let _ = write_frame(
                &mut send,
                &FileTransferFrame::Reject(FileReject {
                    file_id: offer.file_id.clone(),
                    reason: FileRejectReason::IoError,
                    detail: err.to_string(),
                }),
                MAX_FILE_FRAME_BYTES,
            )
            .await;
            let _ = send.shutdown().await;
            break Err(NetError::Storage(err));
        }

        let read_res = tokio::select! {
            biased;
            stop_kind = wait_stop_opt(&recv_stop_token) => {
                match stop_kind {
                    TransferAbortKind::Pause => {
                        let _ = send.shutdown().await;
                        break Err(NetError::TransferPaused {
                            transferred: latest_transferred,
                        });
                    }
                    TransferAbortKind::Cancel => {
                        let _ = write_frame(
                            &mut send,
                            &FileTransferFrame::Cancel {
                                file_id: offer.file_id.clone(),
                            },
                            MAX_FILE_FRAME_BYTES,
                        )
                        .await;
                        let _ = send.shutdown().await;
                        let _ = cmd_tx.send(WriterCmd::Abort).await;
                        drop(cmd_tx);
                        let _ = writer_handle.await;
                        if let Some(sidecar) = &bitmap_sidecar_path {
                            let _ = std::fs::remove_file(sidecar);
                        }
                        if let Some(storage) = &active_storage {
                            let _ = storage
                                .update_transfer_state(
                                    active_transfer_id.clone(),
                                    TransferState::Canceled,
                                    None,
                                    now_unix_ms() as i64,
                                )
                                .await;
                        }
                        return Err(NetError::TransferCanceled {
                            file_id: offer.file_id,
                        });
                    }
                    TransferAbortKind::None => unreachable!(),
                }
            }
            res = read_frame::<_, FileTransferFrame>(&mut recv, MAX_FILE_FRAME_BYTES) => res,
        };

        match read_res {
            Ok(Some(FileTransferFrame::Chunk(chunk))) => {
                if chunk.file_id != offer.file_id {
                    break Err(NetError::TransferInterrupted {
                        transferred: latest_transferred,
                        reason: "chunk file_id mismatch".to_string(),
                    });
                }
                if cmd_tx
                    .send(WriterCmd::WriteChunk {
                        chunk_index: chunk.chunk_index,
                        data: chunk.data,
                        expected_hash: chunk.blake3_chunk,
                    })
                    .await
                    .is_err()
                {
                    // Writer exited early (e.g., chunk hash mismatch or I/O error).
                    let err = match ack_rx.recv().await {
                        Some(Err(storage_err)) => NetError::Storage(storage_err),
                        _ => NetError::TransferInterrupted {
                            transferred: latest_transferred,
                            reason: "part writer terminated unexpectedly".to_string(),
                        },
                    };
                    break Err(err);
                }
            }
            Ok(Some(FileTransferFrame::Complete(complete))) => {
                break Ok(complete);
            }
            Ok(Some(FileTransferFrame::Cancel { file_id })) => {
                let _ = cmd_tx.send(WriterCmd::Abort).await;
                drop(cmd_tx);
                let _ = writer_handle.await;
                if let Some(sidecar) = &bitmap_sidecar_path {
                    let _ = std::fs::remove_file(sidecar);
                }
                if let Some(storage) = &active_storage {
                    let _ = storage
                        .update_transfer_state(
                            active_transfer_id.clone(),
                            TransferState::Canceled,
                            None,
                            now_unix_ms() as i64,
                        )
                        .await;
                }
                return Err(NetError::TransferCanceled { file_id });
            }
            Ok(Some(other)) => {
                break Err(NetError::UnexpectedFrame {
                    expected: "FileChunk/FileComplete",
                    actual: file_frame_name(&other),
                });
            }
            Ok(None) => {
                break Err(NetError::TransferInterrupted {
                    transferred: latest_transferred,
                    reason: "sender closed stream before FileComplete".to_string(),
                });
            }
            Err(err) => {
                break Err(NetError::TransferInterrupted {
                    transferred: latest_transferred,
                    reason: err.to_string(),
                });
            }
        }
    };

    match receive_outcome {
        Ok(complete) => {
            if complete.file_id != offer.file_id
                || complete.verified_size != offer.size
                || !ct_eq_hash(&complete.blake3_file_hash, &offer.blake3_file_hash)
            {
                drop(ack_rx);
                pause_and_persist(
                    &cmd_tx,
                    writer_handle,
                    &active_storage,
                    bitmap_sidecar_path.as_deref(),
                    &active_transfer_id,
                )
                .await;
                return Err(NetError::TransferInterrupted {
                    transferred: latest_transferred,
                    reason: "FileComplete metadata did not match FileOffer".to_string(),
                });
            }

            let (done_tx, done_rx) = oneshot::channel();
            if cmd_tx.send(WriterCmd::Finalize(done_tx)).await.is_err() {
                drop(cmd_tx);
                let _ = writer_handle.await;
                // Drain error from ack_rx if present.
                while let Some(item) = ack_rx.recv().await {
                    if let Err(storage_err) = item {
                        return Err(NetError::Storage(storage_err));
                    }
                }
                return Err(NetError::TransferInterrupted {
                    transferred: latest_transferred,
                    reason: "writer exited before finalization".to_string(),
                });
            }
            drop(cmd_tx);

            // Drain remaining progress updates before awaiting finalize result.
            while let Some(item) = ack_rx.recv().await {
                match item {
                    Ok(committed) => {
                        progress_cb(TransferProgress {
                            transfer_id: active_transfer_id.clone(),
                            file_id: offer.file_id.clone(),
                            file_name: offer.file_name.clone(),
                            transferred_bytes: committed.transferred_bytes,
                            total_bytes: offer.size,
                            resumed_bytes,
                            chunk_index: committed.chunk_index,
                            total_chunks,
                        });
                    }
                    Err(storage_err) => {
                        let _ = writer_handle.await;
                        return Err(NetError::Storage(storage_err));
                    }
                }
            }

            let final_path = match done_rx.await {
                Ok(Ok(path)) => path,
                Ok(Err(storage_err)) => {
                    let _ = writer_handle.await;
                    let _ = write_frame(
                        &mut send,
                        &FileTransferFrame::Reject(FileReject {
                            file_id: offer.file_id.clone(),
                            reason: FileRejectReason::IoError,
                            detail: storage_err.to_string(),
                        }),
                        MAX_FILE_FRAME_BYTES,
                    )
                    .await;
                    let _ = send.shutdown().await;
                    return Err(NetError::Storage(storage_err));
                }
                Err(_) => {
                    let _ = writer_handle.await;
                    return Err(NetError::ChannelClosed);
                }
            };
            let _ = writer_handle.await;

            if let Some(sidecar) = &bitmap_sidecar_path {
                let _ = std::fs::remove_file(sidecar);
            }
            if let Some(storage) = &active_storage {
                let final_str = final_path.to_string_lossy().into_owned();
                storage
                    .update_transfer_state(
                        active_transfer_id.clone(),
                        TransferState::Done,
                        Some(final_str),
                        now_unix_ms() as i64,
                    )
                    .await?;
            }

            write_frame(
                &mut send,
                &FileTransferFrame::Complete(FileComplete {
                    file_id: offer.file_id.clone(),
                    blake3_file_hash: offer.blake3_file_hash,
                    verified_size: offer.size,
                }),
                MAX_FILE_FRAME_BYTES,
            )
            .await?;
            let _ = send.shutdown().await;

            info!(
                file = %offer.file_name,
                size = offer.size,
                resumed_bytes,
                path = %final_path.display(),
                "completed Stream 0x02 file transfer with full BLAKE3 verification"
            );

            Ok(FileReceiveResult {
                transfer_id: active_transfer_id,
                file_id: offer.file_id,
                file_name: offer.file_name,
                final_path,
                total_size: offer.size,
                resumed_bytes,
                instant_matched: false,
                blake3_file_hash: offer.blake3_file_hash,
            })
        }
        Err(err) => {
            drop(ack_rx);
            let persisted_pause = pause_and_persist(
                &cmd_tx,
                writer_handle,
                &active_storage,
                bitmap_sidecar_path.as_deref(),
                &active_transfer_id,
            )
            .await;
            if !persisted_pause
                && !matches!(err, NetError::TransferPaused { .. })
                && let Some(storage) = &active_storage
            {
                let _ = storage
                    .update_transfer_state(
                        active_transfer_id.clone(),
                        TransferState::Failed,
                        None,
                        now_unix_ms() as i64,
                    )
                    .await;
            }
            Err(err)
        }
    }
}

async fn pause_and_persist(
    cmd_tx: &mpsc::Sender<WriterCmd>,
    writer_handle: tokio::task::JoinHandle<()>,
    storage: &Option<Storage>,
    bitmap_sidecar_path: Option<&Path>,
    transfer_id: &str,
) -> bool {
    let mut persisted = false;
    let (pause_tx, pause_rx) = oneshot::channel();
    if cmd_tx.send(WriterCmd::Pause(pause_tx)).await.is_ok()
        && let Ok(Ok((bitmap, transferred))) = pause_rx.await
    {
        if let Some(storage) = storage {
            let _ = storage
                .update_transfer_progress(
                    transfer_id.to_string(),
                    bitmap,
                    transferred,
                    TransferState::Paused,
                    now_unix_ms() as i64,
                )
                .await;
        } else if let Some(sidecar) = bitmap_sidecar_path {
            let _ = std::fs::write(sidecar, &bitmap);
        }
        persisted = true;
    }
    let _ = writer_handle.await;
    persisted
}

async fn send_reject<S, T>(
    send: &mut S,
    file_id: &str,
    reason: FileRejectReason,
    detail: String,
) -> Result<T, NetError>
where
    S: AsyncWrite + Unpin,
{
    warn!(%file_id, ?reason, %detail, "rejecting incoming Stream 0x02 FileOffer");
    let _ = write_frame(
        send,
        &FileTransferFrame::Reject(FileReject {
            file_id: file_id.to_string(),
            reason,
            detail: detail.clone(),
        }),
        MAX_FILE_FRAME_BYTES,
    )
    .await;
    let _ = send.shutdown().await;
    Err(NetError::TransferRejected { reason, detail })
}

fn precheck_disk_space(
    cfg: &FileReceiveConfig,
    target_path: &Path,
    remaining_bytes: u64,
) -> Result<u64, StorageError> {
    match cfg.override_available_disk_bytes {
        Some(avail) => check_disk_space_against(
            target_path,
            avail,
            remaining_bytes,
            cfg.disk_free_reserve_mb,
        ),
        None => {
            check_disk_space_for_receive(target_path, remaining_bytes, cfg.disk_free_reserve_mb)
        }
    }
}

fn copy_verified_instant_match(
    src: &Path,
    dst: &Path,
    expected_size: u64,
    expected_hash: HashBytes,
) -> Result<PathBuf, NetError> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let part = part_path_for(dst);
    let copied = std::fs::copy(src, &part)?;
    if copied != expected_size {
        let _ = std::fs::remove_file(&part);
        return Err(NetError::Storage(StorageError::FileSizeMismatch {
            expected: expected_size,
            actual: copied,
        }));
    }
    let f = File::open(&part)?;
    let (_, actual_hash) = hash_reader_whole(BufReader::new(f))?;
    if !ct_eq_hash(&actual_hash, &expected_hash) {
        let _ = std::fs::remove_file(&part);
        return Err(NetError::Storage(StorageError::FileHashMismatch {
            expected: blake3::Hash::from(expected_hash).to_hex().to_string(),
            actual: blake3::Hash::from(actual_hash).to_hex().to_string(),
        }));
    }
    std::fs::rename(&part, dst)?;
    Ok(dst.to_path_buf())
}

#[allow(clippy::too_many_arguments)]
async fn ensure_transfer_record_in_storage(
    storage: &Storage,
    offer: &FileOffer,
    transfer_id: &str,
    peer_device_id_hex: &str,
    blake3_hex: &str,
    final_path: &Path,
    chunk_bitmap: Vec<u8>,
    transferred: u64,
    state: TransferState,
    now_ms: i64,
) -> Result<(), NetError> {
    // Ensure parent conversation & message exist to satisfy `file_transfers.msg_id` foreign key.
    if storage.get_message(offer.msg_id.clone()).await?.is_none() {
        let conv_id = format!("dm:{peer_device_id_hex}");
        if storage.get_conversation(conv_id.clone()).await?.is_none() {
            storage
                .upsert_conversation(ConversationRecord {
                    conv_id: conv_id.clone(),
                    conv_type: ConversationType::Dm,
                    title: peer_device_id_hex.chars().take(12).collect(),
                    is_pinned: false,
                    is_muted: false,
                    unread_count: 0,
                    last_msg_id: None,
                    last_msg_at: now_ms,
                    is_hidden: false,
                })
                .await?;
        }
        storage
            .insert_message_monotonic(
                MessageRecord {
                    msg_id: offer.msg_id.clone(),
                    conv_id,
                    sender_uid: peer_device_id_hex.to_string(),
                    sender_did: peer_device_id_hex.to_string(),
                    msg_type: MessageType::File,
                    content: offer.file_name.clone(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: now_ms,
                    sort_ts: now_ms,
                    extra_json: None,
                },
                Some(offer.file_name.clone()),
            )
            .await?;
    }

    storage
        .upsert_file_transfer(FileTransferRecord {
            transfer_id: transfer_id.to_string(),
            msg_id: offer.msg_id.clone(),
            direction: TransferDirection::Recv,
            peer_did: peer_device_id_hex.to_string(),
            file_name: offer.file_name.clone(),
            rel_path: offer.rel_path.clone(),
            total_size: offer.size,
            chunk_size: offer.chunk_size,
            blake3_hash: Some(blake3_hex.to_string()),
            local_path: final_path.to_string_lossy().into_owned(),
            chunk_bitmap,
            transferred,
            state,
            updated_at: now_ms,
            has_remote_copy: false,
        })
        .await?;
    debug!(%transfer_id, "persisted FileTransferRecord in lm-storage");
    Ok(())
}

fn file_frame_name(frame: &FileTransferFrame) -> &'static str {
    match frame {
        FileTransferFrame::Offer(_) => "Offer",
        FileTransferFrame::Accept(_) => "Accept",
        FileTransferFrame::Reject(_) => "Reject",
        FileTransferFrame::Chunk(_) => "Chunk",
        FileTransferFrame::Complete(_) => "Complete",
        FileTransferFrame::Cancel { .. } => "Cancel",
    }
}
