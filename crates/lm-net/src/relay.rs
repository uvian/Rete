//! QUIC Stream `0x03` zero-disk memory-piped relay, shared token-bucket [`ThrottledStream`],
//! idle-timeout guard, and 1-RTT authenticated ChaCha20-Poly1305 [`E2eeSendHalf`]/[`E2eeRecvHalf`].
//!
//! Enforces `docs/02-protocol-and-relay-spec.md` Section 3.D & `AGENTS.md` Rule 2:
//! - Independent QUIC Stream `0x03` per logical stream (prevents Head-of-Line blocking).
//! - Bridge B verifies `RelayHeader.src_device_id == mTLS peer DeviceID`, enforces
//!   `max_relay_streams` (default 64), applies a global shared token bucket (`40 MB/s` default)
//!   via `ThrottledStream` (`AsyncRead`/`AsyncWrite`), enforces an idle timeout (`120s` default),
//!   and pipes bytes strictly in memory with `tokio::io::copy_bidirectional_with_sizes` (**zero
//!   disk writes**).
//! - Endpoints A and C immediately run the 1-RTT authenticated ephemeral X25519 + Ed25519
//!   `E2eeHello` / `E2eeHelloAck` handshake inside the tunnel and exchange length-prefixed
//!   ChaCha20-Poly1305 frames `[u32 LE ct_len (<= 2 MiB)][ciphertext + 16B tag]`.

use std::future::Future;
use std::io::{self, ErrorKind};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use lm_crypto::{
    AEAD_TAG_LEN, DeviceKeypair, E2eeInitiator, E2eeReceiver, E2eeResponder, E2eeSender,
    VerifiedPeer,
};
use lm_proto::{
    DeviceCert, DeviceId, E2eeHello, E2eeHelloAck, MAX_E2EE_CIPHERTEXT_FRAME_BYTES, RelayAck,
    RelayHeader, StreamTag,
};
use quinn::{Connection, RecvStream, SendStream};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tracing::{debug, warn};

use crate::NetError;
use crate::framing::{read_frame, write_frame, write_stream_tag};

/// Default maximum concurrent Stream `0x03` relay tunnels allowed on a bridge node.
pub const DEFAULT_MAX_RELAY_STREAMS: usize = 64;

/// Default aggregate relay bandwidth limit on a bridge node (40 MB/s = 40 MiB/s).
pub const DEFAULT_MAX_RELAY_MB_PER_SEC: u64 = 40;

/// Default aggregate relay bandwidth limit in bytes/sec (`40 * 1024 * 1024`).
pub const DEFAULT_MAX_RELAY_BYTES_PER_SEC: u64 = DEFAULT_MAX_RELAY_MB_PER_SEC * 1024 * 1024;

/// Default idle timeout for Stream `0x03` relay tunnels (120 seconds).
pub const DEFAULT_RELAY_IDLE_TIMEOUT: Duration = Duration::from_secs(120);

/// Maximum Postcard frame size for `RelayHeader` / `RelayAck` / `E2eeHello` / `E2eeHelloAck`.
pub const MAX_RELAY_HANDSHAKE_FRAME_BYTES: usize = 64 * 1024;

/// Maximum plaintext bytes encrypted into a single E2EE AEAD wire frame (1 MiB, yielding at most
/// `1 MiB + 16B <= 2 MiB` ciphertext per frame).
pub const MAX_E2EE_PLAINTEXT_CHUNK_BYTES: usize = 1024 * 1024;

/// Copy buffer size per direction for `copy_bidirectional_with_sizes` (64 KiB, strictly in RAM).
const RELAY_COPY_BUF_BYTES: usize = 64 * 1024;

/// Bridge relay runtime policy (`limes.toml` `[relay]` settings).
#[derive(Debug, Clone)]
pub struct RelayConfig {
    /// Master switch allowing this node to forward Stream `0x03` traffic for other devices.
    pub enabled: bool,
    /// Maximum concurrent Stream `0x03` relay pipes (default: 64).
    pub max_relay_streams: usize,
    /// Global aggregate rate limit across all relay pipes in bytes/sec (`0` = unlimited; default: 40 MiB/s).
    pub max_relay_bytes_per_sec: u64,
    /// Idle timeout before bridge closes an inactive relay pipe (default: 120s).
    pub idle_timeout: Duration,
    /// Optional fixed load score override (`0..=100`, useful for deterministic multi-bridge routing tests).
    pub load_override: Option<u8>,
}

impl Default for RelayConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_relay_streams: DEFAULT_MAX_RELAY_STREAMS,
            max_relay_bytes_per_sec: DEFAULT_MAX_RELAY_BYTES_PER_SEC,
            idle_timeout: DEFAULT_RELAY_IDLE_TIMEOUT,
            load_override: None,
        }
    }
}

/// Snapshot of live bridge relay runtime statistics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayStats {
    pub active_streams: usize,
    pub max_relay_streams: usize,
    pub total_streams_served: u64,
    pub total_bytes_relayed: u64,
    pub rejected_streams: u64,
    pub idle_timeouts: u64,
    pub bridge_load: u8,
}

// ---------------------------------------------------------------------------
// Shared Global Token Bucket & ThrottledStream
// ---------------------------------------------------------------------------

