//! V1.1-A LAN P2P Ed25519 Signed Auto-Update state machine, staging, verification & resume support.

use std::collections::HashSet;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use lm_crypto::{
    ct_eq_hash, effective_trusted_publisher_pks, verify_release_manifest,
    verify_release_package_file,
};
use lm_net::FileOfferDecision;
use lm_proto::{
    DeviceId, FileOffer, FileRejectReason, PublicKeyBytes, ReleaseManifest, ReleaseManifestJson,
    compare_versions, current_target_platform, is_version_compatible, is_version_newer,
    platform_matches,
};
use lm_storage::part_path_for;
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use crate::CoreError;
use crate::identity::now_unix_ms;

/// Locally stored installer package whose Ed25519 signature and full-file BLAKE3 passed verification.
#[derive(Debug, Clone)]
pub struct VerifiedLocalRelease {
    pub manifest: ReleaseManifest,
    pub package_path: PathBuf,
    pub manifest_path: PathBuf,
    pub imported_at_ms: u64,
}

/// Active Stream `0x02` update installer download requested by the local user.
#[derive(Debug, Clone)]
pub struct ActiveUpdateDownload {
    pub manifest: ReleaseManifest,
    pub seeder_device_id: DeviceId,
    pub transfer_id: String,
    pub final_path: PathBuf,
    pub bitmap_path: PathBuf,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub resumed_bytes: u64,
}

/// Lifecycle phase of the local update download & verification flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateDownloadPhase {
    Idle,
    Downloading,
    Verifying,
    ReadyToInstall,
    Failed,
}

/// Serialized UI/CLI snapshot of LAN signed update state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateStatusSnapshot {
    pub current_version: String,
    pub target_platform: String,
    pub shared_release: Option<ReleaseManifestJson>,
    pub available_update: Option<ReleaseManifestJson>,
    pub available_seeder_count: usize,
    pub download_phase: UpdateDownloadPhase,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub ready_package_path: Option<String>,
    pub last_error: Option<String>,
}

/// In-memory LAN P2P signed auto-update coordinator state.
#[derive(Debug)]
pub struct UpdateManagerState {
    pub current_version: String,
    pub target_platform: String,
    pub trusted_publisher_pks: Vec<PublicKeyBytes>,
    /// Verified release currently shared by this node to LAN peers.
    pub shared_release: Option<VerifiedLocalRelease>,
    /// Highest verified release strictly newer than `current_version` discovered from LAN peers.
    pub available_update: Option<ReleaseManifest>,
    /// Online/known seeder device IDs that advertised `available_update`.
    pub available_seeders: HashSet<DeviceId>,
    /// In-flight user-requested Stream `0x02` download.
    pub active_download: Option<ActiveUpdateDownload>,
    /// Downloaded and doubly-verified release ready for "Restart & Install".
    pub ready_to_install: Option<VerifiedLocalRelease>,
    pub download_phase: UpdateDownloadPhase,
    pub last_error: Option<String>,
}

impl UpdateManagerState {
    pub fn new(
        current_version: String,
        target_platform: Option<String>,
        override_trusted_pks: &[PublicKeyBytes],
    ) -> Self {
        Self {
            current_version,
            target_platform: target_platform
                .unwrap_or_else(|| current_target_platform().to_string()),
            trusted_publisher_pks: effective_trusted_publisher_pks(override_trusted_pks),
            shared_release: None,
            available_update: None,
            available_seeders: HashSet::new(),
            active_download: None,
            ready_to_install: None,
            download_phase: UpdateDownloadPhase::Idle,
            last_error: None,
        }
    }

    pub fn snapshot(&self) -> UpdateStatusSnapshot {
        let (downloaded_bytes, total_bytes) = if let Some(dl) = &self.active_download {
            (dl.downloaded_bytes, dl.total_bytes)
        } else if let Some(ready) = &self.ready_to_install {
            (ready.manifest.file_size, ready.manifest.file_size)
        } else {
            (
                0,
                self.available_update
                    .as_ref()
                    .map(|m| m.file_size)
                    .unwrap_or(0),
            )
        };

        UpdateStatusSnapshot {
            current_version: self.current_version.clone(),
            target_platform: self.target_platform.clone(),
            shared_release: self
                .shared_release
                .as_ref()
                .map(|r| r.manifest.to_json_model()),
            available_update: self
                .available_update
                .as_ref()
                .map(ReleaseManifest::to_json_model),
            available_seeder_count: self.available_seeders.len(),
            download_phase: self.download_phase,
            downloaded_bytes,
            total_bytes,
            ready_package_path: self
                .ready_to_install
                .as_ref()
                .map(|r| r.package_path.to_string_lossy().into_owned()),
            last_error: self.last_error.clone(),
        }
    }

