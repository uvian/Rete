//! One-time QR pairing key agreement (`Stream 0x05`) combining `pairing_secret` and ephemeral X25519.

use lm_proto::{
    DOMAIN_PAIRING_CLIENT_MAC_V1, DOMAIN_PAIRING_SERVER_MAC_V1, HKDF_INFO_PAIRING_C2S,
    HKDF_INFO_PAIRING_S2C, HashBytes, PairingClientHello, PairingServerHello, PublicKeyBytes,
};
use rand::RngCore;
use rand::rngs::OsRng;
use x25519_dalek::{EphemeralSecret, PublicKey as X25519PublicKey};
use zeroize::Zeroizing;

use crate::e2ee::derive_directional_keys;
use crate::{CryptoError, E2eeSession, ct_eq_hash};

/// Generates a fresh one-time 32-byte pairing secret for desktop QR code generation.
pub fn generate_pairing_secret() -> Zeroizing<[u8; 32]> {
    let mut secret = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(&mut *secret);
    secret
}

/// Computes a keyed BLAKE3 authentication tag binding `pairing_secret`, role domain, and ephemeral pubkey.
fn compute_pairing_mac(
    pairing_secret: &[u8; 32],
    domain: &[u8],
    pk1: &PublicKeyBytes,
    pk2: Option<&PublicKeyBytes>,
) -> HashBytes {
    let mut hasher = blake3::Hasher::new_keyed(pairing_secret);
    hasher.update(domain);
    hasher.update(pk1);
    if let Some(second) = pk2 {
        hasher.update(second);
    }
    hasher.finalize().into()
}

/// Client (Android) side of the one-time Stream `0x05` pairing handshake.
pub struct PairingClientHandshake {
    eph_sk: EphemeralSecret,
    eph_pk: PublicKeyBytes,
    pairing_secret: Zeroizing<[u8; 32]>,
}

impl PairingClientHandshake {
    /// Starts the pairing handshake using the `pairing_secret` scanned from the desktop QR code.
    pub fn start(pairing_secret: [u8; 32]) -> (Self, PairingClientHello) {
        let eph_sk = EphemeralSecret::random_from_rng(OsRng);
        let eph_pk = X25519PublicKey::from(&eph_sk).to_bytes();
        let auth_mac =
            compute_pairing_mac(&pairing_secret, DOMAIN_PAIRING_CLIENT_MAC_V1, &eph_pk, None);

        let hello = PairingClientHello { eph_pk, auth_mac };
        let state = Self {
            eph_sk,
            eph_pk,
            pairing_secret: Zeroizing::new(pairing_secret),
        };
        (state, hello)
    }

    /// Verifies desktop's `PairingServerHello` and returns the one-time encrypted `E2eeSession`.
    pub fn finish(self, server_hello: &PairingServerHello) -> Result<E2eeSession, CryptoError> {
        let expected_mac = compute_pairing_mac(
            &self.pairing_secret,
            DOMAIN_PAIRING_SERVER_MAC_V1,
            &self.eph_pk,
            Some(&server_hello.eph_pk),
        );
        if !ct_eq_hash(&expected_mac, &server_hello.auth_mac) {
            return Err(CryptoError::InvalidAuthMac);
        }

        let shared = self
            .eph_sk
            .diffie_hellman(&X25519PublicKey::from(server_hello.eph_pk));
        if !shared.was_contributory() {
            return Err(CryptoError::NonContributoryDh);
        }

        let mut ikm = Zeroizing::new([0u8; 64]);
        ikm[..32].copy_from_slice(shared.as_bytes());
        ikm[32..].copy_from_slice(&*self.pairing_secret);

        let keys = derive_directional_keys(
            &*ikm,
            &self.eph_pk,
            &server_hello.eph_pk,
            HKDF_INFO_PAIRING_C2S,
            HKDF_INFO_PAIRING_S2C,
        )?;
        Ok(E2eeSession::from_keys(&keys.first, &keys.second))
    }
}

/// Server (Desktop) side of the one-time Stream `0x05` pairing handshake.
pub struct PairingServerHandshake;

impl PairingServerHandshake {
    /// Verifies Android's `PairingClientHello` against the active one-time `pairing_secret`
    /// and returns `(PairingServerHello, E2eeSession)`.
    pub fn accept(
        pairing_secret: &[u8; 32],
        client_hello: &PairingClientHello,
    ) -> Result<(PairingServerHello, E2eeSession), CryptoError> {
        let expected_mac = compute_pairing_mac(
            pairing_secret,
            DOMAIN_PAIRING_CLIENT_MAC_V1,
            &client_hello.eph_pk,
            None,
        );
        if !ct_eq_hash(&expected_mac, &client_hello.auth_mac) {
            return Err(CryptoError::InvalidAuthMac);
        }

        let eph_sk = EphemeralSecret::random_from_rng(OsRng);
        let eph_pk = X25519PublicKey::from(&eph_sk).to_bytes();

        let shared = eph_sk.diffie_hellman(&X25519PublicKey::from(client_hello.eph_pk));
        if !shared.was_contributory() {
            return Err(CryptoError::NonContributoryDh);
        }

        let server_mac = compute_pairing_mac(
            pairing_secret,
            DOMAIN_PAIRING_SERVER_MAC_V1,
            &client_hello.eph_pk,
            Some(&eph_pk),
        );

        let mut ikm = Zeroizing::new([0u8; 64]);
        ikm[..32].copy_from_slice(shared.as_bytes());
        ikm[32..].copy_from_slice(pairing_secret);

        let keys = derive_directional_keys(
            &*ikm,
            &client_hello.eph_pk,
            &eph_pk,
            HKDF_INFO_PAIRING_C2S,
            HKDF_INFO_PAIRING_S2C,
        )?;

        let server_hello = PairingServerHello {
            eph_pk,
            auth_mac: server_mac,
        };
        // Server sends with s2c and receives with c2s.
        Ok((
            server_hello,
            E2eeSession::from_keys(&keys.second, &keys.first),
        ))
    }
}
