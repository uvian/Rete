//! Stream `0x04` non-persisted ephemeral frames (same-account clipboard, typing, probe).

use serde::{Deserialize, Serialize};

use crate::{DeviceId, HashBytes, UserId};

/// Top-level enum for frames exchanged over Stream `0x04` (Ephemeral).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EphemeralFrame {
    /// Cross-device clipboard sync (strictly restricted to verified same-`UserId` devices).
    ClipboardSync(ClipboardSync),
    Typing(TypingIndicator),
    Ping {
        nonce: u64,
        timestamp_ms: u64,
    },
    Pong {
        nonce: u64,
        timestamp_ms: u64,
    },
}

/// Clipboard item transferred between own devices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipboardPayload {
    Text(String),
    Image {
        mime_type: String,
        blake3_hash: HashBytes,
        data: Vec<u8>,
    },
}

/// Same-account clipboard synchronization frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardSync {
    pub sender_uid: UserId,
    pub sender_did: DeviceId,
    pub payload: ClipboardPayload,
    pub sent_at_ms: u64,
}

/// Ephemeral typing indicator for a conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypingIndicator {
    pub conv_id: String,
    pub sender_uid: UserId,
    pub is_typing: bool,
}