    /// Evaluates a peer-advertised [`ReleaseManifest`] after cryptographic & anti-downgrade checks.
    ///
    /// Returns `Ok(Some((manifest, seeder_count)))` when a newly discovered or higher verified
    /// release is accepted, `Ok(None)` when the manifest is valid but not newer (or already tracked),
    /// and `Err(...)` when the signature, publisher key, version, or platform is rejected.
    pub fn record_discovered_manifest(
        &mut self,
        manifest: ReleaseManifest,
        seeder_did: DeviceId,
    ) -> Result<Option<(ReleaseManifest, usize)>, CoreError> {
        verify_release_manifest(&manifest, &self.trusted_publisher_pks)?;
        if !platform_matches(&manifest.target_platform, &self.target_platform) {
            return Ok(None);
        }
        // Strict anti-downgrade & compatibility check.
        if !is_version_newer(&manifest.version, &self.current_version)? {
            debug!(
                candidate = %manifest.version,
                current = %self.current_version,
                "ignoring non-newer or downgrade ReleaseManifest"
            );
            return Ok(None);
        }
        if !is_version_compatible(&self.current_version, &manifest.min_compatible_version)? {
            warn!(
                candidate = %manifest.version,
                min_compat = %manifest.min_compatible_version,
                current = %self.current_version,
                "ignoring incompatible ReleaseManifest (current version below min_compatible_version)"
            );
            return Ok(None);
        }

        if let Some(existing) = &self.available_update {
            let ord = compare_versions(&manifest.version, &existing.version)?;
            match ord {
                std::cmp::Ordering::Less => return Ok(None),
                std::cmp::Ordering::Equal => {
                    if ct_eq_hash(&manifest.blake3_hash, &existing.blake3_hash) {
                        let inserted = self.available_seeders.insert(seeder_did);
                        if inserted {
                            return Ok(Some((existing.clone(), self.available_seeders.len())));
                        }
                    }
                    return Ok(None);
                }
                std::cmp::Ordering::Greater => {
                    // Strictly higher signed release replaces older discovery.
                    self.available_seeders.clear();
                    self.available_seeders.insert(seeder_did);
                    self.available_update = Some(manifest.clone());
                    // Reset download phase if a higher version appeared and we're not currently mid-download.
                    if self.active_download.is_none()
                        && let Some(ready) = &self.ready_to_install
                        && !ct_eq_hash(&ready.manifest.blake3_hash, &manifest.blake3_hash)
                    {
                        self.ready_to_install = None;
                        self.download_phase = UpdateDownloadPhase::Idle;
                    }
                    return Ok(Some((manifest, self.available_seeders.len())));
                }
            }
        }

        self.available_seeders.insert(seeder_did);
        self.available_update = Some(manifest.clone());
        Ok(Some((manifest, self.available_seeders.len())))
    }

    /// Returns a shareable local release matching `(version, blake3_hash)` if present and on disk.
    pub fn find_shareable_package(
        &self,
        version: &str,
        blake3_hash: &[u8; 32],
    ) -> Option<&VerifiedLocalRelease> {
        if let Some(shared) = &self.shared_release
            && shared.manifest.version == version
            && ct_eq_hash(&shared.manifest.blake3_hash, blake3_hash)
            && shared.package_path.is_file()
        {
            return Some(shared);
        }
        if let Some(ready) = &self.ready_to_install
            && ready.manifest.version == version
            && ct_eq_hash(&ready.manifest.blake3_hash, blake3_hash)
            && ready.package_path.is_file()
        {
            return Some(ready);
        }
        None
    }

    /// Returns the highest verified shareable manifest compatible with `requested_platform` (and
    /// strictly newer than `requester_version`).
    pub fn manifest_for_query(
        &self,
        requested_platform: &str,
        requester_version: &str,
    ) -> Option<ReleaseManifest> {
        let candidate = self
            .shared_release
            .as_ref()
            .or(self.ready_to_install.as_ref())?;
        if !candidate.package_path.is_file() {
            return None;
        }
        if !platform_matches(&candidate.manifest.target_platform, requested_platform) {
            return None;
        }
        if is_version_newer(&candidate.manifest.version, requester_version).unwrap_or(false) {
            Some(candidate.manifest.clone())
        } else {
            None
        }
    }

