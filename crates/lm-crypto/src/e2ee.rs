//! 1-RTT authenticated X25519 + HKDF-SHA256 + ChaCha20-Poly1305 E2EE tunnel engine.
//!
//! Strictly implements `docs/02-protocol-and-relay-spec.md` Section 3D.5:
//! - Mutual Ed25519 `DeviceCert` + transcript authentication bound to `(eph_pk_a, eph_pk_c, device_id_a, device_id_c)`
//! - Ephemeral X25519 ECDH for forward secrecy (PFS)
//! - HKDF-SHA256 with `salt = eph_pk_a || eph_pk_c` deriving directional keys (`"limes-a2c"`, `"limes-c2a"`)
//! - Framed AEAD `[u32 LE ciphertext_len (<= 2 MiB)][ciphertext + 16B tag]` with monotonic `[0u8; 4] || u64_le(seq)` nonces.

use chacha20poly1305::aead::Aead;
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce};
use hkdf::Hkdf;
use lm_proto::{
    DeviceCert, DeviceId, E2eeHello, E2eeHelloAck, HKDF_INFO_A2C, HKDF_INFO_C2A,
    MAX_E2EE_CIPHERTEXT_FRAME_BYTES, PublicKeyBytes, UserId, e2ee_hello_ack_signing_bytes,
    e2ee_hello_signing_bytes,
};
use rand::rngs::OsRng;
use sha2::Sha256;
use tracing::warn;
use x25519_dalek::{EphemeralSecret, PublicKey as X25519PublicKey};
use zeroize::Zeroizing;

use crate::{CryptoError, DeviceKeypair, derive_device_id, verify_device_cert, verify_ed25519};

/// Poly1305 authentication tag length in bytes.
pub const AEAD_TAG_LEN: usize = 16;

/// ChaCha20-Poly1305 nonce length in bytes (`[0u8; 4] || u64_le(frame_seq)`).
pub const NONCE_LEN: usize = 12;

/// Cryptographically authenticated remote peer identity established by an E2EE handshake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedPeer {
    pub user_id: UserId,
    pub device_id: DeviceId,
    pub dev_pk: PublicKeyBytes,
    pub device_cert: DeviceCert,
}

/// Initiator (node A) state for the 1-RTT E2EE handshake inside a Stream `0x03` relay tunnel.
pub struct E2eeInitiator {
    eph_sk_a: EphemeralSecret,
    eph_pk_a: PublicKeyBytes,
    device_id_a: DeviceId,
    target_device_id: DeviceId,
}

impl E2eeInitiator {
    /// Starts an E2EE handshake targeting `target_device_id` (node C) and returns `(state, E2eeHello)`.
    pub fn start(
        local_dev: &DeviceKeypair,
        local_cert: DeviceCert,
        target_device_id: DeviceId,
    ) -> Result<(Self, E2eeHello), CryptoError> {
        let (_, cert_did) = verify_device_cert(&local_cert)?;
        let device_id_a = local_dev.device_id();
        if cert_did != device_id_a || local_cert.dev_pk != local_dev.public_key() {
            return Err(CryptoError::IdentityMismatch {
                field: "local_cert.dev_pk",
            });
        }

        let eph_sk_a = EphemeralSecret::random_from_rng(OsRng);
        let eph_pk_a = X25519PublicKey::from(&eph_sk_a).to_bytes();

        let transcript = e2ee_hello_signing_bytes(&eph_pk_a, &device_id_a, &target_device_id);
        let sig_a = local_dev.sign(&transcript);

        let hello = E2eeHello {
            eph_pk_a,
            dev_pk_a: local_dev.public_key(),
            device_cert_a: local_cert,
            sig_a,
        };

        Ok((
            Self {
                eph_sk_a,
                eph_pk_a,
                device_id_a,
                target_device_id,
            },
            hello,
        ))
    }

