//! Signed LAN P2P auto-update manifest, SemVer comparison helpers, and wire control frames (V1.1-A).

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::{
    DOMAIN_RELEASE_MANIFEST_V1, HashBytes, MAX_RELEASE_CHANGELOG_BYTES,
    MAX_RELEASE_FILE_NAME_BYTES, MAX_RELEASE_PACKAGE_BYTES, MAX_RELEASE_PLATFORM_BYTES,
    MAX_RELEASE_VERSION_BYTES, ProtoError, PublicKeyBytes, SignatureBytes,
};

/// Signed release manifest distributed over LAN P2P control frames and `.limes-release.json` files.
///
/// The Ed25519 signature covers all fields except `signature`, encoded via canonical Postcard bytes
/// prefixed with [`DOMAIN_RELEASE_MANIFEST_V1`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseManifest {
    pub version: String,
    pub min_compatible_version: String,
    pub target_platform: String,
    pub file_name: String,
    pub file_size: u64,
    pub blake3_hash: HashBytes,
    pub changelog: String,
    pub published_at_ms: u64,
    pub publisher_pk: PublicKeyBytes,
    #[serde(with = "crate::bytes64")]
    pub signature: SignatureBytes,
}

#[derive(Serialize)]
struct ReleaseManifestSigningPayload<'a> {
    version: &'a str,
    min_compatible_version: &'a str,
    target_platform: &'a str,
    file_name: &'a str,
    file_size: u64,
    blake3_hash: &'a HashBytes,
    changelog: &'a str,
    published_at_ms: u64,
    publisher_pk: &'a PublicKeyBytes,
}

/// Human-readable JSON representation for `.limes-release.json` files on disk, encoding binary
/// hashes, public keys, and Ed25519 signatures as lowercase hexadecimal strings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseManifestJson {
    pub version: String,
    #[serde(default)]
    pub min_compatible_version: String,
    pub target_platform: String,
    pub file_name: String,
    pub file_size: u64,
    pub blake3_hash: String,
    #[serde(default)]
    pub changelog: String,
    pub published_at_ms: u64,
    pub publisher_pk: String,
    pub signature: String,
}

impl ReleaseManifest {
    /// Validates structural bounds, safe filename rules, and SemVer syntax (excluding Ed25519 signature).
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.version.is_empty() || self.version.len() > MAX_RELEASE_VERSION_BYTES {
            return Err(ProtoError::InvalidField {
                field: "version",
                reason: "must be non-empty and within version length limit",
            });
        }
        parse_semver(&self.version)?;

        if !self.min_compatible_version.is_empty() {
            if self.min_compatible_version.len() > MAX_RELEASE_VERSION_BYTES {
                return Err(ProtoError::FieldTooLong {
                    field: "min_compatible_version",
                    actual: self.min_compatible_version.len(),
                    max: MAX_RELEASE_VERSION_BYTES,
                });
            }
            parse_semver(&self.min_compatible_version)?;
        }

        if self.target_platform.is_empty()
            || self.target_platform.len() > MAX_RELEASE_PLATFORM_BYTES
        {
            return Err(ProtoError::InvalidField {
                field: "target_platform",
                reason: "must be 1..=64 bytes",
            });
        }

        validate_release_file_name(&self.file_name)?;

        if self.file_size == 0 || self.file_size > MAX_RELEASE_PACKAGE_BYTES {
            return Err(ProtoError::InvalidField {
                field: "file_size",
                reason: "must be within 1..=MAX_RELEASE_PACKAGE_BYTES",
            });
        }

        if self.changelog.len() > MAX_RELEASE_CHANGELOG_BYTES {
            return Err(ProtoError::FieldTooLong {
                field: "changelog",
                actual: self.changelog.len(),
                max: MAX_RELEASE_CHANGELOG_BYTES,
            });
        }