struct BucketInner {
    tokens: f64,
    last_refill: Instant,
    window_start: Instant,
    window_bytes: u64,
    recent_bytes_per_sec: u64,
}

/// Global token-bucket rate limiter shared across all active Stream `0x03` relay pipes on a bridge.
pub struct SharedTokenBucket {
    rate_bytes_per_sec: u64,
    capacity_bytes: f64,
    inner: Mutex<BucketInner>,
    total_bytes_relayed: AtomicU64,
}

impl SharedTokenBucket {
    /// Creates a new token bucket capped at `rate_bytes_per_sec` (`0` disables throttling).
    pub fn new(rate_bytes_per_sec: u64) -> Self {
        let now = Instant::now();
        let capacity = if rate_bytes_per_sec == 0 {
            0.0
        } else {
            // Smooth 100ms burst window clamped to [16 KiB, 1 MiB] and never exceeding 1 second of rate.
            let tenth = (rate_bytes_per_sec / 10).max(16 * 1024);
            tenth.min(1024 * 1024).min(rate_bytes_per_sec) as f64
        };
        Self {
            rate_bytes_per_sec,
            capacity_bytes: capacity,
            inner: Mutex::new(BucketInner {
                tokens: capacity,
                last_refill: now,
                window_start: now,
                window_bytes: 0,
                recent_bytes_per_sec: 0,
            }),
            total_bytes_relayed: AtomicU64::new(0),
        }
    }

    pub const fn rate_bytes_per_sec(&self) -> u64 {
        self.rate_bytes_per_sec
    }

    pub fn total_bytes_relayed(&self) -> u64 {
        self.total_bytes_relayed.load(Ordering::Relaxed)
    }

    /// Returns the estimated recent throughput in bytes/sec across the shared token bucket.
    pub fn recent_bytes_per_sec(&self) -> u64 {
        let Ok(mut guard) = self.inner.lock() else {
            return 0;
        };
        let now = Instant::now();
        Self::roll_window(&mut guard, now);
        guard.recent_bytes_per_sec
    }

    /// Estimates recent bandwidth utilization as a percentage (`0..=100`).
    pub fn utilization_pct(&self) -> u8 {
        if self.rate_bytes_per_sec == 0 {
            return 0;
        }
        let Ok(mut guard) = self.inner.lock() else {
            return 0;
        };
        let now = Instant::now();
        Self::roll_window(&mut guard, now);
        let pct = guard
            .recent_bytes_per_sec
            .saturating_mul(100)
            .checked_div(self.rate_bytes_per_sec)
            .unwrap_or(0);
        pct.min(100) as u8
    }

    fn roll_window(guard: &mut BucketInner, now: Instant) {
        let elapsed = now.saturating_duration_since(guard.window_start);
        if elapsed >= Duration::from_secs(1) {
            let secs = elapsed.as_secs_f64();
            guard.recent_bytes_per_sec = if secs >= 2.0 {
                0
            } else {
                (guard.window_bytes as f64 / secs) as u64
            };
            guard.window_bytes = 0;
            guard.window_start = now;
        }
    }

    /// Attempts to consume up to `max_wanted` bytes from the shared bucket.
    ///
    /// Returns `Ok(granted)` (`1 <= granted <= max_wanted`) if tokens are available immediately,
    /// or `Err(wait_duration)` indicating how long the caller should sleep before retrying.
    pub fn try_consume(&self, max_wanted: usize) -> Result<usize, Duration> {
        if max_wanted == 0 {
            return Ok(0);
        }
        if self.rate_bytes_per_sec == 0 {
            self.total_bytes_relayed
                .fetch_add(max_wanted as u64, Ordering::Relaxed);
            return Ok(max_wanted);
        }

        let mut guard = match self.inner.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let now = Instant::now();
        let elapsed = now
            .saturating_duration_since(guard.last_refill)
            .as_secs_f64();
        guard.last_refill = now;

        let rate = self.rate_bytes_per_sec as f64;
        guard.tokens = (guard.tokens + elapsed * rate).min(self.capacity_bytes);
        Self::roll_window(&mut guard, now);

        // Require a reasonable batch (up to 16 KiB, or the entire write when smaller) so bulk
        // transfers never devolve into tiny ~20-byte QUIC frame storms between microsecond polls.
        let min_batch = max_wanted
            .min(16 * 1024)
            .min(self.capacity_bytes.floor().max(1.0) as usize)
            .max(1);

        if guard.tokens >= min_batch as f64 {
            let granted = (guard.tokens.floor() as usize)
                .min(max_wanted)
                .max(min_batch);
            guard.tokens -= granted as f64;
            guard.window_bytes = guard.window_bytes.saturating_add(granted as u64);
            self.total_bytes_relayed
                .fetch_add(granted as u64, Ordering::Relaxed);
            Ok(granted)
        } else {
            let needed = (min_batch as f64 - guard.tokens).max(1.0);
            let wait_secs = (needed / rate).max(0.001);
            Err(Duration::from_secs_f64(wait_secs))
        }
    }

