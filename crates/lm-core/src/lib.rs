//! Limes headless core engine (`lm-core`, Session 5):
//! Orchestrates `lm-crypto`, `lm-storage`, and `lm-net` into a single unified async API +
//! `CoreEvent` broadcast bus for Desktop UI, Android FFI, and `cli-node`.

pub mod burn;
pub mod clock;
pub mod config;
pub mod engine;
pub mod error;
pub mod events;
pub mod handlers;
pub mod identity;
pub mod raffle;
pub mod share;
pub mod state;
pub mod update;
pub mod web_share;

pub use burn::{
    BURN_DESTROYED_PLACEHOLDER, BURN_EXTRA_KEY, BURN_IMAGE_PLACEHOLDER, BURN_PEER_UNSUPPORTED_ERR,
    BURN_TEXT_PLACEHOLDER, BURN_TTL_MAX_SECS, BURN_TTL_MIN_SECS, BurnExtra,
    MAX_BURN_IMAGE_INPUT_BYTES, MAX_BURN_IMAGE_WIRE_BYTES, burn_preview_text,
    detect_burn_image_mime, is_burn_eligible_conv_id, resolve_safe_burn_media_path,
    validate_burn_ttl,
};
pub use clock::{
    CALIBRATION_COOLDOWN_MS, CLOCK_PROBE_SAMPLES, CLOCK_PROBE_TIMEOUT_MS,
    CONFLICT_SPREAD_THRESHOLD_MS, ClockConsensusReport, ClockConsensusStatus, ClockPeerInput,
    ClockProbeReport, ClockSample, EXTRA_CONFIRM_OFFSET_MS, LAN_CALIBRATED_TTL_MS,
    LocalClockAuthority, MAX_ACCEPTABLE_RTT_MS, PeerClockMeasurement, STRATUM_EXTERNAL_NTP,
    STRATUM_LAN_CALIBRATED, STRATUM_LOCAL_CMOS, STRATUM_MANUAL_REFERENCE, STRATUM_MOBILE_NETWORK,
    SYNCED_DEADZONE_MS, aggregate_peer_samples, compute_ntp_sample, evaluate_clock_consensus,
    stratum_for_source,
};
pub use config::{AutoReplyConfig, CoreConfig, FileTransferPolicyConfig};
pub use engine::{LimesCore, TransferCleanupScope};
pub use error::CoreError;
pub use events::{
    AppLockResetResult, AppLockStatus, BroadcastRecipientOutcome, BroadcastReport, BroadcastStatus,
    CoreEvent, FolderSendReport, QueuedTransferInfo, SendMessageReport, SyncReport,
};
pub use identity::{
    CoreIdentity, SELF_CONV_ID, dm_conv_id, group_conv_id, hex_to_id, id_to_hex, short_id_hex,
};
pub use lm_storage::{MultiDeviceFileMode, MultiDeviceFileSettingsConfig};
pub use raffle::{
    BlindBoxDrawEntry, BlindBoxRevealMode, BlindBoxVerification, RaffleCardExtra, RaffleCardMode,
    RaffleSignupParticipant, RaffleSubMode, SignupRaffleOutcome, compute_blind_box_commit,
    compute_blind_box_deck, compute_signup_outcome, compute_signup_seed,
    deterministic_shuffle_indices, next_unclaimed_blind_box_slot, sanitize_blind_box_pool,
    verify_blind_box,
};
pub use share::{
    LocalShareCabinetSnapshot, PasscodeUpdate, RemoteShareCabinetInfo, ShareBatchPullItemResult,
    SharePullStartResult, UpsertShareCabinetInput, hash_share_passcode, humanize_share_error,
    verify_share_passcode,
};
pub use state::{
    AckEntry, AckNoticeExtra, GROUP_FILE_EXTRA_KEY, GroupFileEntryMeta, GroupFileExtra,
    JielongEntry, MAX_GROUP_FILE_ENTRIES, MAX_MENTIONS, MAX_STICKER_BYTES, MENTIONS_EXTRA_KEY,
    MentionsExtra, PollCardExtra, PollMode, PollOptionItem, PollVoteEntry, StickerExtra,
    is_image_file_name,
};
pub use update::{UpdateDownloadPhase, UpdateStatusSnapshot, VerifiedLocalRelease};
pub use web_share::{SharedWebText, WebShareTextDirection};

/// Returns the wire protocol version compiled into `lm-core`.
pub fn protocol_version() -> u16 {
    lm_proto::PROTO_VERSION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke() {
        assert_eq!(protocol_version(), 1);
    }
}