        Ok(())
    }

    /// Returns the domain-separated canonical bytes covered by `signature`
    /// (`"limes-release-manifest-v1"` || postcard(fields)).
    pub fn signing_bytes(&self) -> Result<Vec<u8>, ProtoError> {
        let payload = ReleaseManifestSigningPayload {
            version: &self.version,
            min_compatible_version: &self.min_compatible_version,
            target_platform: &self.target_platform,
            file_name: &self.file_name,
            file_size: self.file_size,
            blake3_hash: &self.blake3_hash,
            changelog: &self.changelog,
            published_at_ms: self.published_at_ms,
            publisher_pk: &self.publisher_pk,
        };
        let encoded = postcard::to_allocvec(&payload)?;
        let mut out = Vec::with_capacity(DOMAIN_RELEASE_MANIFEST_V1.len() + encoded.len());
        out.extend_from_slice(DOMAIN_RELEASE_MANIFEST_V1);
        out.extend_from_slice(&encoded);
        Ok(out)
    }

    /// Converts into the hex-encoded JSON file model (`.limes-release.json`).
    pub fn to_json_model(&self) -> ReleaseManifestJson {
        ReleaseManifestJson {
            version: self.version.clone(),
            min_compatible_version: self.min_compatible_version.clone(),
            target_platform: self.target_platform.clone(),
            file_name: self.file_name.clone(),
            file_size: self.file_size,
            blake3_hash: encode_hex(&self.blake3_hash),
            changelog: self.changelog.clone(),
            published_at_ms: self.published_at_ms,
            publisher_pk: encode_hex(&self.publisher_pk),
            signature: encode_hex(&self.signature),
        }
    }

    /// Reconstructs a `ReleaseManifest` from its hex-encoded JSON file model.
    pub fn from_json_model(model: ReleaseManifestJson) -> Result<Self, ProtoError> {
        let blake3_hash = decode_hex_32(&model.blake3_hash, "blake3_hash")?;
        let publisher_pk = decode_hex_32(&model.publisher_pk, "publisher_pk")?;
        let signature = decode_hex_64(&model.signature, "signature")?;
        let manifest = Self {
            version: model.version,
            min_compatible_version: model.min_compatible_version,
            target_platform: model.target_platform,
            file_name: model.file_name,
            file_size: model.file_size,
            blake3_hash,
            changelog: model.changelog,
            published_at_ms: model.published_at_ms,
            publisher_pk,
            signature,
        };
        manifest.validate()?;
        Ok(manifest)
    }
}

/// Announces the sender's highest locally cached, verified release manifest (or `None` in reply to `UpdateQuery`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAnnounce {
    pub manifest: Option<ReleaseManifest>,
}

/// Queries a capable (`CAP_SIGNED_UPDATE`) LAN peer for any newer verified release for `target_platform`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateQuery {
    pub target_platform: String,
    pub current_version: String,
}

impl UpdateQuery {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.target_platform.is_empty()
            || self.target_platform.len() > MAX_RELEASE_PLATFORM_BYTES
        {
            return Err(ProtoError::InvalidField {
                field: "target_platform",
                reason: "must be 1..=64 bytes",
            });
        }
        if self.current_version.is_empty() || self.current_version.len() > MAX_RELEASE_VERSION_BYTES
        {
            return Err(ProtoError::InvalidField {
                field: "current_version",
                reason: "must be 1..=32 bytes",
            });
        }
        parse_semver(&self.current_version)?;
        Ok(())
    }
}

/// Requests a verified seeder peer to stream the release installer back over QUIC Stream `0x02`
/// (automatically supporting direct LAN transfer, Stream `0x03` E2EE relay, and `.part` resume).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatePackageRequest {
    pub version: String,
    pub blake3_hash: HashBytes,
    pub transfer_id: String,
}

impl UpdatePackageRequest {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.version.is_empty() || self.version.len() > MAX_RELEASE_VERSION_BYTES {
            return Err(ProtoError::InvalidField {
                field: "version",
                reason: "must be 1..=32 bytes",
            });
        }
        parse_semver(&self.version)?;
        if self.transfer_id.is_empty() || self.transfer_id.len() > 64 {
            return Err(ProtoError::InvalidField {
                field: "transfer_id",
                reason: "must be 1..=64 bytes",
            });
        }
        Ok(())
    }
}

/// Parsed SemVer version (`MAJOR.MINOR.PATCH[-prerelease]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_prerelease(a, b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let mut iter_a = a.split('.');
    let mut iter_b = b.split('.');
    loop {
        match (iter_a.next(), iter_b.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(pa), Some(pb)) => {
                let ord = match (pa.parse::<u64>(), pb.parse::<u64>()) {
                    (Ok(na), Ok(nb)) => na.cmp(&nb),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => pa.cmp(pb),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// Parses a SemVer string (`"0.2.0"`, `"v1.3.4-rc.1"`), stripping optional build metadata (`+...`).
pub fn parse_semver(raw: &str) -> Result<SemVer, ProtoError> {
    let trimmed = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
    let without_build = trimmed.split('+').next().unwrap_or(trimmed);
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) if !p.is_empty() => (c, Some(p.to_string())),
        Some(_) => {
            return Err(ProtoError::InvalidField {
                field: "version",
                reason: "empty prerelease identifier",
            });
        }
        None => (without_build, None),
    };

    let mut parts = core.split('.');
    let major =
        parts
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or(ProtoError::InvalidField {
                field: "version",
                reason: "invalid SemVer major component",
            })?;
    let minor =
        parts
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or(ProtoError::InvalidField {
                field: "version",
                reason: "invalid SemVer minor component",
            })?;
    let patch =
        parts
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or(ProtoError::InvalidField {
                field: "version",
                reason: "invalid SemVer patch component",
            })?;
    if parts.next().is_some() {
        return Err(ProtoError::InvalidField {
            field: "version",
            reason: "too many SemVer dot components",
        });
    }

    Ok(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

/// Compares two SemVer strings according to SemVer 2.0.0 precedence.
pub fn compare_versions(a: &str, b: &str) -> Result<Ordering, ProtoError> {
    Ok(parse_semver(a)?.cmp(&parse_semver(b)?))
}

/// Returns `true` strictly when `candidate > current` (rejects equal and downgrade versions).
pub fn is_version_newer(candidate: &str, current: &str) -> Result<bool, ProtoError> {
    Ok(compare_versions(candidate, current)? == Ordering::Greater)
}

/// Returns `true` when `current >= min_compatible` (or `min_compatible` is empty).
pub fn is_version_compatible(current: &str, min_compatible: &str) -> Result<bool, ProtoError> {
    if min_compatible.trim().is_empty() {
        return Ok(true);
    }
    Ok(compare_versions(current, min_compatible)? != Ordering::Less)
}

/// Canonical target platform identifier for the compiled host binary (e.g. `"windows-x86_64"`).
pub const fn current_target_platform() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-x86_64"
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        "windows-aarch64"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "linux-x86_64"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        "linux-aarch64"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "macos-x86_64"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "macos-aarch64"
    }
    #[cfg(all(target_os = "android", target_arch = "aarch64"))]
    {
        "android-aarch64"
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "aarch64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "android", target_arch = "aarch64"),
    )))]
    {
        "unknown"
    }
}

