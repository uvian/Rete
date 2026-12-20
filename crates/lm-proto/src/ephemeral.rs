//! Stream `0x04` non-persisted ephemeral frames (same-account clipboard, typing, probe).

use serde::{Deserialize, Serialize};

use crate::{DeviceId, HashBytes, UserId};

/// Provenance classification for a peer's system clock used in LAN clock drift arbitration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ClockSourceKind {
    /// Manually designated authoritative reference host on the LAN (L1).
    ManualReference,
    /// Mobile device synchronized via cellular/carrier network time (L2).
    MobileNetwork,
    /// Host synchronized via OS NTP or AD domain hierarchy (L2).
    ExternalNtp,
    /// Host calibrated against a higher-stratum trusted LAN peer within the last 24h (L3).
    LanCalibrated,
    /// Unsynchronized local CMOS / free-running system clock (L4).
    LocalCmos,
}

/// Top-level enum for frames exchanged over Stream `0x04` (Ephemeral).
///
/// Wire-compatibility invariant: existing variants MUST keep their exact ordinal positions
/// and field layouts; new variants may only be appended at the end.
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
    /// Four-timestamp SNTP-style clock probe request (`t1 = client_send_ms`).
    ClockProbeRequest {
        nonce: u64,
        client_send_ms: u64,
    },
    /// Four-timestamp SNTP-style clock probe response (`t2 = server_recv_ms`, `t3 = server_send_ms`).
    ClockProbeResponse {
        nonce: u64,
        client_send_ms: u64,
        server_recv_ms: u64,
        server_send_ms: u64,
        stratum: u8,
        source_kind: ClockSourceKind,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{decode_postcard, encode_postcard};

    #[test]
    fn clock_probe_frames_postcard_roundtrip() {
        let req = EphemeralFrame::ClockProbeRequest {
            nonce: 0x0123_4567_89AB_CDEF,
            client_send_ms: 1_766_218_948_123,
        };
        let encoded_req = encode_postcard(&req).expect("encode ClockProbeRequest");
        let decoded_req: EphemeralFrame =
            decode_postcard(&encoded_req).expect("decode ClockProbeRequest");
        assert_eq!(decoded_req, req);
        // Existing variants occupy ordinals 0..=3; ClockProbeRequest must remain ordinal 4.
        assert_eq!(encoded_req[0], 4);

        let all_sources = [
            ClockSourceKind::ManualReference,
            ClockSourceKind::MobileNetwork,
            ClockSourceKind::ExternalNtp,
            ClockSourceKind::LanCalibrated,
            ClockSourceKind::LocalCmos,
        ];
        for (idx, source_kind) in all_sources.into_iter().enumerate() {
            let resp = EphemeralFrame::ClockProbeResponse {
                nonce: 42 + idx as u64,
                client_send_ms: 1_766_218_948_000,
                server_recv_ms: 1_766_218_948_012,
                server_send_ms: 1_766_218_948_014,
                stratum: (idx as u8).clamp(1, 4),
                source_kind,
            };
            let encoded = encode_postcard(&resp).expect("encode ClockProbeResponse");
            let decoded: EphemeralFrame =
                decode_postcard(&encoded).expect("decode ClockProbeResponse");
            assert_eq!(decoded, resp);
            assert_eq!(encoded[0], 5);
        }
    }

    #[test]
    fn existing_ephemeral_variant_ordinals_preserved() {
        let clip = EphemeralFrame::ClipboardSync(ClipboardSync {
            sender_uid: [1u8; 32],
            sender_did: [2u8; 32],
            payload: ClipboardPayload::Text("hi".to_string()),
            sent_at_ms: 100,
        });
        let typing = EphemeralFrame::Typing(TypingIndicator {
            conv_id: "dm:abc".to_string(),
            sender_uid: [3u8; 32],
            is_typing: true,
        });
        let ping = EphemeralFrame::Ping {
            nonce: 7,
            timestamp_ms: 99,
        };
        let pong = EphemeralFrame::Pong {
            nonce: 7,
            timestamp_ms: 101,
        };

        assert_eq!(encode_postcard(&clip).expect("clip")[0], 0);
        assert_eq!(encode_postcard(&typing).expect("typing")[0], 1);
        assert_eq!(encode_postcard(&ping).expect("ping")[0], 2);
        assert_eq!(encode_postcard(&pong).expect("pong")[0], 3);

        let decoded_ping: EphemeralFrame =
            decode_postcard(&encode_postcard(&ping).expect("ping")).expect("decode ping");
        assert_eq!(decoded_ping, ping);
        let decoded_pong: EphemeralFrame =
            decode_postcard(&encode_postcard(&pong).expect("pong")).expect("decode pong");
        assert_eq!(decoded_pong, pong);
    }
}