    /// Validates an incoming Stream `0x02` `FileOffer` tagged with `__limes_update__:` against our
    /// explicitly requested [`ActiveUpdateDownload`]. Unsolicited offers are always rejected.
    pub fn decide_incoming_update_offer(
        &self,
        peer_device_id: DeviceId,
        offer: &FileOffer,
    ) -> FileOfferDecision {
        let Some(dl) = &self.active_download else {
            return FileOfferDecision::Reject {
                reason: FileRejectReason::UserDeclined,
                detail: "no active update download requested".to_string(),
            };
        };
        if dl.seeder_device_id != peer_device_id
            || dl.transfer_id != offer.transfer_id
            || dl.manifest.file_size != offer.size
            || !ct_eq_hash(&dl.manifest.blake3_hash, &offer.blake3_file_hash)
        {
            warn!(
                expected_tid = %dl.transfer_id,
                incoming_tid = %offer.transfer_id,
                "rejected mismatched or unsolicited update FileOffer"
            );
            return FileOfferDecision::Reject {
                reason: FileRejectReason::UserDeclined,
                detail: "update FileOffer does not match requested release manifest".to_string(),
            };
        }

        // Load sidecar resume bitmap ONLY if the matching `.part` file exists on disk.
        let part_path = part_path_for(&dl.final_path);
        let resume_bitmap = if part_path.is_file() && dl.bitmap_path.is_file() {
            std::fs::read(&dl.bitmap_path).unwrap_or_default()
        } else {
            Vec::new()
        };

        FileOfferDecision::AcceptCustomNoDb {
            final_path: dl.final_path.clone(),
            resume_bitmap,
            bitmap_sidecar_path: Some(dl.bitmap_path.clone()),
        }
    }
}

/// Canonical filename suffix for Rete signed release manifest files.
pub const RELEASE_MANIFEST_SUFFIX: &str = ".rete-release.json";
const CACHED_MANIFEST_FILE_NAME: &str = "manifest.rete-release.json";
const LEGACY_CACHED_MANIFEST_FILE_NAME: &str = "manifest.limes-release.json";

/// Parses a `.rete-release.json` (or legacy `.limes-release.json`) file from disk into a
/// validated [`ReleaseManifest`].
pub fn load_manifest_file(manifest_path: &Path) -> Result<ReleaseManifest, CoreError> {
    let raw = std::fs::read_to_string(manifest_path)?;
    let model: ReleaseManifestJson = serde_json::from_str(&raw)?;
    Ok(ReleaseManifest::from_json_model(model)?)
}

/// Verifies `(package_src, manifest_src)` against `trusted_publisher_pks` (Ed25519 + full-file
/// BLAKE3), then atomically copies both into `<updates_dir>/staged/<version>/`.
pub fn stage_verified_release_sync(
    updates_dir: &Path,
    package_src: &Path,
    manifest_src: &Path,
    trusted_publisher_pks: &[PublicKeyBytes],
) -> Result<VerifiedLocalRelease, CoreError> {
    if !package_src.is_file() {
        return Err(CoreError::InvalidArgument(format!(
            "安装包文件不存在：{}",
            package_src.display()
        )));
    }
    if !manifest_src.is_file() {
        return Err(CoreError::InvalidArgument(format!(
            "更新清单文件不存在：{}",
            manifest_src.display()
        )));
    }

    let manifest = load_manifest_file(manifest_src)?;
    verify_release_package_file(&manifest, package_src, trusted_publisher_pks)?;

    let version_dir = updates_dir
        .join("staged")
        .join(sanitize_version_dir(&manifest.version));
    std::fs::create_dir_all(&version_dir)?;

    let target_pkg = version_dir.join(&manifest.file_name);
    let target_manifest = version_dir.join(CACHED_MANIFEST_FILE_NAME);

    // Copy package atomically via sibling `.part` so partial copies are never exposed.
    if package_src != target_pkg {
        lm_storage::check_disk_space_for_receive(
            &version_dir,
            manifest.file_size,
            lm_storage::DEFAULT_DISK_FREE_RESERVE_MB,
        )?;
        let tmp_pkg = part_path_for(&target_pkg);
        std::fs::copy(package_src, &tmp_pkg)?;
        // Re-verify copied file before atomic rename.
        if let Err(err) = verify_release_package_file(&manifest, &tmp_pkg, trusted_publisher_pks) {
            let _ = std::fs::remove_file(&tmp_pkg);
            return Err(err.into());
        }
        if let Err(err) = std::fs::rename(&tmp_pkg, &target_pkg) {
            let _ = std::fs::remove_file(&tmp_pkg);
            return Err(CoreError::Io(err));
        }
    }

    let manifest_json = serde_json::to_string_pretty(&manifest.to_json_model())?;
    atomic_write_file(&target_manifest, manifest_json.as_bytes())?;
    let legacy_manifest = version_dir.join(LEGACY_CACHED_MANIFEST_FILE_NAME);
    if legacy_manifest.is_file() {
        let _ = std::fs::remove_file(&legacy_manifest);
    }

    info!(
        version = %manifest.version,
        file = %target_pkg.display(),
        "verified and staged signed release package for LAN sharing"
    );

    Ok(VerifiedLocalRelease {
        manifest,
        package_path: target_pkg,
        manifest_path: target_manifest,
        imported_at_ms: now_unix_ms(),
    })
}

