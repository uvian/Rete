//! Limes local persistence layer (`lm-storage`):
//! - SQLite WAL + `r2d2_sqlite` read pool + single-writer serialization (`tokio::task::spawn_blocking`)
//! - Automatic transactional Schema Migration engine (`migrations/0001_init.sql`)
//! - Zero-dependency CJK space-insertion FTS5 full-text search
//! - Calendar active-date queries & day-jump positioning
//! - Group & DM fine-grained read receipt tracking (`message_read_receipts`)
//! - Content-Addressed Storage (CAS) small media deduplication & LRU eviction
//! - Strict path sanitization, disk-free-space guard, and same-volume resumable `.part` transfers
//! - Encrypted `.limes-backup` snapshot export, cross-DB idempotent merge, Markdown/TXT export,
//!   `<DataDir>` & `recv_dir` migration, storage stats, and Argon2id App Lock persistence.

pub mod backup;
pub mod calendar;
pub mod cas;
pub mod config;
pub mod db;
pub mod disk;
pub mod error;
pub mod fts;
pub mod migration_ops;
pub mod migrations;
pub mod models;
pub mod part_transfer;
pub mod path_guard;
pub mod repo;

use std::path::{Path, PathBuf};

pub use backup::{
    BackupExportOptions, BackupExportReport, BackupMergeReport, ReadableExportFormat,
    restore_backup_full_sync,
};
pub use calendar::{
    civil_from_days, day_of_month_local, day_range_utc_ms, days_from_civil, days_in_month,
    format_timestamp_local, format_year_month_local, is_leap_year, month_range_utc_ms,
};
pub use cas::{CasEvictionReport, cas_object_path, validate_blake3_hex};
pub use config::{
    AppLockRecord, AppearanceConfig, AutoReplySettings, BootstrapConfig,
    DEFAULT_ANDROID_AUTO_ACCEPT_MAX_MB, DEFAULT_CAS_MAX_BYTES, DEFAULT_CAS_RETENTION_DAYS,
    DEFAULT_DESKTOP_AUTO_ACCEPT_MAX_MB, DataDirLayout, GeneralConfig, LimesConfig,
    MultiDeviceFileMode, MultiDeviceFileSettingsConfig, NetworkSettingsConfig, NotificationsConfig,
    OcrSettingsConfig, PrivacyConfig, ProfileConfig, ShareCabinetConfig, ShareSettingsConfig,
    ShareVisibility, ShortcutsConfig, StorageConfig, UpdateSettingsConfig, disable_app_lock,
    is_app_lock_enabled, reset_app_lock_with_recovery_code, setup_app_lock,
    verify_app_lock_password,
};
pub use db::DbHandle;
pub use disk::{
    DEFAULT_DISK_FREE_RESERVE_MB, available_disk_bytes, check_disk_space_against,
    check_disk_space_for_receive,
};
pub use error::StorageError;
pub use fts::{build_fts_query, extract_searchable_source, is_cjk_ideograph, prepare_fts_text};
pub use migration_ops::{
    CleanupReport, DataDirMigrationOptions, DataDirMigrationReport, MigrationProgress,
    RecvDirMigrationOptions, RecvDirMigrationReport, StorageStats, cleanup_pending_old_data_dir,
    migrate_data_dir, migrate_data_dir_with_options, migrate_recv_dir_sync,
    migrate_recv_dir_with_options, normalize_migration_path, preflight_data_dir_migration,
    rewrite_path_prefix, validate_non_overlapping_dirs,
};
pub use migrations::{
    LATEST_SCHEMA_VERSION, MIGRATIONS, pre_migration_backup_path, run_migrations,
    run_migrations_with_backup,
};
pub use models::{
    CasObjectRecord, ClipboardContentKind, ClipboardHistoryRecord, ConversationRecord,
    ConversationType, CustomStickerRecord, DeliveryOutboxRecord, DeviceKind, DeviceRecord,
    DraftRecord, FileTransferRecord, GroupMemberRecord, GroupReadMember, GroupReadStatus,
    GroupRecord, GroupRole, MediaKindFilter, MediaQuery, MediaTransferRow, MessageReactionRecord,
    MessageRecord, MessageSearchFilter, MessageStatus, MessageType, PeerRecord, QuickPhraseRecord,
    ReadReceiptRecord, SearchHit, SyncCursorRecord, TransferDirection, TransferState,
};
pub use part_transfer::{
    PartTransferWriter, expected_chunk_len, missing_chunk_count, part_path_for,
    verified_bytes_from_bitmap,
};
pub use path_guard::{
    allocate_unique_path, ensure_strictly_within_root, is_windows_reserved_name,
    resolve_safe_recv_path, sanitize_file_name, sanitize_rel_path, sanitize_sender_name,
};
pub use repo::{DEFAULT_CLIPBOARD_HISTORY_LIMIT, SHARE_CABINET_CONV_ID};

/// Default maximum number of pooled SQLite read connections.
pub const DEFAULT_READ_POOL_SIZE: u32 = 8;