    /// Refunds tokens that were reserved before an underlying `poll_write` returned `Pending`,
    /// a partial write, or an I/O error.
    pub fn refund(&self, unused: usize) {
        if unused == 0 {
            return;
        }
        self.total_bytes_relayed
            .fetch_sub(unused as u64, Ordering::Relaxed);
        if self.rate_bytes_per_sec == 0 {
            return;
        }
        let mut guard = match self.inner.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.tokens = (guard.tokens + unused as f64).min(self.capacity_bytes);
        guard.window_bytes = guard.window_bytes.saturating_sub(unused as u64);
    }
}

/// Shared bidirectional activity tracker resetting a relay pipe's idle timeout on traffic in
/// EITHER direction (so long unidirectional file uploads never trigger false idle timeouts).
pub struct RelayActivity {
    started: Instant,
    last_activity_ms: AtomicU64,
}

impl RelayActivity {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            last_activity_ms: AtomicU64::new(0),
        }
    }

    pub fn touch(&self) {
        let ms = self.started.elapsed().as_millis() as u64;
        self.last_activity_ms.store(ms, Ordering::Relaxed);
    }

    pub fn idle_duration(&self) -> Duration {
        let now_ms = self.started.elapsed().as_millis() as u64;
        let last_ms = self.last_activity_ms.load(Ordering::Relaxed);
        Duration::from_millis(now_ms.saturating_sub(last_ms))
    }
}

impl Default for RelayActivity {
    fn default() -> Self {
        Self::new()
    }
}

/// Combines Quinn's split `(SendStream, RecvStream)` into a single `AsyncRead + AsyncWrite`
/// stream suitable for `tokio::io::copy_bidirectional`.
pub struct QuicBiStream {
    pub send: SendStream,
    pub recv: RecvStream,
}

impl QuicBiStream {
    pub fn new(send: SendStream, recv: RecvStream) -> Self {
        Self { send, recv }
    }
}

impl AsyncRead for QuicBiStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        <RecvStream as AsyncRead>::poll_read(Pin::new(&mut self.recv), cx, buf)
    }
}

impl AsyncWrite for QuicBiStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        <SendStream as AsyncWrite>::poll_write(Pin::new(&mut self.send), cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        <SendStream as AsyncWrite>::poll_flush(Pin::new(&mut self.send), cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        <SendStream as AsyncWrite>::poll_shutdown(Pin::new(&mut self.send), cx)
    }
}