/// Persists a verified downloaded manifest alongside `package_path` atomically.
pub fn write_verified_manifest_alongside(
    package_path: &Path,
    manifest: &ReleaseManifest,
) -> Result<PathBuf, CoreError> {
    let parent = package_path
        .parent()
        .ok_or_else(|| CoreError::InvalidArgument("invalid download path".to_string()))?;
    std::fs::create_dir_all(parent)?;
    let manifest_path = parent.join(CACHED_MANIFEST_FILE_NAME);
    let json = serde_json::to_string_pretty(&manifest.to_json_model())?;
    atomic_write_file(&manifest_path, json.as_bytes())?;
    let legacy_manifest = parent.join(LEGACY_CACHED_MANIFEST_FILE_NAME);
    if legacy_manifest.is_file() {
        let _ = std::fs::remove_file(&legacy_manifest);
    }
    Ok(manifest_path)
}

/// Computes target download paths under `<updates_dir>/downloads/<version>/`.
pub fn download_paths_for_manifest(
    updates_dir: &Path,
    manifest: &ReleaseManifest,
) -> (PathBuf, PathBuf) {
    let dir = updates_dir
        .join("downloads")
        .join(sanitize_version_dir(&manifest.version));
    let final_path = dir.join(&manifest.file_name);
    let bitmap_path = dir.join(format!("{}.part.bitmap", manifest.file_name));
    (final_path, bitmap_path)
}

/// Scans `<updates_dir>/staged` and `<updates_dir>/downloads` at startup, re-verifying Ed25519 +
/// BLAKE3 on every cached release so tampered or untrusted files on disk are NEVER trusted or shared.
pub fn load_persisted_verified_releases_sync(
    updates_dir: &Path,
    current_version: &str,
    target_platform: &str,
    trusted_publisher_pks: &[PublicKeyBytes],
) -> (Option<VerifiedLocalRelease>, Option<VerifiedLocalRelease>) {
    let staged = scan_release_subdir(&updates_dir.join("staged"), trusted_publisher_pks);
    let downloads = scan_release_subdir(&updates_dir.join("downloads"), trusted_publisher_pks);

    // Best shareable release: highest verified version across staged & downloads.
    let mut best_shared: Option<VerifiedLocalRelease> = None;
    for rel in staged.iter().chain(downloads.iter()) {
        let take = match &best_shared {
            None => true,
            Some(prev) => {
                compare_versions(&rel.manifest.version, &prev.manifest.version)
                    .unwrap_or(std::cmp::Ordering::Less)
                    == std::cmp::Ordering::Greater
            }
        };
        if take {
            best_shared = Some(rel.clone());
        }
    }

    // Best ready-to-install release: strictly newer than current_version, compatible & matching platform.
    let mut best_ready: Option<VerifiedLocalRelease> = None;
    for rel in downloads.iter().chain(staged.iter()) {
        if !platform_matches(&rel.manifest.target_platform, target_platform) {
            continue;
        }
        if !is_version_newer(&rel.manifest.version, current_version).unwrap_or(false) {
            continue;
        }
        if !is_version_compatible(current_version, &rel.manifest.min_compatible_version)
            .unwrap_or(false)
        {
            continue;
        }
        let take = match &best_ready {
            None => true,
            Some(prev) => {
                compare_versions(&rel.manifest.version, &prev.manifest.version)
                    .unwrap_or(std::cmp::Ordering::Less)
                    == std::cmp::Ordering::Greater
            }
        };
        if take {
            best_ready = Some(rel.clone());
        }
    }

    (best_shared, best_ready)
}