/// Returns the crate identifier for smoke verification.
pub fn crate_name() -> &'static str {
    "lm-storage"
}

/// High-level async & sync facade over a Limes `<DataDir>` instance.
#[derive(Clone)]
pub struct Storage {
    layout: DataDirLayout,
    db: DbHandle,
}

impl Storage {
    /// Opens or initializes a Limes `<DataDir>` at `root`, creates subdirectories, configures
    /// SQLite WAL/FTS5 PRAGMAs, and applies pending schema migrations.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, StorageError> {
        Self::open_with_pool_size(root, DEFAULT_READ_POOL_SIZE)
    }

    /// Opens or initializes `<DataDir>` with an explicit `r2d2_sqlite` read pool size.
    pub fn open_with_pool_size(
        root: impl Into<PathBuf>,
        read_pool_size: u32,
    ) -> Result<Self, StorageError> {
        let layout = DataDirLayout::new(root);
        layout.ensure_dirs()?;
        let db = DbHandle::open(&layout.db_path(), read_pool_size)?;
        Ok(Self { layout, db })
    }

    pub fn layout(&self) -> &DataDirLayout {
        &self.layout
    }

    pub fn db(&self) -> &DbHandle {
        &self.db
    }

    pub fn load_config(&self) -> Result<LimesConfig, StorageError> {
        LimesConfig::load_or_default(&self.layout.config_path())
    }

    pub fn save_config(&self, config: &LimesConfig) -> Result<(), StorageError> {
        config.save_atomic(&self.layout.config_path())
    }

    // -----------------------------------------------------------------------
    // Peers (async)
    // -----------------------------------------------------------------------

    pub async fn upsert_peer(&self, peer: PeerRecord) -> Result<(), StorageError> {
        self.db
            .with_writer_async(move |conn| repo::upsert_peer(conn, &peer))
            .await
    }

    pub async fn get_peer(&self, user_id: String) -> Result<Option<PeerRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::get_peer(conn, &user_id))
            .await
    }

    pub async fn list_peers(&self, include_blocked: bool) -> Result<Vec<PeerRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::list_peers(conn, include_blocked))
            .await
    }

    pub async fn set_peer_blocked(
        &self,
        user_id: String,
        blocked: bool,
        updated_at: i64,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::set_peer_blocked(conn, &user_id, blocked, updated_at)
            })
            .await
    }

    pub async fn set_peer_remark(
        &self,
        user_id: String,
        remark: String,
        updated_at: i64,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::set_peer_remark(conn, &user_id, &remark, updated_at)
            })
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_peer_profile(
        &self,
        user_id: String,
        display_name: String,
        department: String,
        avatar_hash: Option<String>,
        status_text: String,
        offline_notice: String,
        profile_version: i64,
        updated_at: i64,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::update_peer_profile(
                    conn,
                    &user_id,
                    &display_name,
                    &department,
                    avatar_hash.as_deref(),
                    &status_text,
                    &offline_notice,
                    profile_version,
                    updated_at,
                )
            })
            .await
    }

    pub async fn search_peers(&self, query: String) -> Result<Vec<PeerRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::search_peers(conn, &query))
            .await
    }

    pub async fn list_blocked_peer_ids(&self) -> Result<Vec<String>, StorageError> {
        self.db.with_reader_async(repo::list_blocked_peer_ids).await
    }

    pub async fn remove_contact(
        &self,
        user_id: String,
        delete_chat_history: bool,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::remove_contact(conn, &user_id, delete_chat_history)
            })
            .await
    }

    // -----------------------------------------------------------------------
    // Devices (async)
    // -----------------------------------------------------------------------

    pub async fn upsert_device(&self, dev: DeviceRecord) -> Result<(), StorageError> {
        self.db
            .with_writer_async(move |conn| repo::upsert_device(conn, &dev))
            .await
    }

    pub async fn get_device(
        &self,
        device_id: String,
    ) -> Result<Option<DeviceRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::get_device(conn, &device_id))
            .await
    }

    pub async fn list_devices_for_user(
        &self,
        user_id: String,
    ) -> Result<Vec<DeviceRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::list_devices_for_user(conn, &user_id))
            .await
    }

    pub async fn revoke_device(&self, device_id: String) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::revoke_device(conn, &device_id))
            .await
    }

    pub async fn list_revoked_device_ids(&self) -> Result<Vec<String>, StorageError> {
        self.db
            .with_reader_async(repo::list_revoked_device_ids)
            .await
    }

    // -----------------------------------------------------------------------
    // Conversations (async)
    // -----------------------------------------------------------------------

    pub async fn upsert_conversation(&self, conv: ConversationRecord) -> Result<(), StorageError> {
        self.db
            .with_writer_async(move |conn| repo::upsert_conversation(conn, &conv))
            .await
    }

    pub async fn get_conversation(
        &self,
        conv_id: String,
    ) -> Result<Option<ConversationRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::get_conversation(conn, &conv_id))
            .await
    }

    pub async fn list_conversations(&self) -> Result<Vec<ConversationRecord>, StorageError> {
        self.db.with_reader_async(repo::list_conversations).await
    }

    pub async fn list_all_conversations(&self) -> Result<Vec<ConversationRecord>, StorageError> {
        self.db
            .with_reader_async(repo::list_all_conversations)
            .await
    }

    pub async fn set_conversation_hidden(
        &self,
        conv_id: String,
        hidden: bool,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::set_conversation_hidden(conn, &conv_id, hidden))
            .await
    }

    pub async fn set_conversation_pinned(
        &self,
        conv_id: String,
        pinned: bool,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::set_conversation_pinned(conn, &conv_id, pinned))
            .await
    }

    pub async fn set_conversation_muted(
        &self,
        conv_id: String,
        muted: bool,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::set_conversation_muted(conn, &conv_id, muted))
            .await
    }

    pub async fn increment_unread(
        &self,
        conv_id: String,
        delta: i64,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::increment_unread(conn, &conv_id, delta))
            .await
    }

    pub async fn clear_unread(&self, conv_id: String) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::clear_unread(conn, &conv_id))
            .await
    }

    pub async fn delete_conversation(&self, conv_id: String) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::delete_conversation(conn, &conv_id))
            .await
    }

    // -----------------------------------------------------------------------
    // Groups & Members (async)
    // -----------------------------------------------------------------------

    pub async fn upsert_group_with_members(
        &self,
        group: GroupRecord,
        members: Vec<GroupMemberRecord>,
    ) -> Result<(), StorageError> {
        self.db
            .with_writer_async(move |conn| repo::upsert_group_with_members(conn, &group, &members))
            .await
    }

    pub async fn upsert_group_with_members_monotonic(
        &self,
        group: GroupRecord,
        members: Vec<GroupMemberRecord>,
        conv_title: Option<String>,
        preserve_v2_profile: bool,
        allow_equal_version_ts: bool,
    ) -> Result<Option<GroupRecord>, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::upsert_group_with_members_monotonic(
                    conn,
                    &group,
                    &members,
                    conv_title.as_deref(),
                    preserve_v2_profile,
                    allow_equal_version_ts,
                )
            })
            .await
    }

    pub async fn get_group(&self, group_id: String) -> Result<Option<GroupRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::get_group(conn, &group_id))
            .await
    }

    pub async fn get_group_by_conv(
        &self,
        conv_id: String,
    ) -> Result<Option<GroupRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::get_group_by_conv(conn, &conv_id))
            .await
    }

    pub async fn list_groups(&self) -> Result<Vec<GroupRecord>, StorageError> {
        self.db.with_reader_async(repo::list_groups).await
    }

    pub async fn search_groups(
        &self,
        query: String,
        limit: usize,
    ) -> Result<Vec<(GroupRecord, String)>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::search_groups(conn, &query, limit))
            .await
    }

    pub async fn list_group_members(
        &self,
        group_id: String,
    ) -> Result<Vec<GroupMemberRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::list_group_members(conn, &group_id))
            .await
    }

    pub async fn list_all_group_members(&self) -> Result<Vec<GroupMemberRecord>, StorageError> {
        self.db
            .with_reader_async(repo::list_all_group_members)
            .await
    }

    pub async fn update_group_announcement(
        &self,
        group_id: String,
        announcement: String,
        announcement_at: i64,
        updated_at: i64,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::update_group_announcement(
                    conn,
                    &group_id,
                    &announcement,
                    announcement_at,
                    updated_at,
                )
            })
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_group_profile(
        &self,
        group_id: String,
        conv_id: String,
        title: String,
        description: String,
        avatar_hash: Option<String>,
        member_version: i64,
        updated_at: i64,
    ) -> Result<Option<GroupRecord>, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::update_group_profile(
                    conn,
                    &group_id,
                    &conv_id,
                    &title,
                    &description,
                    avatar_hash.as_deref(),
                    member_version,
                    updated_at,
                )
            })
            .await
    }

    // -----------------------------------------------------------------------
    // Messages, FTS5 Search, Calendar Jump & Read Receipts (async)
    // -----------------------------------------------------------------------

    pub async fn get_conversation_max_sort_ts(
        &self,
        conv_id: String,
    ) -> Result<Option<i64>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::get_conversation_max_sort_ts(conn, &conv_id))
            .await
    }

    pub async fn insert_message(
        &self,
        msg: MessageRecord,
        searchable_override: Option<String>,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::insert_message(conn, &msg, searchable_override.as_deref())
            })
            .await
    }

    pub async fn insert_message_monotonic(
        &self,
        msg: MessageRecord,
        searchable_override: Option<String>,
    ) -> Result<Option<i64>, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::insert_message_monotonic(conn, &msg, searchable_override.as_deref())
            })
            .await
    }

    pub async fn heal_placeholder_file_message(
        &self,
        msg_id: String,
        target_conv_id: String,
        sender_uid: String,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::heal_placeholder_file_message(conn, &msg_id, &target_conv_id, &sender_uid)
            })
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn heal_file_message_to_group(
        &self,
        msg_id: String,
        target_conv_id: String,
        sender_uid: String,
        sender_did: String,
        msg_type: MessageType,
        content: String,
        extra_json: Option<String>,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::heal_file_message_to_group(
                    conn,
                    &msg_id,
                    &target_conv_id,
                    &sender_uid,
                    &sender_did,
                    msg_type,
                    &content,
                    extra_json.as_deref(),
                )
            })
            .await
    }

    pub async fn insert_messages_batch(
        &self,
        messages: Vec<MessageRecord>,
    ) -> Result<usize, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::insert_messages_batch(conn, &messages))
            .await
    }

    pub async fn get_message(&self, msg_id: String) -> Result<Option<MessageRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::get_message(conn, &msg_id))
            .await
    }

    pub async fn get_messages_by_ids(
        &self,
        msg_ids: Vec<String>,
    ) -> Result<std::collections::HashMap<String, MessageRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::get_messages_by_ids(conn, &msg_ids))
            .await
    }

    pub async fn list_messages(
        &self,
        conv_id: String,
        before_ts: Option<i64>,
        limit: usize,
    ) -> Result<Vec<MessageRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::list_messages(conn, &conv_id, before_ts, limit))
            .await
    }

    pub async fn list_messages_since(
        &self,
        conv_id: String,
        since_ts: i64,
        limit: usize,
    ) -> Result<Vec<MessageRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::list_messages_since(conn, &conv_id, since_ts, limit)
            })
            .await
    }

    pub async fn list_all_messages_since(
        &self,
        since_ts: i64,
        limit: usize,
    ) -> Result<Vec<MessageRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::list_all_messages_since(conn, since_ts, limit))
            .await
    }

    pub async fn list_messages_in_range(
        &self,
        conv_id: String,
        start_ts_ms: i64,
        end_ts_ms_exclusive: i64,
    ) -> Result<Vec<MessageRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::list_messages_in_range(conn, &conv_id, start_ts_ms, end_ts_ms_exclusive)
            })
            .await
    }

    pub async fn list_messages_around(
        &self,
        conv_id: String,
        anchor_ts_ms: i64,
        before_limit: usize,
        after_limit: usize,
    ) -> Result<Vec<MessageRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::list_messages_around(conn, &conv_id, anchor_ts_ms, before_limit, after_limit)
            })
            .await
    }

    pub async fn update_message_status(
        &self,
        msg_id: String,
        status: MessageStatus,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::update_message_status(conn, &msg_id, status))
            .await
    }

    pub async fn update_message_extra_json(
        &self,
        msg_id: String,
        extra_json: Option<String>,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::update_message_extra_json(conn, &msg_id, extra_json.as_deref())
            })
            .await
    }

    pub async fn list_messages_with_extra_json(
        &self,
        conv_id: Option<String>,
        limit: usize,
    ) -> Result<Vec<MessageRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::list_messages_with_extra_json(conn, conv_id.as_deref(), limit)
            })
            .await
    }

    pub async fn recall_message(&self, msg_id: String) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::recall_message(conn, &msg_id))
            .await
    }

    pub async fn burn_message_atomic(
        &self,
        msg_id: String,
        burned_extra_json: String,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::burn_message_atomic(conn, &msg_id, &burned_extra_json)
            })
            .await
    }

    pub async fn list_burn_messages(
        &self,
        conv_id: Option<String>,
    ) -> Result<Vec<MessageRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::list_burn_messages(conn, conv_id.as_deref()))
            .await
    }

    pub async fn delete_message(&self, msg_id: String) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::delete_message(conn, &msg_id))
            .await
    }

    pub async fn clear_conversation_messages(
        &self,
        conv_id: String,
    ) -> Result<usize, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::clear_conversation_messages(conn, &conv_id))
            .await
    }

    pub async fn search_messages(
        &self,
        query: String,
        conv_id: Option<String>,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<SearchHit>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::search_messages(conn, &query, conv_id.as_deref(), limit, offset)
            })
            .await
    }

    pub async fn search_messages_filtered(
        &self,
        filter: MessageSearchFilter,
    ) -> Result<Vec<SearchHit>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::search_messages_filtered(conn, &filter))
            .await
    }

    pub async fn list_active_dates_in_month(
        &self,
        conv_id: String,
        year: i32,
        month: u32,
        tz_offset_minutes: i32,
    ) -> Result<Vec<u32>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::list_active_dates_in_month(conn, &conv_id, year, month, tz_offset_minutes)
            })
            .await
    }

    pub async fn list_active_dates_in_month_scope(
        &self,
        conv_id: Option<String>,
        year: i32,
        month: u32,
        tz_offset_minutes: i32,
    ) -> Result<Vec<u32>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::list_active_dates_in_month_scope(
                    conn,
                    conv_id.as_deref(),
                    year,
                    month,
                    tz_offset_minutes,
                )
            })
            .await
    }

    pub async fn find_first_message_in_range(
        &self,
        conv_id: String,
        day_start_ms: i64,
        day_end_ms_exclusive: i64,
    ) -> Result<Option<MessageRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::find_first_message_in_range(
                    conn,
                    &conv_id,
                    day_start_ms,
                    day_end_ms_exclusive,
                )
            })
            .await
    }

    pub async fn record_read_receipts(
        &self,
        msg_ids: Vec<String>,
        reader_uid: String,
        read_at: i64,
    ) -> Result<usize, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::record_read_receipts(conn, &msg_ids, &reader_uid, read_at)
            })
            .await
    }

    pub async fn list_read_receipts(
        &self,
        msg_id: String,
    ) -> Result<Vec<ReadReceiptRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::list_read_receipts(conn, &msg_id))
            .await
    }

    pub async fn list_read_receipts_since(
        &self,
        conv_id: Option<String>,
        since_ts: i64,
        limit: usize,
    ) -> Result<Vec<(String, ReadReceiptRecord)>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::list_read_receipts_since(conn, conv_id.as_deref(), since_ts, limit)
            })
            .await
    }

    pub async fn get_group_message_read_status(
        &self,
        group_id: String,
        msg_id: String,
        exclude_sender_uid: Option<String>,
    ) -> Result<GroupReadStatus, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::get_group_message_read_status(
                    conn,
                    &group_id,
                    &msg_id,
                    exclude_sender_uid.as_deref(),
                )
            })
            .await
    }

    pub async fn count_group_read_receipts_for_messages(
        &self,
        group_id: String,
        msg_ids: Vec<String>,
        exclude_uid: String,
    ) -> Result<std::collections::HashMap<String, u32>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::count_group_read_receipts_for_messages(
                    conn,
                    &group_id,
                    &msg_ids,
                    &exclude_uid,
                )
            })
            .await
    }

    // -----------------------------------------------------------------------
    // Message Reactions & Custom Stickers (Schema v2, async)
    // -----------------------------------------------------------------------

    pub async fn upsert_message_reaction(
        &self,
        rec: MessageReactionRecord,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::upsert_message_reaction(conn, &rec))
            .await
    }

    pub async fn has_active_reaction(
        &self,
        msg_id: String,
        user_id: String,
        emoji: String,
    ) -> Result<bool, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::has_active_reaction(conn, &msg_id, &user_id, &emoji)
            })
            .await
    }

    pub async fn list_reactions_for_messages(
        &self,
        msg_ids: Vec<String>,
    ) -> Result<Vec<MessageReactionRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::list_reactions_for_messages(conn, &msg_ids))
            .await
    }

    pub async fn list_reactions_since(
        &self,
        conv_id: Option<String>,
        since_ts: i64,
        limit: usize,
    ) -> Result<Vec<(String, MessageReactionRecord)>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::list_reactions_since(conn, conv_id.as_deref(), since_ts, limit)
            })
            .await
    }

    pub async fn upsert_custom_sticker(
        &self,
        sticker: CustomStickerRecord,
    ) -> Result<CustomStickerRecord, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::upsert_custom_sticker(conn, &sticker))
            .await
    }

    pub async fn get_custom_sticker(
        &self,
        sticker_id: String,
    ) -> Result<Option<CustomStickerRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::get_custom_sticker(conn, &sticker_id))
            .await
    }

    pub async fn list_custom_stickers(&self) -> Result<Vec<CustomStickerRecord>, StorageError> {
        self.db.with_reader_async(repo::list_custom_stickers).await
    }

    pub async fn delete_custom_sticker(&self, sticker_id: String) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::delete_custom_sticker(conn, &sticker_id))
            .await
    }

    pub async fn reorder_custom_stickers(
        &self,
        ordered_ids: Vec<String>,
    ) -> Result<(), StorageError> {
        self.db
            .with_writer_async(move |conn| repo::reorder_custom_stickers(conn, &ordered_ids))
            .await
    }

    // -----------------------------------------------------------------------
    // Workbench Clipboard History & Quick Phrases (Schema v2, async)
    // -----------------------------------------------------------------------

    pub async fn upsert_clipboard_entry(
        &self,
        rec: ClipboardHistoryRecord,
        max_entries: usize,
    ) -> Result<ClipboardHistoryRecord, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::upsert_clipboard_entry(conn, &rec, max_entries))
            .await
    }

    pub async fn get_clipboard_entry(
        &self,
        entry_id: String,
    ) -> Result<Option<ClipboardHistoryRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::get_clipboard_entry(conn, &entry_id))
            .await
    }

    pub async fn list_clipboard_history(
        &self,
        query: Option<String>,
        kind: Option<ClipboardContentKind>,
        limit: usize,
    ) -> Result<Vec<ClipboardHistoryRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::list_clipboard_history(conn, query.as_deref(), kind, limit)
            })
            .await
    }

    pub async fn set_clipboard_pinned(
        &self,
        entry_id: String,
        pinned: bool,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::set_clipboard_pinned(conn, &entry_id, pinned))
            .await
    }

    pub async fn delete_clipboard_entry(&self, entry_id: String) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::delete_clipboard_entry(conn, &entry_id))
            .await
    }

    pub async fn clear_clipboard_history(&self, keep_pinned: bool) -> Result<usize, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::clear_clipboard_history(conn, keep_pinned))
            .await
    }

    pub async fn upsert_quick_phrase(
        &self,
        rec: QuickPhraseRecord,
    ) -> Result<QuickPhraseRecord, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::upsert_quick_phrase(conn, &rec))
            .await
    }

    pub async fn get_quick_phrase(
        &self,
        phrase_id: String,
    ) -> Result<Option<QuickPhraseRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::get_quick_phrase(conn, &phrase_id))
            .await
    }

    pub async fn list_quick_phrases(
        &self,
        category: Option<String>,
        query: Option<String>,
    ) -> Result<Vec<QuickPhraseRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::list_quick_phrases(conn, category.as_deref(), query.as_deref())
            })
            .await
    }

    pub async fn list_quick_phrase_categories(&self) -> Result<Vec<String>, StorageError> {
        self.db
            .with_reader_async(repo::list_quick_phrase_categories)
            .await
    }

    pub async fn increment_quick_phrase_use(
        &self,
        phrase_id: String,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::increment_quick_phrase_use(conn, &phrase_id, now_ms)
            })
            .await
    }

    pub async fn delete_quick_phrase(&self, phrase_id: String) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::delete_quick_phrase(conn, &phrase_id))
            .await
    }

    // -----------------------------------------------------------------------
    // File Transfers, Drafts, Outbox, Sync Cursors (async)
    // -----------------------------------------------------------------------

    pub async fn upsert_file_transfer(&self, ft: FileTransferRecord) -> Result<(), StorageError> {
        self.db
            .with_writer_async(move |conn| repo::upsert_file_transfer(conn, &ft))
            .await
    }

    pub async fn insert_file_transfer_if_absent(
        &self,
        ft: FileTransferRecord,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::insert_file_transfer_if_absent(conn, &ft))
            .await
    }

    pub async fn get_file_transfer(
        &self,
        transfer_id: String,
    ) -> Result<Option<FileTransferRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::get_file_transfer(conn, &transfer_id))
            .await
    }

    pub async fn list_file_transfers_for_message(
        &self,
        msg_id: String,
    ) -> Result<Vec<FileTransferRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::list_file_transfers_for_message(conn, &msg_id))
            .await
    }

    pub async fn list_file_transfers_for_conversation(
        &self,
        conv_id: String,
    ) -> Result<Vec<FileTransferRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::list_file_transfers_for_conversation(conn, &conv_id)
            })
            .await
    }

    pub async fn list_protected_outgoing_paths(
        &self,
        cutoff_ms: i64,
    ) -> Result<Vec<String>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::list_protected_outgoing_paths(conn, cutoff_ms))
            .await
    }

    pub async fn list_file_transfers_by_state(
        &self,
        states: Vec<TransferState>,
    ) -> Result<Vec<FileTransferRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::list_file_transfers_by_state(conn, &states))
            .await
    }

    pub async fn list_all_file_transfers_with_conv(
        &self,
    ) -> Result<Vec<(FileTransferRecord, Option<String>)>, StorageError> {
        self.db
            .with_reader_async(repo::list_all_file_transfers_with_conv)
            .await
    }

    /// Removes a single ended (`done`, `failed`, `canceled`) transfer record from SQLite.
    /// Never removes any local file on disk.
    pub async fn delete_ended_file_transfer(
        &self,
        transfer_id: String,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::delete_ended_file_transfer(conn, &transfer_id))
            .await
    }

    /// Bulk-removes ended transfer records matching `states` from SQLite while skipping active
    /// transfers. Never removes any local file on disk.
    pub async fn clear_ended_file_transfers(
        &self,
        states: Vec<TransferState>,
    ) -> Result<usize, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::clear_ended_file_transfers(conn, &states))
            .await
    }

    pub async fn list_conversation_transfers(
        &self,
        conv_id: String,
        limit: usize,
    ) -> Result<Vec<(FileTransferRecord, i64, String)>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::list_conversation_transfers(conn, &conv_id, limit))
            .await
    }

    pub async fn search_file_transfers(
        &self,
        query: String,
        conv_id: Option<String>,
        limit: usize,
    ) -> Result<Vec<(FileTransferRecord, String, i64)>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::search_file_transfers(conn, &query, conv_id.as_deref(), limit)
            })
            .await
    }

    pub async fn query_media_transfers(
        &self,
        filter: MediaQuery,
    ) -> Result<Vec<MediaTransferRow>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::query_media_transfers(conn, &filter))
            .await
    }

    pub async fn list_media_senders(
        &self,
        conv_id: Option<String>,
    ) -> Result<Vec<String>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::list_media_senders(conn, conv_id.as_deref()))
            .await
    }

    pub async fn update_transfer_progress(
        &self,
        transfer_id: String,
        chunk_bitmap: Vec<u8>,
        transferred: u64,
        state: TransferState,
        updated_at: i64,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::update_transfer_progress(
                    conn,
                    &transfer_id,
                    &chunk_bitmap,
                    transferred,
                    state,
                    updated_at,
                )
            })
            .await
    }

    pub async fn update_transfer_state(
        &self,
        transfer_id: String,
        state: TransferState,
        local_path: Option<String>,
        updated_at: i64,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::update_transfer_state(
                    conn,
                    &transfer_id,
                    state,
                    local_path.as_deref(),
                    updated_at,
                )
            })
            .await
    }

    pub async fn mark_transfer_has_remote_copy(
        &self,
        transfer_id: String,
        updated_at: i64,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::mark_transfer_has_remote_copy(conn, &transfer_id, updated_at)
            })
            .await
    }

    pub async fn find_verified_instant_match(
        &self,
        blake3_hash: String,
        expected_size: u64,
    ) -> Result<Option<FileTransferRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::find_verified_instant_match(conn, &blake3_hash, expected_size)
            })
            .await
    }

    pub async fn find_resumable_transfer(
        &self,
        blake3_hash: String,
        total_size: u64,
        chunk_size: u32,
    ) -> Result<Option<FileTransferRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::find_resumable_transfer(conn, &blake3_hash, total_size, chunk_size)
            })
            .await
    }

    pub async fn save_draft(&self, draft: DraftRecord) -> Result<(), StorageError> {
        self.db
            .with_writer_async(move |conn| repo::save_draft(conn, &draft))
            .await
    }

    pub async fn get_draft(&self, conv_id: String) -> Result<Option<DraftRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::get_draft(conn, &conv_id))
            .await
    }

    pub async fn list_all_drafts(&self) -> Result<Vec<DraftRecord>, StorageError> {
        self.db.with_reader_async(repo::list_all_drafts).await
    }

    pub async fn delete_draft(&self, conv_id: String) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::delete_draft(conn, &conv_id))
            .await
    }

    pub async fn enqueue_outbox(&self, entry: DeliveryOutboxRecord) -> Result<(), StorageError> {
        self.db
            .with_writer_async(move |conn| repo::enqueue_outbox(conn, &entry))
            .await
    }

    pub async fn list_due_outbox(
        &self,
        target_user_id: Option<String>,
        now_ms: i64,
        limit: usize,
    ) -> Result<Vec<DeliveryOutboxRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| {
                repo::list_due_outbox(conn, target_user_id.as_deref(), now_ms, limit)
            })
            .await
    }

    pub async fn mark_outbox_attempt(
        &self,
        msg_id: String,
        target_user_id: String,
        next_retry_at: i64,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::mark_outbox_attempt(conn, &msg_id, &target_user_id, next_retry_at)
            })
            .await
    }

    pub async fn remove_outbox_entry(
        &self,
        msg_id: String,
        target_user_id: String,
    ) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| {
                repo::remove_outbox_entry(conn, &msg_id, &target_user_id)
            })
            .await
    }

    pub async fn get_sync_cursor(
        &self,
        scope_id: String,
    ) -> Result<Option<SyncCursorRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::get_sync_cursor(conn, &scope_id))
            .await
    }

    pub async fn upsert_sync_cursor(&self, cursor: SyncCursorRecord) -> Result<(), StorageError> {
        self.db
            .with_writer_async(move |conn| repo::upsert_sync_cursor(conn, &cursor))
            .await
    }

    // -----------------------------------------------------------------------
    // CAS Media Cache (async)
    // -----------------------------------------------------------------------

    pub async fn put_cas_object(
        &self,
        data: Vec<u8>,
        mime_type: String,
        is_pinned: bool,
        now_ms: i64,
    ) -> Result<(CasObjectRecord, PathBuf), StorageError> {
        let db = self.db.clone();
        let cas_root = self.layout.cas_dir();
        tokio::task::spawn_blocking(move || {
            cas::put_cas_object_sync(&db, &cas_root, &data, &mime_type, is_pinned, now_ms)
        })
        .await
        .map_err(|e| StorageError::TaskJoin(e.to_string()))?
    }

    pub async fn get_cas_object(
        &self,
        hash: String,
        now_ms: i64,
    ) -> Result<Option<(PathBuf, Vec<u8>)>, StorageError> {
        let db = self.db.clone();
        let cas_root = self.layout.cas_dir();
        tokio::task::spawn_blocking(move || cas::get_cas_object_sync(&db, &cas_root, &hash, now_ms))
            .await
            .map_err(|e| StorageError::TaskJoin(e.to_string()))?
    }

    pub async fn get_cas_object_meta(
        &self,
        hash: String,
    ) -> Result<Option<CasObjectRecord>, StorageError> {
        self.db
            .with_reader_async(move |conn| repo::get_cas_object_meta(conn, &hash))
            .await
    }

    pub async fn set_cas_pinned(&self, hash: String, pinned: bool) -> Result<bool, StorageError> {
        self.db
            .with_writer_async(move |conn| repo::set_cas_object_pinned(conn, &hash, pinned))
            .await
    }

    pub async fn evict_cas_lru(
        &self,
        max_bytes: u64,
        retention_days: u32,
        now_ms: i64,
    ) -> Result<CasEvictionReport, StorageError> {
        let db = self.db.clone();
        let cas_root = self.layout.cas_dir();
        tokio::task::spawn_blocking(move || {
            cas::evict_cas_lru_sync(&db, &cas_root, max_bytes, retention_days, now_ms)
        })
        .await
        .map_err(|e| StorageError::TaskJoin(e.to_string()))?
    }

    pub async fn clear_unpinned_cas(&self) -> Result<CasEvictionReport, StorageError> {
        let db = self.db.clone();
        let cas_root = self.layout.cas_dir();
        tokio::task::spawn_blocking(move || cas::clear_unpinned_cas_sync(&db, &cas_root))
            .await
            .map_err(|e| StorageError::TaskJoin(e.to_string()))?
    }

    // -----------------------------------------------------------------------
    // Backup, Merge, Readable Export, Stats & Maintenance (async)
    // -----------------------------------------------------------------------

    pub async fn export_backup(
        &self,
        output_path: PathBuf,
        options: BackupExportOptions,
    ) -> Result<BackupExportReport, StorageError> {
        let layout = self.layout.clone();
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            backup::export_backup_sync(&layout, &db, &output_path, &options)
        })
        .await
        .map_err(|e| StorageError::TaskJoin(e.to_string()))?
    }

    pub async fn merge_backup(
        &self,
        backup_path: PathBuf,
        passphrase: Option<String>,
    ) -> Result<BackupMergeReport, StorageError> {
        let layout = self.layout.clone();
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            backup::merge_backup_sync(&layout, &db, &backup_path, passphrase.as_deref())
        })
        .await
        .map_err(|e| StorageError::TaskJoin(e.to_string()))?
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn export_conversation_readable(
        &self,
        conv_id: String,
        start_ms: i64,
        end_ms_exclusive: i64,
        tz_offset_minutes: i32,
        format: ReadableExportFormat,
        output_path: PathBuf,
    ) -> Result<usize, StorageError> {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            backup::export_conversation_readable_sync(
                &db,
                &conv_id,
                start_ms,
                end_ms_exclusive,
                tz_offset_minutes,
                format,
                &output_path,
            )
        })
        .await
        .map_err(|e| StorageError::TaskJoin(e.to_string()))?
    }

    pub async fn compute_storage_stats(
        &self,
        custom_recv_dir: Option<PathBuf>,
    ) -> Result<StorageStats, StorageError> {
        let layout = self.layout.clone();
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            migration_ops::compute_storage_stats_sync(&layout, &db, custom_recv_dir.as_deref())
        })
        .await
        .map_err(|e| StorageError::TaskJoin(e.to_string()))?
    }

    pub async fn cleanup_old_logs(
        &self,
        keep_newest: usize,
    ) -> Result<CleanupReport, StorageError> {
        let logs_dir = self.layout.logs_dir();
        tokio::task::spawn_blocking(move || {
            migration_ops::cleanup_old_logs_sync(&logs_dir, keep_newest)
        })
        .await
        .map_err(|e| StorageError::TaskJoin(e.to_string()))?
    }

    pub async fn checkpoint_wal_truncate(&self) -> Result<(), StorageError> {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || db.checkpoint_wal_truncate())
            .await
            .map_err(|e| StorageError::TaskJoin(e.to_string()))?
    }

    pub async fn vacuum(&self) -> Result<(), StorageError> {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || db.vacuum())
            .await
            .map_err(|e| StorageError::TaskJoin(e.to_string()))?
    }

    pub fn migrate_recv_dir<F>(
        &self,
        new_recv_dir: &Path,
        move_existing_files: bool,
        disk_free_reserve_mb: u64,
        on_progress: F,
    ) -> Result<RecvDirMigrationReport, StorageError>
    where
        F: FnMut(MigrationProgress),
    {
        self.migrate_recv_dir_with_options(
            new_recv_dir,
            RecvDirMigrationOptions {
                move_existing_files,
                delete_source_files: false,
            },
            disk_free_reserve_mb,
            on_progress,
        )
    }

    pub fn migrate_recv_dir_with_options<F>(
        &self,
        new_recv_dir: &Path,
        options: RecvDirMigrationOptions,
        disk_free_reserve_mb: u64,
        on_progress: F,
    ) -> Result<RecvDirMigrationReport, StorageError>
    where
        F: FnMut(MigrationProgress),
    {
        migration_ops::migrate_recv_dir_with_options(
            &self.layout,
            &self.db,
            new_recv_dir,
            options,
            disk_free_reserve_mb,
            on_progress,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke() {
        assert_eq!(crate_name(), "lm-storage");
    }
}