/// `AsyncRead` + `AsyncWrite` stream wrapper enforcing bridge-wide [`SharedTokenBucket`]
/// rate limiting and updating a shared [`RelayActivity`] idle-timeout tracker.
///
/// Throttling is applied on `poll_write` so each relayed byte is accounted for exactly ONCE
/// when piped with `tokio::io::copy_bidirectional` between two `ThrottledStream` endpoints.
pub struct ThrottledStream<S> {
    inner: S,
    bucket: Arc<SharedTokenBucket>,
    activity: Arc<RelayActivity>,
    write_sleep: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl<S> ThrottledStream<S> {
    pub fn new(inner: S, bucket: Arc<SharedTokenBucket>, activity: Arc<RelayActivity>) -> Self {
        Self {
            inner,
            bucket,
            activity,
            write_sleep: None,
        }
    }

    pub fn into_inner(self) -> S {
        self.inner
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for ThrottledStream<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let res = Pin::new(&mut self.inner).poll_read(cx, buf);
        if matches!(res, Poll::Ready(Ok(()))) && buf.filled().len() > before {
            self.activity.touch();
        }
        res
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for ThrottledStream<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        if buf.is_empty() {
            return Pin::new(&mut self.inner).poll_write(cx, buf);
        }

        loop {
            if let Some(sleep) = self.write_sleep.as_mut() {
                match sleep.as_mut().poll(cx) {
                    Poll::Pending => return Poll::Pending,
                    Poll::Ready(()) => {
                        self.write_sleep = None;
                    }
                }
            }

            match self.bucket.try_consume(buf.len()) {
                Ok(allowed) => {
                    let poll = Pin::new(&mut self.inner).poll_write(cx, &buf[..allowed]);
                    match poll {
                        Poll::Ready(Ok(written)) => {
                            if written < allowed {
                                self.bucket.refund(allowed - written);
                            }
                            if written > 0 {
                                self.activity.touch();
                            }
                            return Poll::Ready(Ok(written));
                        }
                        Poll::Ready(Err(err)) => {
                            self.bucket.refund(allowed);
                            return Poll::Ready(Err(err));
                        }
                        Poll::Pending => {
                            self.bucket.refund(allowed);
                            return Poll::Pending;
                        }
                    }
                }
                Err(wait) => {
                    let mut sleep = Box::pin(tokio::time::sleep(wait));
                    if sleep.as_mut().poll(cx).is_pending() {
                        self.write_sleep = Some(sleep);
                        return Poll::Pending;
                    }
                }
            }
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

// ---------------------------------------------------------------------------
// Bridge Relay Runtime & Zero-Disk Bidirectional Pipe
// ---------------------------------------------------------------------------

/// RAII permit representing one active Stream `0x03` relay tunnel on bridge B.
pub struct RelayStreamPermit {
    _permit: OwnedSemaphorePermit,
    active_streams: Arc<AtomicUsize>,
}

impl Drop for RelayStreamPermit {
    fn drop(&mut self) {
        self.active_streams.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Bridge-wide relay controller managing concurrency limits, shared bandwidth bucket, and metrics.
pub struct RelayRuntime {
    config: RelayConfig,
    enabled: AtomicBool,
    semaphore: Arc<Semaphore>,
    bucket: Arc<SharedTokenBucket>,
    active_streams: Arc<AtomicUsize>,
    total_streams_served: AtomicU64,
    rejected_streams: AtomicU64,
    idle_timeouts: AtomicU64,
}

impl RelayRuntime {
    pub fn new(config: RelayConfig) -> Self {
        let permits = config.max_relay_streams;
        let enabled = config.enabled;
        let bucket = Arc::new(SharedTokenBucket::new(config.max_relay_bytes_per_sec));
        Self {
            config,
            enabled: AtomicBool::new(enabled),
            semaphore: Arc::new(Semaphore::new(permits)),
            bucket,
            active_streams: Arc::new(AtomicUsize::new(0)),
            total_streams_served: AtomicU64::new(0),
            rejected_streams: AtomicU64::new(0),
            idle_timeouts: AtomicU64::new(0),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Release);
    }

    pub fn recent_bytes_per_sec(&self) -> u64 {
        self.bucket.recent_bytes_per_sec()
    }

    pub fn config(&self) -> &RelayConfig {
        &self.config
    }

    pub fn bucket(&self) -> &Arc<SharedTokenBucket> {
        &self.bucket
    }

    /// Attempts to reserve a relay stream slot up to `max_relay_streams`.
    pub fn try_acquire_permit(&self) -> Option<RelayStreamPermit> {
        let permit = Arc::clone(&self.semaphore).try_acquire_owned().ok()?;
        self.active_streams.fetch_add(1, Ordering::Relaxed);
        self.total_streams_served.fetch_add(1, Ordering::Relaxed);
        Some(RelayStreamPermit {
            _permit: permit,
            active_streams: Arc::clone(&self.active_streams),
        })
    }

    pub fn record_rejection(&self) {
        self.rejected_streams.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_idle_timeout(&self) {
        self.idle_timeouts.fetch_add(1, Ordering::Relaxed);
    }

    /// Computes dynamic bridge load score (`0..=100`, lower is more idle).
    pub fn bridge_load(&self) -> u8 {
        if let Some(fixed) = self.config.load_override {
            return fixed.min(100);
        }
        let active = self.active_streams.load(Ordering::Relaxed);
        let stream_pct = active
            .saturating_mul(100)
            .checked_div(self.config.max_relay_streams)
            .unwrap_or(100)
            .min(100) as u8;
        let bw_pct = self.bucket.utilization_pct();
        stream_pct.max(bw_pct).min(100)
    }

    pub fn stats(&self) -> RelayStats {
        RelayStats {
            active_streams: self.active_streams.load(Ordering::Relaxed),
            max_relay_streams: self.config.max_relay_streams,
            total_streams_served: self.total_streams_served.load(Ordering::Relaxed),
            total_bytes_relayed: self.bucket.total_bytes_relayed(),
            rejected_streams: self.rejected_streams.load(Ordering::Relaxed),
            idle_timeouts: self.idle_timeouts.load(Ordering::Relaxed),
            bridge_load: self.bridge_load(),
        }
    }
}

/// Pipes two bidirectional streams strictly in memory using `tokio::io::copy_bidirectional_with_sizes`,
/// enforcing the bridge's shared [`SharedTokenBucket`] and bidirectional idle timeout.
///
/// **Zero disk I/O**: bytes flow directly between socket buffers in RAM.
pub async fn pipe_zero_disk_streams<A, C>(
    stream_a: A,
    stream_c: C,
    runtime: &RelayRuntime,
) -> Result<(u64, u64), NetError>
where
    A: AsyncRead + AsyncWrite + Unpin,
    C: AsyncRead + AsyncWrite + Unpin,
{
    let activity = Arc::new(RelayActivity::new());
    let mut throttled_a = ThrottledStream::new(
        stream_a,
        Arc::clone(runtime.bucket()),
        Arc::clone(&activity),
    );
    let mut throttled_c = ThrottledStream::new(
        stream_c,
        Arc::clone(runtime.bucket()),
        Arc::clone(&activity),
    );

    let idle_timeout = runtime.config().idle_timeout;
    let copy_fut = tokio::io::copy_bidirectional_with_sizes(
        &mut throttled_a,
        &mut throttled_c,
        RELAY_COPY_BUF_BYTES,
        RELAY_COPY_BUF_BYTES,
    );

    if idle_timeout.is_zero() {
        return Ok(copy_fut.await?);
    }

    let watchdog = async {
        loop {
            let idle = activity.idle_duration();
            if idle >= idle_timeout {
                break;
            }
            let remaining = idle_timeout.saturating_sub(idle);
            tokio::time::sleep(remaining.max(Duration::from_millis(10))).await;
        }
    };

    tokio::select! {
        res = copy_fut => Ok(res?),
        () = watchdog => {
            runtime.record_idle_timeout();
            debug!(?idle_timeout, "closing idle Stream 0x03 relay tunnel");
            Err(NetError::RelayIdleTimeout)
        }
    }
}

// ---------------------------------------------------------------------------
// 1-RTT Authenticated E2EE Framed Stream (ChaCha20-Poly1305)
// ---------------------------------------------------------------------------

/// Encrypted sending half implementing `tokio::io::AsyncWrite`.
///
/// Every plaintext write is encrypted into `[u32 LE ct_len (<= 2 MiB)][ciphertext + 16B tag]`
/// using `lm_crypto::E2eeSender` with strictly monotonic 64-bit nonces.
pub struct E2eeSendHalf<W> {
    inner: W,
    sender: E2eeSender,
    pending_frame: Vec<u8>,
    pending_pos: usize,
    pending_plaintext_len: usize,
}

impl<W> E2eeSendHalf<W> {
    pub fn new(inner: W, sender: E2eeSender) -> Self {
        Self {
            inner,
            sender,
            pending_frame: Vec::new(),
            pending_pos: 0,
            pending_plaintext_len: 0,
        }
    }

    pub const fn next_seq(&self) -> u64 {
        self.sender.next_seq()
    }
}

impl<W: AsyncWrite + Unpin> E2eeSendHalf<W> {
    fn poll_drain_pending(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.pending_pos < self.pending_frame.len() {
            match Pin::new(&mut self.inner).poll_write(cx, &self.pending_frame[self.pending_pos..])
            {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Err(err)) => return Poll::Ready(Err(err)),
                Poll::Ready(Ok(0)) => {
                    return Poll::Ready(Err(io::Error::new(
                        ErrorKind::WriteZero,
                        "underlying stream returned WriteZero during E2EE frame write",
                    )));
                }
                Poll::Ready(Ok(n)) => {
                    self.pending_pos += n;
                }
            }
        }
        self.pending_frame.clear();
        self.pending_pos = 0;
        Poll::Ready(Ok(()))
    }
}

impl<W: AsyncWrite + Unpin> AsyncWrite for E2eeSendHalf<W> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        if self.pending_frame.is_empty() {
            if buf.is_empty() {
                return Poll::Ready(Ok(0));
            }
            let take = buf.len().min(MAX_E2EE_PLAINTEXT_CHUNK_BYTES);
            let frame = self
                .sender
                .encrypt_frame(&buf[..take])
                .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?;
            self.pending_frame = frame;
            self.pending_pos = 0;
            self.pending_plaintext_len = take;
        }

        match self.poll_drain_pending(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(err)) => Poll::Ready(Err(err)),
            Poll::Ready(Ok(())) => {
                let consumed = self.pending_plaintext_len;
                self.pending_plaintext_len = 0;
                Poll::Ready(Ok(consumed))
            }
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.poll_drain_pending(cx) {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(Err(err)) => return Poll::Ready(Err(err)),
            Poll::Ready(Ok(())) => {
                self.pending_plaintext_len = 0;
            }
        }
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.poll_drain_pending(cx) {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(Err(err)) => return Poll::Ready(Err(err)),
            Poll::Ready(Ok(())) => {
                self.pending_plaintext_len = 0;
            }
        }
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

enum RecvState {
    ReadingLen { buf: [u8; 4], pos: usize },
    ReadingBody { buf: Vec<u8>, pos: usize },
    Delivering { buf: Vec<u8>, pos: usize },
    Eof,
}

/// Encrypted receiving half implementing `tokio::io::AsyncRead`.
///
/// Decodes `[u32 LE ct_len (<= 2 MiB)][ciphertext + 16B tag]`, enforces frame bounds BEFORE
/// allocation, authenticates & decrypts via `lm_crypto::E2eeReceiver`, and exposes plaintext bytes.
pub struct E2eeRecvHalf<R> {
    inner: R,
    receiver: E2eeReceiver,
    state: RecvState,
}

impl<R> E2eeRecvHalf<R> {
    pub fn new(inner: R, receiver: E2eeReceiver) -> Self {
        Self {
            inner,
            receiver,
            state: RecvState::ReadingLen {
                buf: [0u8; 4],
                pos: 0,
            },
        }
    }

    pub const fn next_seq(&self) -> u64 {
        self.receiver.next_seq()
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for E2eeRecvHalf<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        out_buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = &mut *self;
        loop {
            match &mut this.state {
                RecvState::Delivering { buf, pos } => {
                    let avail = buf.len() - *pos;
                    let to_copy = avail.min(out_buf.remaining());
                    out_buf.put_slice(&buf[*pos..*pos + to_copy]);
                    *pos += to_copy;
                    if *pos == buf.len() {
                        this.state = RecvState::ReadingLen {
                            buf: [0u8; 4],
                            pos: 0,
                        };
                    }
                    return Poll::Ready(Ok(()));
                }
                RecvState::Eof => return Poll::Ready(Ok(())),
                RecvState::ReadingLen { buf, pos } => {
                    let mut rb = ReadBuf::new(&mut buf[*pos..]);
                    match Pin::new(&mut this.inner).poll_read(cx, &mut rb) {
                        Poll::Pending => return Poll::Pending,
                        Poll::Ready(Err(err)) => return Poll::Ready(Err(err)),
                        Poll::Ready(Ok(())) => {
                            let n = rb.filled().len();
                            if n == 0 {
                                if *pos == 0 {
                                    this.state = RecvState::Eof;
                                    return Poll::Ready(Ok(()));
                                }
                                return Poll::Ready(Err(io::Error::new(
                                    ErrorKind::UnexpectedEof,
                                    "truncated E2EE frame length header",
                                )));
                            }
                            *pos += n;
                            if *pos == 4 {
                                let ct_len = u32::from_le_bytes(*buf) as usize;
                                if ct_len < AEAD_TAG_LEN {
                                    return Poll::Ready(Err(io::Error::new(
                                        ErrorKind::InvalidData,
                                        format!(
                                            "E2EE ciphertext length {ct_len} below AEAD tag size"
                                        ),
                                    )));
                                }
                                if ct_len > MAX_E2EE_CIPHERTEXT_FRAME_BYTES {
                                    warn!(
                                        ct_len,
                                        max = MAX_E2EE_CIPHERTEXT_FRAME_BYTES,
                                        "rejected oversized E2EE ciphertext frame"
                                    );
                                    return Poll::Ready(Err(io::Error::new(
                                        ErrorKind::InvalidData,
                                        format!(
                                            "E2EE ciphertext length {ct_len} exceeds 2 MiB limit"
                                        ),
                                    )));
                                }
                                this.state = RecvState::ReadingBody {
                                    buf: vec![0u8; ct_len],
                                    pos: 0,
                                };
                            }
                        }
                    }
                }
                RecvState::ReadingBody { buf, pos } => {
                    let mut rb = ReadBuf::new(&mut buf[*pos..]);
                    match Pin::new(&mut this.inner).poll_read(cx, &mut rb) {
                        Poll::Pending => return Poll::Pending,
                        Poll::Ready(Err(err)) => return Poll::Ready(Err(err)),
                        Poll::Ready(Ok(())) => {
                            let n = rb.filled().len();
                            if n == 0 {
                                return Poll::Ready(Err(io::Error::new(
                                    ErrorKind::UnexpectedEof,
                                    "truncated E2EE ciphertext payload",
                                )));
                            }
                            *pos += n;
                            if *pos == buf.len() {
                                let plaintext = this.receiver.decrypt_payload(buf).map_err(|err| {
                                    warn!(%err, "E2EE ChaCha20-Poly1305 decryption/authentication failed");
                                    io::Error::new(ErrorKind::InvalidData, err)
                                })?;
                                if plaintext.is_empty() {
                                    this.state = RecvState::ReadingLen {
                                        buf: [0u8; 4],
                                        pos: 0,
                                    };
                                } else {
                                    this.state = RecvState::Delivering {
                                        buf: plaintext,
                                        pos: 0,
                                    };
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Runs the initiator (node A) 1-RTT E2EE handshake over an established Stream `0x03` pipe.
pub async fn open_e2ee_initiator<W, R>(
    mut send: W,
    mut recv: R,
    local_dev: &DeviceKeypair,
    local_cert: DeviceCert,
    target_device_id: DeviceId,
) -> Result<(E2eeSendHalf<W>, E2eeRecvHalf<R>, VerifiedPeer), NetError>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
{
    let (initiator, hello) = E2eeInitiator::start(local_dev, local_cert, target_device_id)?;
    write_frame(&mut send, &hello, MAX_RELAY_HANDSHAKE_FRAME_BYTES).await?;

    let ack: E2eeHelloAck = read_frame(&mut recv, MAX_RELAY_HANDSHAKE_FRAME_BYTES)
        .await?
        .ok_or(NetError::UnexpectedEof)?;

    let (session, peer) = initiator.finish(&ack)?;
    let (enc_send, enc_recv) = session.split();
    Ok((
        E2eeSendHalf::new(send, enc_send),
        E2eeRecvHalf::new(recv, enc_recv),
        peer,
    ))
}

/// Runs the responder (node C) 1-RTT E2EE handshake over an accepted Stream `0x03` pipe.
pub async fn accept_e2ee_responder<W, R>(
    mut send: W,
    mut recv: R,
    local_dev: &DeviceKeypair,
    local_cert: DeviceCert,
    expected_src_device_id: Option<DeviceId>,
) -> Result<(E2eeSendHalf<W>, E2eeRecvHalf<R>, VerifiedPeer), NetError>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
{
    let hello: E2eeHello = read_frame(&mut recv, MAX_RELAY_HANDSHAKE_FRAME_BYTES)
        .await?
        .ok_or(NetError::UnexpectedEof)?;

    let (ack, session, peer) =
        E2eeResponder::accept(local_dev, local_cert, expected_src_device_id, &hello)?;
    write_frame(&mut send, &ack, MAX_RELAY_HANDSHAKE_FRAME_BYTES).await?;

    let (enc_send, enc_recv) = session.split();
    Ok((
        E2eeSendHalf::new(send, enc_send),
        E2eeRecvHalf::new(recv, enc_recv),
        peer,
    ))
}

/// Opens an independent QUIC Stream `0x03` on `bridge_conn`, negotiates `RelayHeader`/`RelayAck`
/// with bridge B, and completes the 1-RTT E2EE handshake directly with target node C.
pub async fn open_relayed_e2ee_stream(
    bridge_conn: &Connection,
    local_dev: &DeviceKeypair,
    local_cert: DeviceCert,
    target_device_id: DeviceId,
) -> Result<
    (
        E2eeSendHalf<SendStream>,
        E2eeRecvHalf<RecvStream>,
        VerifiedPeer,
    ),
    NetError,
> {
    let (mut send, mut recv) = bridge_conn.open_bi().await?;
    write_stream_tag(&mut send, StreamTag::RelayTunnel).await?;

    let header = RelayHeader {
        target_device_id,
        src_device_id: local_dev.device_id(),
    };
    write_frame(&mut send, &header, MAX_RELAY_HANDSHAKE_FRAME_BYTES).await?;

    let ack: RelayAck = read_frame(&mut recv, MAX_RELAY_HANDSHAKE_FRAME_BYTES)
        .await?
        .ok_or(NetError::UnexpectedEof)?;
    match ack {
        RelayAck::Accepted => {}
        RelayAck::Rejected(reason) => return Err(NetError::RelayRejected(reason)),
    }

    open_e2ee_initiator(send, recv, local_dev, local_cert, target_device_id).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use lm_crypto::UserKeypair;
    use lm_proto::DeviceType;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn make_identity(name: &str) -> (UserKeypair, DeviceKeypair, DeviceCert) {
        let ukp = UserKeypair::generate();
        let dkp = DeviceKeypair::generate();
        let cert = ukp
            .issue_device_cert(
                dkp.public_key(),
                dkp.dh_public_key(),
                name.to_string(),
                DeviceType::Desktop,
                1_700_000_000_000,
            )
            .unwrap();
        (ukp, dkp, cert)
    }

    #[tokio::test]
    async fn e2ee_stream_roundtrip_hides_plaintext_on_wire_and_detects_tampering() {
        let (_, dev_a, cert_a) = make_identity("Node-A");
        let (_, dev_c, cert_c) = make_identity("Node-C");
        let did_a = dev_a.device_id();
        let did_c = dev_c.device_id();

        // Build an inspected middleman pipe (A <-> tap <-> C) to capture raw bytes on the wire.
        let (a_end, b_a_end) = tokio::io::duplex(256 * 1024);
        let (b_c_end, c_end) = tokio::io::duplex(256 * 1024);

        let captured_a2c = Arc::new(Mutex::new(Vec::<u8>::new()));
        let captured_ref = Arc::clone(&captured_a2c);

        // Wiretap forwarding task simulating bridge B inspecting raw bytes.
        let tap_task = tokio::spawn(async move {
            let (mut ba_r, mut ba_w) = tokio::io::split(b_a_end);
            let (mut bc_r, mut bc_w) = tokio::io::split(b_c_end);

            let forward_a2c = async {
                let mut buf = [0u8; 4096];
                loop {
                    let n = ba_r.read(&mut buf).await?;
                    if n == 0 {
                        bc_w.shutdown().await?;
                        break;
                    }
                    captured_ref.lock().unwrap().extend_from_slice(&buf[..n]);
                    bc_w.write_all(&buf[..n]).await?;
                }
                io::Result::Ok(())
            };

            let forward_c2a = async {
                let mut buf = [0u8; 4096];
                loop {
                    let n = bc_r.read(&mut buf).await?;
                    if n == 0 {
                        ba_w.shutdown().await?;
                        break;
                    }
                    ba_w.write_all(&buf[..n]).await?;
                }
                io::Result::Ok(())
            };

            let _ = tokio::join!(forward_a2c, forward_c2a);
        });

        let secret_msg = b"TOP-SECRET-ARCHITECTURAL-BLUEPRINT-PAYLOAD-2026";
        let responder_task = tokio::spawn(async move {
            let (c_r, c_w) = tokio::io::split(c_end);
            let (mut enc_w, mut enc_r, peer) =
                accept_e2ee_responder(c_w, c_r, &dev_c, cert_c, Some(did_a))
                    .await
                    .expect("responder E2EE handshake");
            assert_eq!(peer.device_id, did_a);

            let mut received = vec![0u8; secret_msg.len()];
            enc_r.read_exact(&mut received).await.expect("decrypt read");
            assert_eq!(&received, secret_msg);

            enc_w.write_all(b"CONFIRMED-SECRET-ACK").await.unwrap();
            enc_w.shutdown().await.unwrap();
        });

        let (a_r, a_w) = tokio::io::split(a_end);
        let (mut enc_w, mut enc_r, peer_c) =
            open_e2ee_initiator(a_w, a_r, &dev_a, cert_a.clone(), did_c)
                .await
                .expect("initiator E2EE handshake");
        assert_eq!(peer_c.device_id, did_c);

        enc_w.write_all(secret_msg).await.unwrap();
        enc_w.shutdown().await.unwrap();

        let mut ack = Vec::new();
        enc_r.read_to_end(&mut ack).await.unwrap();
        assert_eq!(&ack, b"CONFIRMED-SECRET-ACK");

        responder_task.await.unwrap();
        tap_task.await.unwrap();

        // Confirm raw wire bytes captured at B do NOT contain the plaintext secret substring.
        {
            let wire = captured_a2c.lock().unwrap();
            assert!(
                !wire.windows(secret_msg.len()).any(|w| w == secret_msg),
                "plaintext leaked onto relay wire!"
            );
            assert!(
                !wire.windows(10).any(|w| w == b"TOP-SECRET"),
                "plaintext prefix leaked onto relay wire!"
            );
        }

        // Verify tampering with 1 ciphertext bit triggers immediate AEAD rejection.
        let (_, dev_a2, cert_a2) = make_identity("Tamper-A");
        let (_, dev_c2, cert_c2) = make_identity("Tamper-C");
        let did_a2 = dev_a2.device_id();
        let did_c2 = dev_c2.device_id();

        let (a2_end, b2_a) = tokio::io::duplex(64 * 1024);
        let (b2_c, c2_end) = tokio::io::duplex(64 * 1024);

        let tamper_bridge = tokio::spawn(async move {
            let (mut ba_r, mut ba_w) = tokio::io::split(b2_a);
            let (mut bc_r, mut bc_w) = tokio::io::split(b2_c);

            // Forward E2eeHello cleanly.
            let hello: E2eeHello = read_frame(&mut ba_r, MAX_RELAY_HANDSHAKE_FRAME_BYTES)
                .await
                .unwrap()
                .unwrap();
            write_frame(&mut bc_w, &hello, MAX_RELAY_HANDSHAKE_FRAME_BYTES)
                .await
                .unwrap();
            // Forward E2eeHelloAck cleanly.
            let ack: E2eeHelloAck = read_frame(&mut bc_r, MAX_RELAY_HANDSHAKE_FRAME_BYTES)
                .await
                .unwrap()
                .unwrap();
            write_frame(&mut ba_w, &ack, MAX_RELAY_HANDSHAKE_FRAME_BYTES)
                .await
                .unwrap();

            // Read first encrypted data frame and flip 1 bit inside ciphertext!
            let mut data = Vec::new();
            ba_r.read_to_end(&mut data).await.unwrap();
            if data.len() > 8 {
                data[8] ^= 0x01;
            }
            let _ = bc_w.write_all(&data).await;
            let _ = bc_w.shutdown().await;
        });

        let c2_task = tokio::spawn(async move {
            let (r, w) = tokio::io::split(c2_end);
            let (_, mut enc_r, _) = accept_e2ee_responder(w, r, &dev_c2, cert_c2, Some(did_a2))
                .await
                .unwrap();
            let mut buf = Vec::new();
            let res = enc_r.read_to_end(&mut buf).await;
            assert!(
                res.is_err(),
                "tampered E2EE ciphertext must fail AEAD authentication"
            );
        });

        let (r, w) = tokio::io::split(a2_end);
        let (mut enc_w, _, _) = open_e2ee_initiator(w, r, &dev_a2, cert_a2, did_c2)
            .await
            .unwrap();
        enc_w.write_all(b"cannot-tamper-this-frame").await.unwrap();
        enc_w.shutdown().await.unwrap();

        c2_task.await.unwrap();
        tamper_bridge.await.unwrap();
    }

    #[tokio::test]
    async fn throttled_pipe_enforces_shared_rate_cap_and_idle_timeout() {
        // 1. Rate-cap accuracy: 256 KiB/s cap over 512 KiB must take >= 1.5s.
        let runtime = RelayRuntime::new(RelayConfig {
            enabled: true,
            max_relay_streams: 4,
            max_relay_bytes_per_sec: 256 * 1024,
            idle_timeout: Duration::from_secs(10),
            load_override: None,
        });

        let (mut client_a, bridge_a) = tokio::io::duplex(64 * 1024);
        let (bridge_c, mut client_c) = tokio::io::duplex(64 * 1024);

        let payload = vec![0xABu8; 512 * 1024];
        let payload_len = payload.len();
        let started = Instant::now();

        let pipe_task =
            tokio::spawn(async move { pipe_zero_disk_streams(bridge_a, bridge_c, &runtime).await });
        let write_task = tokio::spawn(async move {
            client_a.write_all(&payload).await.unwrap();
            client_a.shutdown().await.unwrap();
        });
        let read_task = tokio::spawn(async move {
            let mut out = Vec::with_capacity(payload_len);
            client_c.read_to_end(&mut out).await.unwrap();
            out.len()
        });

        write_task.await.unwrap();
        let got = read_task.await.unwrap();
        let (a2c, c2a) = pipe_task.await.unwrap().expect("pipe succeeded");
        let elapsed = started.elapsed();

        assert_eq!(got, payload_len);
        assert_eq!(a2c, payload_len as u64);
        assert_eq!(c2a, 0);
        assert!(
            elapsed >= Duration::from_millis(1400),
            "512 KiB at 256 KiB/s should take >= 1.4s (took {elapsed:?})"
        );

        // 2. Idle timeout fires cleanly when neither side sends bytes.
        let idle_runtime = RelayRuntime::new(RelayConfig {
            enabled: true,
            max_relay_streams: 4,
            max_relay_bytes_per_sec: 0,
            idle_timeout: Duration::from_millis(120),
            load_override: None,
        });
        let (_keep_a, idle_a) = tokio::io::duplex(1024);
        let (idle_c, _keep_c) = tokio::io::duplex(1024);
        let res = pipe_zero_disk_streams(idle_a, idle_c, &idle_runtime).await;
        assert!(matches!(res, Err(NetError::RelayIdleTimeout)));
        assert_eq!(idle_runtime.stats().idle_timeouts, 1);
    }
}