fn scan_release_subdir(
    root: &Path,
    trusted_publisher_pks: &[PublicKeyBytes],
) -> Vec<VerifiedLocalRelease> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return out;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let primary_manifest = dir.join(CACHED_MANIFEST_FILE_NAME);
        let legacy_manifest = dir.join(LEGACY_CACHED_MANIFEST_FILE_NAME);
        let manifest_path = if primary_manifest.is_file() {
            primary_manifest
        } else if legacy_manifest.is_file() {
            legacy_manifest
        } else {
            continue;
        };
        let Ok(manifest) = load_manifest_file(&manifest_path) else {
            warn!(path = %manifest_path.display(), "ignoring unreadable cached release manifest");
            continue;
        };
        let package_path = dir.join(&manifest.file_name);
        if !package_path.is_file() {
            continue;
        }
        if let Err(err) =
            verify_release_package_file(&manifest, &package_path, trusted_publisher_pks)
        {
            warn!(
                version = %manifest.version,
                %err,
                "discarding cached release package that failed cryptographic verification"
            );
            continue;
        }
        out.push(VerifiedLocalRelease {
            manifest,
            package_path,
            manifest_path,
            imported_at_ms: now_unix_ms(),
        });
    }
    out
}

fn sanitize_version_dir(version: &str) -> String {
    version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn atomic_write_file(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_file_name(format!(
        "{}.{}.tmp",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("manifest"),
        ulid::Ulid::new()
    ));
    {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(CoreError::Io(err));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lm_crypto::ReleasePublisherKeypair;

    #[test]
    fn persisted_release_scanner_supports_rete_and_legacy_limes_manifest_names() {
        let base = if Path::new("D:\\").exists() {
            PathBuf::from("D:\\Cache\\limes\\test-tmp")
        } else {
            std::env::temp_dir()
        };
        let updates_dir = base.join(format!("update-manifest-names-{}", ulid::Ulid::new()));
        let _ = std::fs::remove_dir_all(&updates_dir);
        std::fs::create_dir_all(&updates_dir).unwrap();

        let publisher = ReleasePublisherKeypair::generate();
        let trusted = vec![publisher.public_key()];

        // 1. Legacy cached manifest (`manifest.limes-release.json`) must still be recognized.
        let legacy_dir = updates_dir.join("staged").join("0.2.0");
        std::fs::create_dir_all(&legacy_dir).unwrap();
        let legacy_pkg = legacy_dir.join("Rete_0.2.0_x64-setup.exe");
        std::fs::write(&legacy_pkg, b"LEGACY-PKG-V0.2.0").unwrap();
        let legacy_manifest = publisher
            .sign_release_file(
                &legacy_pkg,
                "0.2.0".to_string(),
                "0.1.0".to_string(),
                "windows-x86_64".to_string(),
                "legacy".to_string(),
                1_766_000_000_000,
            )
            .unwrap();
        std::fs::write(
            legacy_dir.join(LEGACY_CACHED_MANIFEST_FILE_NAME),
            serde_json::to_string_pretty(&legacy_manifest.to_json_model()).unwrap(),
        )
        .unwrap();

        let (shared, ready) = load_persisted_verified_releases_sync(
            &updates_dir,
            "0.1.5",
            "windows-x86_64",
            &trusted,
        );
        assert_eq!(
            shared.as_ref().map(|r| r.manifest.version.as_str()),
            Some("0.2.0")
        );
        assert_eq!(
            ready.as_ref().map(|r| r.manifest.version.as_str()),
            Some("0.2.0")
        );

        // 2. Staging a release writes `manifest.rete-release.json` and cleans up legacy filename.
        let src_dir = updates_dir.join("incoming");
        std::fs::create_dir_all(&src_dir).unwrap();
        let src_pkg = src_dir.join("Rete_0.2.0_x64-setup.exe");
        std::fs::write(&src_pkg, b"LEGACY-PKG-V0.2.0").unwrap();
        let src_manifest = src_dir.join("Rete_0.2.0_x64-setup.rete-release.json");
        std::fs::write(
            &src_manifest,
            serde_json::to_string_pretty(&legacy_manifest.to_json_model()).unwrap(),
        )
        .unwrap();

        let staged =
            stage_verified_release_sync(&updates_dir, &src_pkg, &src_manifest, &trusted).unwrap();
        assert_eq!(
            staged.manifest_path.file_name().and_then(|s| s.to_str()),
            Some(CACHED_MANIFEST_FILE_NAME)
        );
        assert!(legacy_dir.join(CACHED_MANIFEST_FILE_NAME).is_file());
        assert!(!legacy_dir.join(LEGACY_CACHED_MANIFEST_FILE_NAME).exists());

        let _ = std::fs::remove_dir_all(&updates_dir);
    }
}
