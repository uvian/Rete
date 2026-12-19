//! Limes headless core engine (`lm-core`, Session 5):
//! Orchestrates `lm-crypto`, `lm-storage`, and `lm-net` into a single unified async API +
//! `CoreEvent` broadcast bus for Desktop UI, Android FFI, and `cli-node`.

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
    AckEntry, AckNoticeExtra, JielongEntry, MAX_STICKER_BYTES, PollCardExtra, PollMode,
    PollOptionItem, PollVoteEntry, StickerExtra,
};
pub use update::{UpdateDownloadPhase, UpdateStatusSnapshot, VerifiedLocalRelease};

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
