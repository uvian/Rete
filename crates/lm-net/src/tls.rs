//! Ed25519 self-signed X.509 certificate generation and strict mTLS SPKI verification.
//!
//! Enforces `docs/02-protocol-and-relay-spec.md` Section 3.C:
//! - Each device generates a self-signed X.509 certificate directly from its Ed25519 device keypair.
//! - Both client and server enforce mutual TLS (mTLS) under TLS 1.3 (QUIC).
//! - Custom `ServerCertVerifier` and `ClientCertVerifier` skip public CA chain & wall-clock checks
//!   (offline LAN computers may have skewed clocks), strictly parse the Ed25519 SPKI from the
//!   peer's X.509 certificate, verify TLS 1.3 `CertificateVerify` Ed25519 signatures, and enforce
//!   `peer_dev_pk == expected_dev_pk` whenever the target's public key is known.

use std::sync::Arc;

use ed25519_dalek::VerifyingKey;
use lm_crypto::{DeviceKeypair, derive_device_id};
use lm_proto::{DeviceId, PublicKeyBytes};
use rcgen::{CertificateParams, DistinguishedName as RcgenDn, DnType, KeyPair, PKCS_ED25519};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error as RustlsError,
    ServerConfig, SignatureScheme,
};
use zeroize::Zeroizing;

use crate::NetError;

/// ALPN identifier negotiated on all Limes QUIC connections.
pub const ALPN_LIMES_V1: &[u8] = b"limes/1";

/// Fixed SNI server name used on Limes mTLS handshakes (identity is authenticated via Ed25519 SPKI).
pub const LIMES_TLS_SERVER_NAME: &str = "limes.peer";

/// RFC 8410 PKCS#8 v1 ASN.1 DER prefix for a 32-byte Ed25519 private key seed.
const ED25519_PKCS8_V1_PREFIX: [u8; 16] = [
    0x30, 0x2e, // SEQUENCE (46 bytes)
    0x02, 0x01, 0x00, // INTEGER 0 (v1)
    0x30, 0x05, // SEQUENCE (5 bytes)
    0x06, 0x03, 0x2b, 0x65, 0x70, // OID 1.3.101.112 (id-Ed25519)
    0x04, 0x22, // OCTET STRING (34 bytes)
    0x04, 0x20, // OCTET STRING (32 bytes)
];

/// ASN.1 DER encoding of OID `1.3.101.112` (`id-Ed25519`).
const OID_ED25519_TLV: [u8; 5] = [0x06, 0x03, 0x2b, 0x65, 0x70];

/// Authenticated Ed25519 identity extracted from a QUIC mTLS peer certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PeerCertIdentity {
    pub dev_pk: PublicKeyBytes,
    pub device_id: DeviceId,
}

/// Local device TLS material derived from the device's persistent Ed25519 `DeviceKeypair`.
pub struct DeviceTlsIdentity {
    cert_der: CertificateDer<'static>,
    pkcs8_der: Zeroizing<Vec<u8>>,
    dev_pk: PublicKeyBytes,
    device_id: DeviceId,
    crypto_provider: Arc<CryptoProvider>,
}