    /// Completes the initiator handshake upon receiving `E2eeHelloAck` from node C.
    pub fn finish(self, ack: &E2eeHelloAck) -> Result<(E2eeSession, VerifiedPeer), CryptoError> {
        let (peer_uid, cert_did) = verify_device_cert(&ack.device_cert_c)?;
        if ack.dev_pk_c != ack.device_cert_c.dev_pk {
            warn!("E2EE ack dev_pk_c does not match device_cert_c");
            return Err(CryptoError::IdentityMismatch { field: "dev_pk_c" });
        }
        if cert_did != self.target_device_id {
            warn!("E2EE ack responder device_id does not match expected target_device_id");
            return Err(CryptoError::IdentityMismatch {
                field: "target_device_id",
            });
        }

        let transcript = e2ee_hello_ack_signing_bytes(
            &self.eph_pk_a,
            &ack.eph_pk_c,
            &self.device_id_a,
            &self.target_device_id,
        );
        verify_ed25519(&ack.dev_pk_c, &transcript, &ack.sig_c)?;

        let shared = self
            .eph_sk_a
            .diffie_hellman(&X25519PublicKey::from(ack.eph_pk_c));
        if !shared.was_contributory() {
            return Err(CryptoError::NonContributoryDh);
        }

        let keys = derive_directional_keys(
            shared.as_bytes(),
            &self.eph_pk_a,
            &ack.eph_pk_c,
            HKDF_INFO_A2C,
            HKDF_INFO_C2A,
        )?;

        let session = E2eeSession::from_keys(&keys.first, &keys.second);
        let peer = VerifiedPeer {
            user_id: peer_uid,
            device_id: cert_did,
            dev_pk: ack.dev_pk_c,
            device_cert: ack.device_cert_c.clone(),
        };
        Ok((session, peer))
    }
}

/// Responder (node C) handler for the 1-RTT E2EE handshake inside a Stream `0x03` relay tunnel.
pub struct E2eeResponder;

impl E2eeResponder {
    /// Authenticates `E2eeHello` from node A, generates node C's ephemeral key and signature,
    /// and derives the directional `E2eeSession`.
    pub fn accept(
        local_dev: &DeviceKeypair,
        local_cert: DeviceCert,
        expected_src_device_id: Option<DeviceId>,
        hello: &E2eeHello,
    ) -> Result<(E2eeHelloAck, E2eeSession, VerifiedPeer), CryptoError> {
        let (_, local_cert_did) = verify_device_cert(&local_cert)?;
        let device_id_c = local_dev.device_id();
        if local_cert_did != device_id_c || local_cert.dev_pk != local_dev.public_key() {
            return Err(CryptoError::IdentityMismatch {
                field: "local_cert.dev_pk",
            });
        }

        let (peer_uid, device_id_a) = verify_device_cert(&hello.device_cert_a)?;
        if hello.dev_pk_a != hello.device_cert_a.dev_pk
            || derive_device_id(&hello.dev_pk_a) != device_id_a
        {
            warn!("E2EE hello dev_pk_a does not match device_cert_a");
            return Err(CryptoError::IdentityMismatch { field: "dev_pk_a" });
        }
        if let Some(expected_src) = expected_src_device_id
            && device_id_a != expected_src
        {
            warn!("E2EE hello initiator device_id does not match RelayHeader src_device_id");
            return Err(CryptoError::IdentityMismatch {
                field: "src_device_id",
            });
        }

        let hello_transcript =
            e2ee_hello_signing_bytes(&hello.eph_pk_a, &device_id_a, &device_id_c);
        verify_ed25519(&hello.dev_pk_a, &hello_transcript, &hello.sig_a)?;

        let eph_sk_c = EphemeralSecret::random_from_rng(OsRng);
        let eph_pk_c = X25519PublicKey::from(&eph_sk_c).to_bytes();

        let shared = eph_sk_c.diffie_hellman(&X25519PublicKey::from(hello.eph_pk_a));
        if !shared.was_contributory() {
            return Err(CryptoError::NonContributoryDh);
        }

        let ack_transcript =
            e2ee_hello_ack_signing_bytes(&hello.eph_pk_a, &eph_pk_c, &device_id_a, &device_id_c);
        let sig_c = local_dev.sign(&ack_transcript);

        let keys = derive_directional_keys(
            shared.as_bytes(),
            &hello.eph_pk_a,
            &eph_pk_c,
            HKDF_INFO_A2C,
            HKDF_INFO_C2A,
        )?;

        // Responder sends with c2a and receives with a2c.
        let session = E2eeSession::from_keys(&keys.second, &keys.first);
        let ack = E2eeHelloAck {
            eph_pk_c,
            dev_pk_c: local_dev.public_key(),
            device_cert_c: local_cert,
            sig_c,
        };
        let peer = VerifiedPeer {
            user_id: peer_uid,
            device_id: device_id_a,
            dev_pk: hello.dev_pk_a,
            device_cert: hello.device_cert_a.clone(),
        };
        Ok((ack, session, peer))
    }
}