/// Returns `true` if `manifest_platform` matches `host_platform` (case-insensitive) or `"any"`.
pub fn platform_matches(manifest_platform: &str, host_platform: &str) -> bool {
    let mp = manifest_platform.trim();
    mp.eq_ignore_ascii_case("any") || mp.eq_ignore_ascii_case(host_platform.trim())
}

const WINDOWS_RESERVED_RELEASE_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

fn validate_release_file_name(name: &str) -> Result<(), ProtoError> {
    if name.is_empty() || name.len() > MAX_RELEASE_FILE_NAME_BYTES {
        return Err(ProtoError::InvalidField {
            field: "file_name",
            reason: "must be 1..=255 bytes",
        });
    }
    if name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains(':')
        || name.contains('\0')
        || name.contains("..")
        || name.ends_with([' ', '.'])
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return Err(ProtoError::InvalidField {
            field: "file_name",
            reason: "contains forbidden path traversal, separator, ADS, or illegal characters",
        });
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    if WINDOWS_RESERVED_RELEASE_NAMES
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
    {
        return Err(ProtoError::InvalidField {
            field: "file_name",
            reason: "must not use a Windows reserved device name",
        });
    }
    Ok(())
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex_vec(hex: &str, field: &'static str) -> Result<Vec<u8>, ProtoError> {
    let trimmed = hex.trim();
    if !trimmed.is_ascii() {
        return Err(ProtoError::InvalidField {
            field,
            reason: "hex string must contain only ASCII characters",
        });
    }
    if !trimmed.len().is_multiple_of(2) {
        return Err(ProtoError::InvalidField {
            field,
            reason: "hex string has odd length",
        });
    }
    let mut out = Vec::with_capacity(trimmed.len() / 2);
    for i in (0..trimmed.len()).step_by(2) {
        let byte =
            u8::from_str_radix(&trimmed[i..i + 2], 16).map_err(|_| ProtoError::InvalidField {
                field,
                reason: "invalid hex character",
            })?;
        out.push(byte);
    }
    Ok(out)
}

fn decode_hex_32(hex: &str, field: &'static str) -> Result<[u8; 32], ProtoError> {
    let vec = decode_hex_vec(hex, field)?;
    if vec.len() != 32 {
        return Err(ProtoError::InvalidField {
            field,
            reason: "expected 32-byte hex value",
        });
    }
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&vec);
    Ok(arr)
}

fn decode_hex_64(hex: &str, field: &'static str) -> Result<[u8; 64], ProtoError> {
    let vec = decode_hex_vec(hex, field)?;
    if vec.len() != 64 {
        return Err(ProtoError::InvalidField {
            field,
            reason: "expected 64-byte hex value",
        });
    }
    let mut arr = [0u8; 64];
    arr.copy_from_slice(&vec);
    Ok(arr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_file_name_rejects_ads_reserved_and_illegal_chars() {
        assert!(validate_release_file_name("Limes-1.1.0-setup.exe").is_ok());
        for bad in [
            "C:evil.exe",
            "foo.exe:Zone.Identifier",
            "CON",
            "NUL.txt",
            "com1.exe",
            "lpt9",
            "bad.exe.",
            "bad.exe ",
            "bad*name.exe",
            "bad?name.exe",
            "bad\nname.exe",
            "../evil.exe",
        ] {
            assert!(
                validate_release_file_name(bad).is_err(),
                "expected invalid release file_name for {bad:?}"
            );
        }
    }

    #[test]
    fn decode_hex_rejects_non_ascii_without_panic() {
        // 64 bytes of UTF-8 consisting of multi-byte characters (would panic on byte slicing).
        let non_ascii = format!("{}aa", "测".repeat(20) + "ab");
        assert_eq!(non_ascii.len(), 64);
        assert!(decode_hex_32(&non_ascii, "test_field").is_err());
    }
}