impl DeviceTlsIdentity {
    /// Generates a self-signed Ed25519 X.509 certificate bound to `device_keypair`.
    pub fn from_keypair(device_keypair: &DeviceKeypair) -> Result<Self, NetError> {
        let seed = device_keypair.sign_secret_bytes();
        let mut pkcs8_bytes = Vec::with_capacity(ED25519_PKCS8_V1_PREFIX.len() + 32);
        pkcs8_bytes.extend_from_slice(&ED25519_PKCS8_V1_PREFIX);
        pkcs8_bytes.extend_from_slice(&*seed);
        let pkcs8_der = Zeroizing::new(pkcs8_bytes);

        let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8_der.as_slice()));
        let rcgen_key = KeyPair::from_der_and_sign_algo(&key_der, &PKCS_ED25519)
            .map_err(|e| NetError::CertGen(e.to_string()))?;

        let dev_pk = device_keypair.public_key();
        let device_id = device_keypair.device_id();
        let did_hex = blake3::Hash::from(device_id).to_hex().to_string();

        let mut params = CertificateParams::new(vec![LIMES_TLS_SERVER_NAME.to_string()])
            .map_err(|e| NetError::CertGen(e.to_string()))?;
        let mut dn = RcgenDn::new();
        dn.push(DnType::CommonName, format!("limes-{did_hex}"));
        params.distinguished_name = dn;

        let cert = params
            .self_signed(&rcgen_key)
            .map_err(|e| NetError::CertGen(e.to_string()))?;
        let cert_der = cert.der().clone();

        // Sanity-verify our own certificate parses cleanly to the exact same Ed25519 public key.
        let extracted = extract_ed25519_pubkey_from_cert(&cert_der)?;
        if extracted != dev_pk {
            return Err(NetError::CertGen(
                "generated X.509 SPKI public key does not match DeviceKeypair".to_string(),
            ));
        }

        Ok(Self {
            cert_der,
            pkcs8_der,
            dev_pk,
            device_id,
            // `ring` provider is pinned in workspace Cargo.toml so Windows builds require no CMake/NASM.
            #[allow(deprecated)]
            crypto_provider: Arc::new(rustls::crypto::ring::default_provider()),
        })
    }

    pub fn dev_pk(&self) -> PublicKeyBytes {
        self.dev_pk
    }

    pub fn device_id(&self) -> DeviceId {
        self.device_id
    }

    pub fn cert_der(&self) -> &CertificateDer<'static> {
        &self.cert_der
    }

    fn private_key_der(&self) -> PrivateKeyDer<'static> {
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.pkcs8_der.as_slice().to_vec()))
    }

    /// Builds a `quinn::ServerConfig` enforcing mandatory Ed25519 mTLS client authentication.
    pub fn build_quinn_server_config(
        &self,
        transport_config: Arc<quinn::TransportConfig>,
    ) -> Result<quinn::ServerConfig, NetError> {
        let client_verifier = Arc::new(LimesClientCertVerifier {
            provider: Arc::clone(&self.crypto_provider),
        });

        let mut tls_server = ServerConfig::builder_with_provider(Arc::clone(&self.crypto_provider))
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_client_cert_verifier(client_verifier)
            .with_single_cert(vec![self.cert_der.clone()], self.private_key_der())?;
        tls_server.alpn_protocols = vec![ALPN_LIMES_V1.to_vec()];
        tls_server.max_early_data_size = 0;

        let quic_server_crypto = quinn::crypto::rustls::QuicServerConfig::try_from(tls_server)
            .map_err(|e| NetError::QuicConfig(e.to_string()))?;
        let mut server_config = quinn::ServerConfig::with_crypto(Arc::new(quic_server_crypto));
        server_config.transport_config(transport_config);
        Ok(server_config)
    }

    /// Builds a `quinn::ClientConfig` presenting our Ed25519 client certificate and optionally
    /// pinning the server's exact Ed25519 public key (`expected_dev_pk`) to defeat LAN MITM.
    pub fn build_quinn_client_config(
        &self,
        expected_dev_pk: Option<PublicKeyBytes>,
        transport_config: Arc<quinn::TransportConfig>,
    ) -> Result<quinn::ClientConfig, NetError> {
        let server_verifier = Arc::new(LimesServerCertVerifier {
            expected_dev_pk,
            provider: Arc::clone(&self.crypto_provider),
        });

        let mut tls_client = ClientConfig::builder_with_provider(Arc::clone(&self.crypto_provider))
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .dangerous()
            .with_custom_certificate_verifier(server_verifier)
            .with_client_auth_cert(vec![self.cert_der.clone()], self.private_key_der())?;
        tls_client.alpn_protocols = vec![ALPN_LIMES_V1.to_vec()];

        let quic_client_crypto = quinn::crypto::rustls::QuicClientConfig::try_from(tls_client)
            .map_err(|e| NetError::QuicConfig(e.to_string()))?;
        let mut client_config = quinn::ClientConfig::new(Arc::new(quic_client_crypto));
        client_config.transport_config(transport_config);
        Ok(client_config)
    }
}