pub(crate) struct DirectionalKeys {
    pub(crate) first: Zeroizing<[u8; 32]>,
    pub(crate) second: Zeroizing<[u8; 32]>,
}

/// Derives two independent 32-byte directional AEAD keys via HKDF-SHA256 with `salt = pk1 || pk2`.
pub(crate) fn derive_directional_keys(
    ikm: &[u8],
    salt_pk1: &PublicKeyBytes,
    salt_pk2: &PublicKeyBytes,
    info_1: &[u8],
    info_2: &[u8],
) -> Result<DirectionalKeys, CryptoError> {
    let mut salt = [0u8; 64];
    salt[..32].copy_from_slice(salt_pk1);
    salt[32..].copy_from_slice(salt_pk2);

    let hk = Hkdf::<Sha256>::new(Some(&salt), ikm);
    let mut first = Zeroizing::new([0u8; 32]);
    let mut second = Zeroizing::new([0u8; 32]);
    hk.expand(info_1, &mut *first)
        .map_err(|_| CryptoError::KeyDerivationFailed)?;
    hk.expand(info_2, &mut *second)
        .map_err(|_| CryptoError::KeyDerivationFailed)?;
    Ok(DirectionalKeys { first, second })
}

/// Unidirectional ChaCha20-Poly1305 sending half with strictly monotonic 64-bit frame sequence.
pub struct E2eeSender {
    cipher: ChaCha20Poly1305,
    next_seq: u64,
}

impl E2eeSender {
    pub(crate) fn new(key: &[u8; 32]) -> Self {
        Self {
            cipher: ChaCha20Poly1305::new(key.into()),
            next_seq: 0,
        }
    }

    /// Returns the next monotonic sequence number that will be used for encryption.
    pub const fn next_seq(&self) -> u64 {
        self.next_seq
    }

    /// Encrypts `plaintext` into raw `[ciphertext || 16B Poly1305 tag]`.
    pub fn encrypt_payload(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let expected_ct_len =
            plaintext
                .len()
                .checked_add(AEAD_TAG_LEN)
                .ok_or(CryptoError::CiphertextTooLarge {
                    size: usize::MAX,
                    max: MAX_E2EE_CIPHERTEXT_FRAME_BYTES,
                })?;
        if expected_ct_len > MAX_E2EE_CIPHERTEXT_FRAME_BYTES {
            return Err(CryptoError::CiphertextTooLarge {
                size: expected_ct_len,
                max: MAX_E2EE_CIPHERTEXT_FRAME_BYTES,
            });
        }
        if self.next_seq == u64::MAX {
            return Err(CryptoError::NonceExhausted);
        }

        let nonce_bytes = make_nonce(self.next_seq);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let ciphertext = self
            .cipher
            .encrypt(nonce, plaintext)
            .map_err(|_| CryptoError::AeadEncryptionFailed)?;
        self.next_seq += 1;
        Ok(ciphertext)
    }

    /// Encrypts `plaintext` into a complete length-prefixed wire frame:
    /// `[u32 LE ciphertext_len (<= 2 MiB)][ciphertext + 16B tag]`.
    pub fn encrypt_frame(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let ciphertext = self.encrypt_payload(plaintext)?;
        let len_u32 =
            u32::try_from(ciphertext.len()).map_err(|_| CryptoError::CiphertextTooLarge {
                size: ciphertext.len(),
                max: MAX_E2EE_CIPHERTEXT_FRAME_BYTES,
            })?;
        let mut frame = Vec::with_capacity(4 + ciphertext.len());
        frame.extend_from_slice(&len_u32.to_le_bytes());
        frame.extend_from_slice(&ciphertext);
        Ok(frame)
    }

    #[cfg(test)]
    pub(crate) fn set_seq_for_test(&mut self, seq: u64) {
        self.next_seq = seq;
    }
}

/// Unidirectional ChaCha20-Poly1305 receiving half with strictly monotonic 64-bit frame sequence.
pub struct E2eeReceiver {
    cipher: ChaCha20Poly1305,
    next_seq: u64,
}

impl E2eeReceiver {
    pub(crate) fn new(key: &[u8; 32]) -> Self {
        Self {
            cipher: ChaCha20Poly1305::new(key.into()),
            next_seq: 0,
        }
    }

