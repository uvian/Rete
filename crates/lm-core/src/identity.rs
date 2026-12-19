//! Dual-tier cryptographic identity persistence (`identity.key`) for `lm-core`.
//!
//! Enforces `docs/02-protocol-and-relay-spec.md` Section 1:
//! - Primary devices (e.g., Desktop) hold both `user_sk` (`UserKeypair`) and `dev_sk`/`dev_dh_sk`
//!   (`DeviceKeypair`) + a signed `DeviceCert`.
//! - Secondary paired devices (e.g., Android paired via Stream `0x05` QR) hold ONLY `user_pk` +
//!   `DeviceKeypair` + their desktop-signed `DeviceCert` (`user_kp == None`, never storing `user_sk`).

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use lm_crypto::{DeviceKeypair, UserKeypair, derive_user_id, verify_device_cert};
use lm_proto::{
    DeviceCert, DeviceId, DeviceType, PublicKeyBytes, UserId, decode_postcard, encode_postcard,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::CoreError;

/// Canonical 64-char lowercase hex encoding for 32-byte `UserId` / `DeviceId` / `HashBytes`.
pub fn id_to_hex(id: &[u8; 32]) -> String {
    blake3::Hash::from(*id).to_hex().to_string()
}

/// Decodes a 64-char hex string into a 32-byte `UserId` / `DeviceId` / `HashBytes`.
pub fn hex_to_id(hex: &str) -> Result<[u8; 32], CoreError> {
    let bytes = decode_hex_vec(hex)?;
    if bytes.len() != 32 {
        return Err(CoreError::InvalidArgument(format!(
            "expected 32-byte hex ID, got {} bytes",
            bytes.len()
        )));
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    Ok(out)
}

/// Short 12-char hex prefix for human-readable logging and CLI display.
pub fn short_id_hex(id: &[u8; 32]) -> String {
    let full = id_to_hex(id);
    full[..12].to_string()
}

/// Canonical DM conversation ID: `dm:<user_id_hex>`.
pub fn dm_conv_id(peer_user_id: &UserId) -> String {
    format!("dm:{}", id_to_hex(peer_user_id))
}

/// Canonical Group conversation ID: `grp:<group_id>`.
pub fn group_conv_id(group_id: &str) -> String {
    format!("grp:{group_id}")
}

/// Canonical self-chat ("File Transfer Assistant" / notes to self) conversation ID.
pub const SELF_CONV_ID: &str = "self";

/// Serialized on-disk representation saved at `<DataDir>/identity.key`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedIdentityFile {
    /// Present ONLY on primary devices; `None` on QR-paired secondary/Android devices.
    #[serde(default)]
    user_sk_hex: Option<String>,
    #[serde(default)]
    user_pk_hex: Option<String>,
    dev_sk_hex: String,
    dev_dh_sk_hex: String,
    device_cert_hex: String,
    display_name: String,
    #[serde(default)]
    department: String,
    device_name: String,
    #[serde(default = "default_device_type")]
    device_type: DeviceType,
}

fn default_device_type() -> DeviceType {
    DeviceType::Desktop
}

/// In-memory dual-tier identity held by a running `LimesCore` instance.
pub struct CoreIdentity {
    user_kp: Option<UserKeypair>,
    user_pk: PublicKeyBytes,
    user_id: UserId,
    dev_kp: Arc<DeviceKeypair>,
    device_cert: DeviceCert,
    display_name: String,
    department: String,
    device_name: String,
    device_type: DeviceType,
}

impl CoreIdentity {
    /// Loads `<DataDir>/identity.key` if present, otherwise generates a fresh primary identity
    /// (`UserKeypair` + `DeviceKeypair` + self-signed `DeviceCert`) and atomically persists it.
    pub fn load_or_create(
        path: &Path,
        display_name: &str,
        department: &str,
        device_name: &str,
        device_type: DeviceType,
    ) -> Result<Self, CoreError> {
        if path.is_file() {
            let raw = std::fs::read_to_string(path)?;
            let saved: PersistedIdentityFile = serde_json::from_str(&raw)?;
            let dev_sk = Zeroizing::new(decode_hex_32(&saved.dev_sk_hex)?);
            let dev_dh_sk = Zeroizing::new(decode_hex_32(&saved.dev_dh_sk_hex)?);
            let cert_bytes = decode_hex_vec(&saved.device_cert_hex)?;
            let device_cert: DeviceCert = decode_postcard(&cert_bytes)?;
            let (cert_uid, cert_did) = verify_device_cert(&device_cert)?;

            let dev_kp = Arc::new(DeviceKeypair::from_secret_bytes(*dev_sk, *dev_dh_sk));
            if dev_kp.device_id() != cert_did || dev_kp.public_key() != device_cert.dev_pk {
                return Err(CoreError::InvalidArgument(
                    "persisted identity.key DeviceCert does not match device keypair".to_string(),
                ));
            }

            let (user_kp, user_pk) = match saved.user_sk_hex {
                Some(sk_hex) => {
                    let sk = Zeroizing::new(decode_hex_32(&sk_hex)?);
                    let kp = UserKeypair::from_secret_bytes(*sk);
                    let pk = kp.public_key();
                    (Some(kp), pk)
                }
                None => {
                    let pk = match saved.user_pk_hex {
                        Some(pk_hex) => decode_hex_32(&pk_hex)?,
                        None => device_cert.user_pk,
                    };
                    (None, pk)
                }
            };

            let user_id = derive_user_id(&user_pk);
            if user_id != cert_uid {
                return Err(CoreError::InvalidArgument(
                    "persisted identity.key user_pk does not match DeviceCert".to_string(),
                ));
            }

            return Ok(Self {
                user_kp,
                user_pk,
                user_id,
                dev_kp,
                device_cert,
                display_name: saved.display_name,
                department: saved.department,
                device_name: saved.device_name,
                device_type: saved.device_type,
            });
        }

        let user_kp = UserKeypair::generate();
        let dev_kp = Arc::new(DeviceKeypair::generate());
        let device_cert = user_kp.issue_device_cert(
            dev_kp.public_key(),
            dev_kp.dh_public_key(),
            device_name.to_string(),
            device_type,
            now_unix_ms(),
        )?;
        let user_pk = user_kp.public_key();
        let user_id = user_kp.user_id();

        let identity = Self {
            user_kp: Some(user_kp),
            user_pk,
            user_id,
            dev_kp,
            device_cert,
            display_name: display_name.to_string(),
            department: department.to_string(),
            device_name: device_name.to_string(),
            device_type,
        };
        identity.save_atomic(path)?;
        Ok(identity)
    }

    /// Atomically persists the current identity (including least-privilege paired state where
    /// `user_kp` is `None`) to `path`.
    pub fn save_atomic(&self, path: &Path) -> Result<(), CoreError> {
        let cert_bytes = encode_postcard(&self.device_cert)?;
        let user_sk_hex = self
            .user_kp
            .as_ref()
            .map(|kp| encode_hex(&*kp.secret_bytes()));

        let persisted = PersistedIdentityFile {
            user_sk_hex,
            user_pk_hex: Some(encode_hex(&self.user_pk)),
            dev_sk_hex: encode_hex(&*self.dev_kp.sign_secret_bytes()),
            dev_dh_sk_hex: encode_hex(&*self.dev_kp.dh_secret_bytes()),
            device_cert_hex: encode_hex(&cert_bytes),
            display_name: self.display_name.clone(),
            department: self.department.clone(),
            device_name: self.device_name.clone(),
            device_type: self.device_type,
        };
        let json = serde_json::to_string_pretty(&persisted)?;
        atomic_write_secret(path, json.as_bytes())
    }

    /// Adopts a desktop-signed `DeviceCert` received via Stream `0x05` QR pairing, intentionally
    /// dropping any local `user_sk` so the paired secondary device obeys least-privilege isolation.
    pub fn adopt_paired_cert(
        &mut self,
        user_pk: PublicKeyBytes,
        device_cert: DeviceCert,
        display_name: String,
        department: String,
        path: &Path,
    ) -> Result<(), CoreError> {
        let (cert_uid, cert_did) = verify_device_cert(&device_cert)?;
        if cert_did != self.dev_kp.device_id() || device_cert.dev_pk != self.dev_kp.public_key() {
            return Err(CoreError::InvalidArgument(
                "paired DeviceCert does not match local device public key".to_string(),
            ));
        }
        let expected_uid = derive_user_id(&user_pk);
        if cert_uid != expected_uid || device_cert.user_pk != user_pk {
            return Err(CoreError::InvalidArgument(
                "paired DeviceCert user_pk mismatch".to_string(),
            ));
        }

        // Least-privilege principle: a QR-paired secondary device NEVER holds `user_sk`.
        self.user_kp = None;
        self.user_pk = user_pk;
        self.user_id = expected_uid;
        self.device_cert = device_cert;
        self.display_name = display_name;
        self.department = department;
        self.save_atomic(path)?;
        Ok(())
    }

    /// Returns `true` if this device holds the account master secret key `user_sk`.
    pub fn has_master_user_key(&self) -> bool {
        self.user_kp.is_some()
    }

    pub fn user_keypair(&self) -> Result<&UserKeypair, CoreError> {
        self.user_kp.as_ref().ok_or(CoreError::NotPrimaryDevice)
    }

    pub fn user_pk(&self) -> PublicKeyBytes {
        self.user_pk
    }

    pub fn user_id(&self) -> UserId {
        self.user_id
    }

    pub fn device_keypair(&self) -> Arc<DeviceKeypair> {
        Arc::clone(&self.dev_kp)
    }

    pub fn device_id(&self) -> DeviceId {
        self.dev_kp.device_id()
    }

    pub fn device_cert(&self) -> DeviceCert {
        self.device_cert.clone()
    }

    pub fn display_name(&self) -> &str {
        &self.display_name
    }

    pub fn department(&self) -> &str {
        &self.department
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    pub fn device_type(&self) -> DeviceType {
        self.device_type
    }

    pub fn update_profile_names(&mut self, display_name: String, department: String) {
        self.display_name = display_name;
        self.department = department;
    }
}

fn atomic_write_secret(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "identity.key".to_string());
    let tmp = path.with_file_name(format!("{file_name}.{}.tmp", ulid::Ulid::new()));

    {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }

    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(CoreError::Io(err));
    }
    Ok(())
}

pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

pub(crate) fn decode_hex_vec(hex: &str) -> Result<Vec<u8>, CoreError> {
    let trimmed = hex.trim();
    if !trimmed.is_ascii() {
        return Err(CoreError::InvalidArgument(
            "hex string must contain only ASCII characters".into(),
        ));
    }
    if !trimmed.len().is_multiple_of(2) {
        return Err(CoreError::InvalidArgument(
            "hex string has odd length".into(),
        ));
    }
    let mut out = Vec::with_capacity(trimmed.len() / 2);
    for i in (0..trimmed.len()).step_by(2) {
        let byte = u8::from_str_radix(&trimmed[i..i + 2], 16)
            .map_err(|_| CoreError::InvalidArgument("invalid hex digit".into()))?;
        out.push(byte);
    }
    Ok(out)
}

fn decode_hex_32(hex: &str) -> Result<[u8; 32], CoreError> {
    let vec = decode_hex_vec(hex)?;
    if vec.len() != 32 {
        return Err(CoreError::InvalidArgument(format!(
            "expected 32 bytes, got {}",
            vec.len()
        )));
    }
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&vec);
    Ok(arr)
}

pub(crate) fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