/// Extracts the authenticated peer Ed25519 public key and `DeviceID` from an established QUIC
/// connection's mTLS peer certificate chain.
pub fn peer_identity_from_connection(
    conn: &quinn::Connection,
) -> Result<PeerCertIdentity, NetError> {
    let any_id = conn
        .peer_identity()
        .ok_or(NetError::InvalidPeerCert("missing peer certificate chain"))?;
    let certs = any_id
        .downcast::<Vec<CertificateDer<'static>>>()
        .map_err(|_| NetError::InvalidPeerCert("unexpected peer identity type"))?;
    let end_entity = certs
        .first()
        .ok_or(NetError::InvalidPeerCert("empty peer certificate chain"))?;
    let dev_pk = extract_ed25519_pubkey_from_cert(end_entity)?;
    let device_id = derive_device_id(&dev_pk);
    Ok(PeerCertIdentity { dev_pk, device_id })
}

// ---------------------------------------------------------------------------
// Custom rustls mTLS Verifiers
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct LimesServerCertVerifier {
    expected_dev_pk: Option<PublicKeyBytes>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for LimesServerCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, RustlsError> {
        let peer_pk = extract_ed25519_pubkey_from_cert(end_entity)
            .map_err(|_| RustlsError::InvalidCertificate(CertificateError::BadEncoding))?;

        if let Some(expected) = self.expected_dev_pk
            && peer_pk != expected
        {
            return Err(RustlsError::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure,
            ));
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        Err(RustlsError::InvalidCertificate(
            CertificateError::BadSignature,
        ))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        if dss.scheme != SignatureScheme::ED25519 {
            return Err(RustlsError::InvalidCertificate(
                CertificateError::BadSignature,
            ));
        }
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
}

#[derive(Debug)]
struct LimesClientCertVerifier {
    provider: Arc<CryptoProvider>,
}

impl ClientCertVerifier for LimesClientCertVerifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn client_auth_mandatory(&self) -> bool {
        true
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, RustlsError> {
        let _peer_pk = extract_ed25519_pubkey_from_cert(end_entity)
            .map_err(|_| RustlsError::InvalidCertificate(CertificateError::BadEncoding))?;
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        Err(RustlsError::InvalidCertificate(
            CertificateError::BadSignature,
        ))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        if dss.scheme != SignatureScheme::ED25519 {
            return Err(RustlsError::InvalidCertificate(
                CertificateError::BadSignature,
            ));
        }
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
}

// ---------------------------------------------------------------------------
// Strict, bounds-checked ASN.1 DER X.509 Ed25519 SPKI extractor
// ---------------------------------------------------------------------------

/// Parses an X.509 DER certificate and strictly extracts its 32-byte Ed25519 public key
/// from `TBSCertificate.subjectPublicKeyInfo`.
pub fn extract_ed25519_pubkey_from_cert(
    cert: &CertificateDer<'_>,
) -> Result<PublicKeyBytes, NetError> {
    let bytes = cert.as_ref();

    // 1. Certificate ::= SEQUENCE { tbsCertificate, signatureAlgorithm, signatureValue }
    let (cert_tag, cert_body, cert_rest) = read_der_tlv(bytes)?;
    if cert_tag != 0x30 || !cert_rest.is_empty() {
        return Err(NetError::InvalidPeerCert(
            "outer X.509 Certificate must be a single DER SEQUENCE",
        ));
    }

    // 2. tbsCertificate ::= SEQUENCE { ... }
    let (tbs_tag, mut cursor, _) = read_der_tlv(cert_body)?;
    if tbs_tag != 0x30 {
        return Err(NetError::InvalidPeerCert("TBSCertificate must be SEQUENCE"));
    }

    // 3. Optional explicit [0] version
    if cursor.first().copied() == Some(0xA0) {
        let (_, _, next) = read_der_tlv(cursor)?;
        cursor = next;
    }

    // 4. Skip serialNumber, signature, issuer, validity, subject (5 mandatory fields).
    for _ in 0..5 {
        let (_, _, next) = read_der_tlv(cursor)?;
        cursor = next;
    }

    // 5. subjectPublicKeyInfo ::= SEQUENCE { algorithm AlgorithmIdentifier, subjectPublicKey BIT STRING }
    let (spki_tag, spki_body, _) = read_der_tlv(cursor)?;
    if spki_tag != 0x30 {
        return Err(NetError::InvalidPeerCert(
            "subjectPublicKeyInfo must be SEQUENCE",
        ));
    }

    let (alg_tag, alg_body, spki_rest) = read_der_tlv(spki_body)?;
    if alg_tag != 0x30 || alg_body != OID_ED25519_TLV {
        return Err(NetError::InvalidPeerCert(
            "certificate public key algorithm is not Ed25519",
        ));
    }

    let (pk_tag, pk_body, trailing) = read_der_tlv(spki_rest)?;
    if pk_tag != 0x03 || !trailing.is_empty() || pk_body.len() != 33 || pk_body[0] != 0x00 {
        return Err(NetError::InvalidPeerCert(
            "Ed25519 subjectPublicKey BIT STRING has invalid length or padding",
        ));
    }

    let mut pk = [0u8; 32];
    pk.copy_from_slice(&pk_body[1..33]);

    // Confirm the 32 bytes represent a valid Ed25519 curve point.
    VerifyingKey::from_bytes(&pk)
        .map_err(|_| NetError::InvalidPeerCert("invalid Ed25519 public key bytes"))?;

    Ok(pk)
}

/// Reads a single DER TLV `(tag, value_slice, remaining_slice)` with strict bounds checking.
fn read_der_tlv(input: &[u8]) -> Result<(u8, &[u8], &[u8]), NetError> {
    if input.len() < 2 {
        return Err(NetError::InvalidPeerCert("truncated DER header"));
    }
    let tag = input[0];
    let first_len = input[1];
    let (len, header_len) = if first_len & 0x80 == 0 {
        (usize::from(first_len), 2usize)
    } else {
        let num_bytes = usize::from(first_len & 0x7f);
        if num_bytes == 0 || num_bytes > 4 || input.len() < 2 + num_bytes {
            return Err(NetError::InvalidPeerCert("invalid DER length encoding"));
        }
        let mut val = 0usize;
        for &b in &input[2..2 + num_bytes] {
            val = (val << 8) | usize::from(b);
        }
        // Reject non-canonical long-form lengths (< 128) or leading zero bytes.
        if val < 128 || input[2] == 0 {
            return Err(NetError::InvalidPeerCert(
                "non-canonical DER length encoding",
            ));
        }
        (val, 2 + num_bytes)
    };

    let end = header_len
        .checked_add(len)
        .ok_or(NetError::InvalidPeerCert("DER length overflow"))?;
    if end > input.len() {
        return Err(NetError::InvalidPeerCert("truncated DER value"));
    }
    Ok((tag, &input[header_len..end], &input[end..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_and_extracts_ed25519_cert_identity() {
        let kp = DeviceKeypair::generate();
        let tls_id = DeviceTlsIdentity::from_keypair(&kp).unwrap();
        assert_eq!(tls_id.dev_pk(), kp.public_key());
        assert_eq!(tls_id.device_id(), kp.device_id());

        let extracted = extract_ed25519_pubkey_from_cert(tls_id.cert_der()).unwrap();
        assert_eq!(extracted, kp.public_key());
    }

    #[test]
    fn rejects_corrupted_or_truncated_der_certs() {
        let empty = CertificateDer::from(vec![]);
        assert!(extract_ed25519_pubkey_from_cert(&empty).is_err());

        let garbage = CertificateDer::from(vec![0x30, 0x03, 0x01, 0x02, 0x03]);
        assert!(extract_ed25519_pubkey_from_cert(&garbage).is_err());
    }
}