    /// Returns the next expected monotonic sequence number.
    pub const fn next_seq(&self) -> u64 {
        self.next_seq
    }

    /// Decrypts raw `[ciphertext || 16B Poly1305 tag]` payload.
    pub fn decrypt_payload(&mut self, ciphertext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        if ciphertext.len() < AEAD_TAG_LEN {
            return Err(CryptoError::CiphertextTooShort {
                size: ciphertext.len(),
                min: AEAD_TAG_LEN,
            });
        }
        if ciphertext.len() > MAX_E2EE_CIPHERTEXT_FRAME_BYTES {
            return Err(CryptoError::CiphertextTooLarge {
                size: ciphertext.len(),
                max: MAX_E2EE_CIPHERTEXT_FRAME_BYTES,
            });
        }
        if self.next_seq == u64::MAX {
            return Err(CryptoError::NonceExhausted);
        }

        let nonce_bytes = make_nonce(self.next_seq);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let plaintext = self
            .cipher
            .decrypt(nonce, ciphertext)
            .map_err(|_| CryptoError::AeadDecryptionFailed)?;
        self.next_seq += 1;
        Ok(plaintext)
    }

    /// Decrypts a complete length-prefixed wire frame `[u32 LE len][ciphertext + 16B tag]`.
    pub fn decrypt_frame(&mut self, frame: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let min_frame = 4 + AEAD_TAG_LEN;
        if frame.len() < min_frame {
            return Err(CryptoError::CiphertextTooShort {
                size: frame.len(),
                min: min_frame,
            });
        }
        let ct_len = u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
        if ct_len < AEAD_TAG_LEN {
            return Err(CryptoError::CiphertextTooShort {
                size: ct_len,
                min: AEAD_TAG_LEN,
            });
        }
        if ct_len > MAX_E2EE_CIPHERTEXT_FRAME_BYTES {
            return Err(CryptoError::CiphertextTooLarge {
                size: ct_len,
                max: MAX_E2EE_CIPHERTEXT_FRAME_BYTES,
            });
        }
        let expected_total = 4 + ct_len;
        if frame.len() != expected_total {
            return Err(CryptoError::CiphertextTooShort {
                size: frame.len(),
                min: expected_total,
            });
        }
        self.decrypt_payload(&frame[4..])
    }
}

/// Full-duplex E2EE session with independent directional keys and monotonic nonces.
pub struct E2eeSession {
    sender: E2eeSender,
    receiver: E2eeReceiver,
}

impl E2eeSession {
    pub(crate) fn from_keys(send_key: &[u8; 32], recv_key: &[u8; 32]) -> Self {
        Self {
            sender: E2eeSender::new(send_key),
            receiver: E2eeReceiver::new(recv_key),
        }
    }

    /// Splits the session into independent concurrent send and receive halves for async streams.
    pub fn split(self) -> (E2eeSender, E2eeReceiver) {
        (self.sender, self.receiver)
    }

    pub fn encrypt_payload(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        self.sender.encrypt_payload(plaintext)
    }

    pub fn decrypt_payload(&mut self, ciphertext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        self.receiver.decrypt_payload(ciphertext)
    }

    pub fn encrypt_frame(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        self.sender.encrypt_frame(plaintext)
    }

    pub fn decrypt_frame(&mut self, frame: &[u8]) -> Result<Vec<u8>, CryptoError> {
        self.receiver.decrypt_frame(frame)
    }

    pub const fn send_seq(&self) -> u64 {
        self.sender.next_seq()
    }

    pub const fn recv_seq(&self) -> u64 {
        self.receiver.next_seq()
    }

    #[cfg(test)]
    pub(crate) fn set_send_seq_for_test(&mut self, seq: u64) {
        self.sender.set_seq_for_test(seq);
    }
}

#[inline]
fn make_nonce(seq: u64) -> [u8; NONCE_LEN] {
    let mut nonce = [0u8; NONCE_LEN];
    nonce[4..12].copy_from_slice(&seq.to_le_bytes());
    nonce
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonce_exhaustion_is_blocked_before_overflow() {
        let mut session = E2eeSession::from_keys(&[0x11; 32], &[0x22; 32]);
        session.set_send_seq_for_test(u64::MAX);
        assert!(matches!(
            session.encrypt_frame(b"overflow"),
            Err(CryptoError::NonceExhausted)
        ));
    }
}
