//! Comprehensive integration test suite for `lm-storage` (Session 2 acceptance gates).

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::Instant;

use lm_crypto::hash_reader_chunked;
use lm_proto::{bitmap_has_chunk, chunk_count};
use lm_storage::{
    BackupExportOptions, BootstrapConfig, ConversationRecord, ConversationType,
    DataDirMigrationOptions, DeliveryOutboxRecord, DeviceKind, DeviceRecord, DraftRecord,
    FileTransferRecord, GroupMemberRecord, GroupRecord, GroupRole, LATEST_SCHEMA_VERSION,
    MessageRecord, MessageStatus, MessageType, PartTransferWriter, PeerRecord,
    ReadableExportFormat, RecvDirMigrationOptions, Storage, StorageError, SyncCursorRecord,
    TransferDirection, TransferState, check_disk_space_against, cleanup_pending_old_data_dir,
    day_range_utc_ms, disable_app_lock, is_app_lock_enabled, migrate_data_dir,
    migrate_data_dir_with_options, normalize_migration_path, part_path_for,
    preflight_data_dir_migration, reset_app_lock_with_recovery_code, resolve_safe_recv_path,
    restore_backup_full_sync, rewrite_path_prefix, sanitize_file_name, sanitize_rel_path,
    setup_app_lock, validate_non_overlapping_dirs, verify_app_lock_password,
};

/// RAII temporary test directory placed under `D:\LimesData\test-tmp` on Windows (when `D:\` exists)
/// to honor the repository's D-drive disk discipline, falling back to `std::env::temp_dir()`.
struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(label: &str) -> Self {
        let base = if cfg!(windows) && Path::new("D:\\").exists() {
            PathBuf::from("D:\\LimesData\\test-tmp")
        } else {
            std::env::temp_dir().join("limes-test-tmp")
        };
        let path = base.join(format!("{label}-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&path).expect("create test temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn make_peer(uid: &str, name: &str, dept: &str, is_self: bool) -> PeerRecord {
    PeerRecord {
        user_id: uid.to_string(),
        display_name: name.to_string(),
        department: dept.to_string(),
        avatar_hash: None,
        remark: String::new(),
        status_text: "在岗办公".to_string(),
        offline_notice: "外出踏勘，有急事请电话联系".to_string(),
        profile_version: 1,
        is_blocked: false,
        is_self,
        updated_at: 1_700_000_000_000,
    }
}

fn make_conv(conv_id: &str, conv_type: ConversationType, title: &str) -> ConversationRecord {
    ConversationRecord {
        conv_id: conv_id.to_string(),
        conv_type,
        title: title.to_string(),
        is_pinned: false,
        is_muted: false,
        unread_count: 0,
        last_msg_id: None,
        last_msg_at: 0,
        is_hidden: false,
    }
}

fn make_text_msg(
    msg_id: &str,
    conv_id: &str,
    sender_uid: &str,
    content: &str,
    created_at: i64,
) -> MessageRecord {
    MessageRecord {
        msg_id: msg_id.to_string(),
        conv_id: conv_id.to_string(),
        sender_uid: sender_uid.to_string(),
        sender_did: format!("dev-{sender_uid}"),
        msg_type: MessageType::Text,
        content: content.to_string(),
        reply_to_id: None,
        status: MessageStatus::Delivered,
        created_at,
        sort_ts: created_at,
        extra_json: None,
    }
}

#[tokio::test]
async fn wal_pragmas_migrations_and_core_crud() {
    let tmp = TestDir::new("crud");
    let storage = Storage::open(tmp.path()).expect("open storage");

    // Verify WAL mode, foreign_keys, and schema_migrations version.
    let (journal_mode, foreign_keys, schema_ver) = storage
        .db()
        .with_reader(|conn| {
            let jm: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
            let fk: i64 = conn.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?;
            let ver: i64 =
                conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                    r.get(0)
                })?;
            Ok((jm, fk, ver))
        })
        .expect("query pragmas");
    assert_eq!(journal_mode.to_lowercase(), "wal");
    assert_eq!(foreign_keys, 1);
    assert_eq!(schema_ver, LATEST_SCHEMA_VERSION);

    // Peers + profile updates + block/remark.
    let peer = make_peer("u_zhang", "张三", "规划一所", false);
    storage.upsert_peer(peer).await.expect("upsert peer");
    assert!(
        storage
            .set_peer_remark("u_zhang".into(), "张工".into(), 1_700_000_001_000)
            .await
            .expect("set remark")
    );
    assert!(
        storage
            .update_peer_profile(
                "u_zhang".into(),
                "张三".into(),
                "总体规划所".into(),
                Some("aa".repeat(32)),
                "评审会进行中".into(),
                "下午三点后回复".into(),
                2,
                1_700_000_002_000,
            )
            .await
            .expect("update profile")
    );
    let fetched = storage
        .get_peer("u_zhang".into())
        .await
        .expect("get peer")
        .expect("peer exists");
    assert_eq!(fetched.remark, "张工");
    assert_eq!(fetched.status_text, "评审会进行中");
    assert_eq!(fetched.offline_notice, "下午三点后回复");
    assert_eq!(fetched.profile_version, 2);

    assert!(
        storage
            .set_peer_blocked("u_zhang".into(), true, 1_700_000_003_000)
            .await
            .expect("block peer")
    );
    assert_eq!(storage.list_peers(false).await.expect("unblocked").len(), 0);
    assert_eq!(storage.list_peers(true).await.expect("all peers").len(), 1);
    assert_eq!(
        storage
            .search_peers("张工".into())
            .await
            .expect("search")
            .len(),
        1
    );

    // Devices + revocation.
    let dev = DeviceRecord {
        device_id: "d_zhang_pc".into(),
        user_id: "u_zhang".into(),
        device_name: "张工台式机".into(),
        device_type: DeviceKind::Desktop,
        pub_key: vec![1u8; 32],
        dh_pub_key: vec![2u8; 32],
        cert_sig: vec![3u8; 64],
        issued_at: 1_700_000_000_000,
        is_revoked: false,
        last_seen_at: 1_700_000_005_000,
    };
    storage.upsert_device(dev).await.expect("upsert device");
    assert!(
        storage
            .revoke_device("d_zhang_pc".into())
            .await
            .expect("revoke device")
    );
    let dev_after = storage
        .get_device("d_zhang_pc".into())
        .await
        .expect("get dev")
        .expect("dev exists");
    assert!(dev_after.is_revoked);

    // Conversations ordering (pinned first, then last_msg_at DESC).
    storage
        .upsert_conversation(make_conv("dm:u_zhang", ConversationType::Dm, "张三"))
        .await
        .expect("conv1");
    storage
        .upsert_conversation(make_conv("self", ConversationType::SelfChat, "我的设备"))
        .await
        .expect("conv2");
    storage
        .set_conversation_pinned("self".into(), true)
        .await
        .expect("pin self");
    storage
        .increment_unread("dm:u_zhang".into(), 3)
        .await
        .expect("inc unread");

    let convs = storage.list_conversations().await.expect("list convs");
    assert_eq!(convs[0].conv_id, "self");
    assert_eq!(convs[1].conv_id, "dm:u_zhang");
    assert_eq!(convs[1].unread_count, 3);

    // Drafts, Outbox, and Sync Cursors.
    storage
        .save_draft(DraftRecord {
            conv_id: "dm:u_zhang".into(),
            content: "未发送的控规修改意见".into(),
            reply_to_id: None,
            updated_at: 1_700_000_010_000,
        })
        .await
        .expect("save draft");
    assert_eq!(
        storage
            .get_draft("dm:u_zhang".into())
            .await
            .expect("get draft")
            .expect("draft")
            .content,
        "未发送的控规修改意见"
    );
    storage
        .save_draft(DraftRecord {
            conv_id: "dm:u_empty".into(),
            content: String::new(),
            reply_to_id: None,
            updated_at: 1_700_000_011_000,
        })
        .await
        .expect("save empty draft auto-deletes");
    storage
        .save_draft(DraftRecord {
            conv_id: "self".into(),
            content: String::new(),
            reply_to_id: Some("01JTESTMSG0000000000000001".into()),
            updated_at: 1_700_000_012_000,
        })
        .await
        .expect("save reply-only draft");
    let all_drafts = storage.list_all_drafts().await.expect("list all drafts");
    assert_eq!(all_drafts.len(), 2);
    assert_eq!(all_drafts[0].conv_id, "self");
    assert_eq!(all_drafts[1].conv_id, "dm:u_zhang");
    storage
        .delete_draft("self".into())
        .await
        .expect("delete self draft");
    let remaining_drafts = storage
        .list_all_drafts()
        .await
        .expect("list remaining drafts");
    assert_eq!(remaining_drafts.len(), 1);
    assert_eq!(remaining_drafts[0].conv_id, "dm:u_zhang");

    let m1 = make_text_msg(
        "01JTESTMSG0000000000000001",
        "dm:u_zhang",
        "u_me",
        "测试",
        1_700_000_020_000,
    );
    assert!(storage.insert_message(m1, None).await.expect("insert msg"));

    storage
        .enqueue_outbox(DeliveryOutboxRecord {
            msg_id: "01JTESTMSG0000000000000001".into(),
            target_user_id: "u_zhang".into(),
            attempts: 0,
            next_retry_at: 1_700_000_025_000,
            created_at: 1_700_000_020_000,
        })
        .await
        .expect("enqueue outbox");
    let due = storage
        .list_due_outbox(Some("u_zhang".into()), 1_700_000_030_000, 10)
        .await
        .expect("due outbox");
    assert_eq!(due.len(), 1);
    storage
        .mark_outbox_attempt(
            "01JTESTMSG0000000000000001".into(),
            "u_zhang".into(),
            1_700_000_060_000,
        )
        .await
        .expect("mark attempt");
    storage
        .remove_outbox_entry("01JTESTMSG0000000000000001".into(), "u_zhang".into())
        .await
        .expect("remove outbox");
    assert!(
        storage
            .list_due_outbox(None, 1_800_000_000_000, 10)
            .await
            .expect("empty outbox")
            .is_empty()
    );

    storage
        .upsert_sync_cursor(SyncCursorRecord {
            scope_id: "self:d_me".into(),
            last_msg_ts: 1_700_000_050_000,
            updated_at: 1_700_000_050_000,
        })
        .await
        .expect("sync cursor");
    assert_eq!(
        storage
            .get_sync_cursor("self:d_me".into())
            .await
            .expect("get cursor")
            .expect("cursor")
            .last_msg_ts,
        1_700_000_050_000
    );

    // Reopening existing DB must be idempotent.
    drop(storage);
    let reopened = Storage::open(tmp.path()).expect("reopen storage");
    assert_eq!(
        reopened
            .list_conversations()
            .await
            .expect("reopen convs")
            .len(),
        2
    );
}

#[tokio::test]
async fn fts5_1000_bilingual_messages_and_calendar_date_jump() {
    let tmp = TestDir::new("fts-calendar");
    let storage = Storage::open(tmp.path()).expect("open storage");

    storage
        .upsert_conversation(make_conv("dm:u_li", ConversationType::Dm, "李四"))
        .await
        .expect("conv");

    // Base timestamps in UTC+8 (+480 min) across several dates in December 2026:
    // Dec 4 23:55 UTC+8, Dec 5 00:05 UTC+8, Dec 18 09:00..11:00 UTC+8, Dec 25 14:30 UTC+8.
    let (dec4_start, dec4_end) = day_range_utc_ms(2026, 12, 4, 480).expect("dec4");
    let (dec5_start, _) = day_range_utc_ms(2026, 12, 5, 480).expect("dec5");
    let (dec18_start, dec18_end) = day_range_utc_ms(2026, 12, 18, 480).expect("dec18");
    let (dec19_start, dec19_end) = day_range_utc_ms(2026, 12, 19, 480).expect("dec19");
    let (dec25_start, _) = day_range_utc_ms(2026, 12, 25, 480).expect("dec25");

    let mut batch = Vec::with_capacity(1000);
    // 1 message near midnight on Dec 4 UTC+8
    batch.push(make_text_msg(
        &format!("01JMSG{:020}", 0),
        "dm:u_li",
        "u_li",
        "夜班提交建筑方案草图草稿",
        dec4_end - 5 * 60_000,
    ));
    // 1 message just after midnight on Dec 5 UTC+8
    batch.push(make_text_msg(
        &format!("01JMSG{:020}", 1),
        "dm:u_li",
        "u_me",
        "收到，明早核对图纸尺寸",
        dec5_start + 5 * 60_000,
    ));

    // 996 messages on Dec 18 UTC+8
    for i in 2..998usize {
        let content = match i {
            100 => "明天开控规总图_v3.dwg评审会，请准备汇报材料".to_string(),
            200 => "关于智慧园区规划方案V2评审意见纪要".to_string(),
            300 => "Special target phrase: Architecture Blueprint 2026Q4".to_string(),
            400 => "这条保密消息稍后将被撤回不应被搜到".to_string(),
            _ => format!("日常工作同步记录编号 #{i} — 常规任务进度更新 alpha_{i}"),
        };
        batch.push(make_text_msg(
            &format!("01JMSG{:020}", i),
            "dm:u_li",
            if i % 2 == 0 { "u_me" } else { "u_li" },
            &content,
            dec18_start + (i as i64) * 1000,
        ));
    }

    // 1 file message (JSON content) on Dec 18
    batch.push(MessageRecord {
        msg_id: format!("01JMSG{:020}", 998),
        conv_id: "dm:u_li".into(),
        sender_uid: "u_li".into(),
        sender_did: "dev-li".into(),
        msg_type: MessageType::File,
        content: r#"{"file_name":"给排水管网综合图_final.pdf","size":1048576}"#.into(),
        reply_to_id: None,
        status: MessageStatus::Delivered,
        created_at: dec18_start + 998_000,
        sort_ts: dec18_start + 998_000,
        extra_json: None,
    });

    // 1 message on Dec 25 UTC+8
    batch.push(make_text_msg(
        &format!("01JMSG{:020}", 999),
        "dm:u_li",
        "u_me",
        "年终总结材料已归档",
        dec25_start + 14 * 3_600_000,
    ));

    assert_eq!(batch.len(), 1000);
    let inserted = storage
        .insert_messages_batch(batch)
        .await
        .expect("batch insert 1000 messages");
    assert_eq!(inserted, 1000);

    // Millisecond FTS5 search verification: 1-char, 2-char, multi-char Chinese & English prefix.
    let t0 = Instant::now();
    let hit_1char = storage
        .search_messages("控".into(), Some("dm:u_li".into()), 20, 0)
        .await
        .expect("1-char search");
    let hit_2char = storage
        .search_messages("控规".into(), Some("dm:u_li".into()), 20, 0)
        .await
        .expect("2-char search");
    let hit_multi = storage
        .search_messages("控规总图 v3".into(), Some("dm:u_li".into()), 20, 0)
        .await
        .expect("multi-char + english search");
    let hit_english = storage
        .search_messages("Bluepr 2026Q4".into(), None, 20, 0)
        .await
        .expect("english prefix search");
    let hit_file = storage
        .search_messages("管网综合图 pdf".into(), None, 20, 0)
        .await
        .expect("file json metadata search");
    let elapsed_ms = t0.elapsed().as_millis();

    assert_eq!(hit_1char.len(), 1);
    assert_eq!(hit_2char.len(), 1);
    assert_eq!(hit_multi.len(), 1);
    assert_eq!(hit_multi[0].message.msg_id, format!("01JMSG{:020}", 100));
    assert_eq!(hit_english.len(), 1);
    assert_eq!(hit_english[0].message.msg_id, format!("01JMSG{:020}", 300));
    assert_eq!(hit_file.len(), 1);
    assert_eq!(hit_file[0].message.msg_id, format!("01JMSG{:020}", 998));
    assert!(
        elapsed_ms < 500,
        "5 FTS5 queries over 1000 messages should be fast, took {elapsed_ms}ms"
    );

    // Recalling a message must purge it from FTS5.
    assert!(
        storage
            .recall_message(format!("01JMSG{:020}", 400))
            .await
            .expect("recall")
    );
    let after_recall = storage
        .search_messages("保密消息".into(), None, 10, 0)
        .await
        .expect("search after recall");
    assert!(after_recall.is_empty());

    // Calendar active dates query for 2026-12 in UTC+8.
    let active_days = storage
        .list_active_dates_in_month("dm:u_li".into(), 2026, 12, 480)
        .await
        .expect("active dates");
    assert_eq!(active_days, vec![4, 5, 18, 25]);

    // Calendar jump: earliest message on Dec 4 and Dec 18, None on Dec 19.
    let first_dec4 = storage
        .find_first_message_in_range("dm:u_li".into(), dec4_start, dec4_end)
        .await
        .expect("first dec4")
        .expect("dec4 msg");
    assert_eq!(first_dec4.msg_id, format!("01JMSG{:020}", 0));

    let first_dec18 = storage
        .find_first_message_in_range("dm:u_li".into(), dec18_start, dec18_end)
        .await
        .expect("first dec18")
        .expect("dec18 msg");
    assert_eq!(first_dec18.msg_id, format!("01JMSG{:020}", 2));

    let first_dec19 = storage
        .find_first_message_in_range("dm:u_li".into(), dec19_start, dec19_end)
        .await
        .expect("first dec19");
    assert!(first_dec19.is_none());
}

#[tokio::test]
async fn group_announcements_and_read_unread_member_receipts() {
    let tmp = TestDir::new("group-receipts");
    let storage = Storage::open(tmp.path()).expect("open storage");

    storage
        .upsert_conversation(make_conv(
            "grp:g_design",
            ConversationType::Group,
            "总图评审群",
        ))
        .await
        .expect("group conv");

    let group = GroupRecord {
        group_id: "g_design".into(),
        conv_id: "grp:g_design".into(),
        owner_uid: "u_owner".into(),
        member_version: 1,
        announcement: "本周五下午两点三楼会议室评审".into(),
        announcement_at: 1_700_000_100_000,
        updated_at: 1_700_000_100_000,
        avatar_hash: None,
        description: String::new(),
    };
    let members = vec![
        GroupMemberRecord {
            group_id: "g_design".into(),
            user_id: "u_owner".into(),
            role: GroupRole::Owner,
            joined_at: 1_700_000_000_000,
        },
        GroupMemberRecord {
            group_id: "g_design".into(),
            user_id: "u_a".into(),
            role: GroupRole::Member,
            joined_at: 1_700_000_001_000,
        },
        GroupMemberRecord {
            group_id: "g_design".into(),
            user_id: "u_b".into(),
            role: GroupRole::Member,
            joined_at: 1_700_000_002_000,
        },
        GroupMemberRecord {
            group_id: "g_design".into(),
            user_id: "u_c".into(),
            role: GroupRole::Member,
            joined_at: 1_700_000_003_000,
        },
        GroupMemberRecord {
            group_id: "g_design".into(),
            user_id: "u_d".into(),
            role: GroupRole::Member,
            joined_at: 1_700_000_004_000,
        },
    ];
    storage
        .upsert_group_with_members(group, members)
        .await
        .expect("upsert group");

    // Update pinned announcement.
    assert!(
        storage
            .update_group_announcement(
                "g_design".into(),
                "最新群公告：图纸请于周四下班前上传".into(),
                1_700_000_200_000,
                1_700_000_200_000,
            )
            .await
            .expect("update announcement")
    );
    let grp = storage
        .get_group_by_conv("grp:g_design".into())
        .await
        .expect("get group")
        .expect("exists");
    assert_eq!(grp.announcement, "最新群公告：图纸请于周四下班前上传");

    // Owner sends a group message.
    let msg = make_text_msg(
        "01JGRPMSG00000000000000001",
        "grp:g_design",
        "u_owner",
        "请大家确认收到最新群公告",
        1_700_000_201_000,
    );
    storage
        .insert_message(msg, None)
        .await
        .expect("insert grp msg");

    // u_a and u_c read the message (record u_a twice to verify idempotency).
    let n1 = storage
        .record_read_receipts(
            vec!["01JGRPMSG00000000000000001".into()],
            "u_a".into(),
            1_700_000_210_000,
        )
        .await
        .expect("receipt u_a");
    let n_dup = storage
        .record_read_receipts(
            vec!["01JGRPMSG00000000000000001".into()],
            "u_a".into(),
            1_700_000_215_000,
        )
        .await
        .expect("receipt u_a dup");
    let n2 = storage
        .record_read_receipts(
            vec!["01JGRPMSG00000000000000001".into()],
            "u_c".into(),
            1_700_000_220_000,
        )
        .await
        .expect("receipt u_c");
    assert_eq!(n1, 1);
    assert_eq!(n_dup, 0);
    assert_eq!(n2, 1);

    let status = storage
        .get_group_message_read_status("g_design".into(), "01JGRPMSG00000000000000001".into(), None)
        .await
        .expect("read status");
    assert_eq!(status.total_target_count, 4);
    assert_eq!(status.read_count, 2);
    assert_eq!(status.unread_count, 2);
    assert_eq!(
        status
            .read_members
            .iter()
            .map(|m| m.user_id.as_str())
            .collect::<Vec<_>>(),
        vec!["u_a", "u_c"]
    );
    assert_eq!(status.unread_members, vec!["u_b", "u_d"]);
}

#[tokio::test]
async fn resumable_part_transfer_50pct_restart_atomic_rename_and_instant_match() {
    let tmp = TestDir::new("part-resume");
    let storage = Storage::open(tmp.path()).expect("open storage");

    storage
        .upsert_conversation(make_conv("dm:u_wang", ConversationType::Dm, "王工"))
        .await
        .expect("conv");
    let msg = MessageRecord {
        msg_id: "01JFILEMSG0000000000000001".into(),
        conv_id: "dm:u_wang".into(),
        sender_uid: "u_wang".into(),
        sender_did: "dev-wang".into(),
        msg_type: MessageType::File,
        content: r#"{"file_name":"控规总图_v3.dwg"}"#.into(),
        reply_to_id: None,
        status: MessageStatus::Delivered,
        created_at: 1_766_000_000_000,
        sort_ts: 1_766_000_000_000,
        extra_json: None,
    };
    storage
        .insert_message(msg, None)
        .await
        .expect("insert file msg");

    // Path sanitization checks.
    assert!(sanitize_file_name("../evil.exe").is_err());
    assert!(sanitize_rel_path("folder/../../etc/passwd").is_err());
    assert!(sanitize_rel_path("C:\\Windows\\win.ini").is_err());
    assert!(sanitize_rel_path("doc.txt:Zone.Identifier").is_err());
    assert_eq!(sanitize_file_name("CON.dwg").expect("reserved"), "_CON.dwg");

    // Disk guard check (pure deterministic unit check against tight reserve).
    let disk_err = check_disk_space_against(tmp.path(), 100 * 1024 * 1024, 50 * 1024 * 1024, 512)
        .expect_err("must reject when free < size + reserve");
    assert!(matches!(
        disk_err,
        StorageError::InsufficientDiskSpace { .. }
    ));

    // Prepare a 2.5 MiB deterministic payload with 256 KiB chunks (10 chunks).
    let chunk_size: u32 = 256 * 1024;
    let total_size: usize = 2 * 1024 * 1024 + 512 * 1024;
    let payload: Vec<u8> = (0..total_size)
        .map(|i| ((i * 31 + 17) % 251) as u8)
        .collect();
    let chunked = hash_reader_chunked(Cursor::new(&payload), chunk_size).expect("hash payload");
    let file_hash_hex = blake3::Hash::from(chunked.file_hash).to_hex().to_string();
    assert_eq!(chunked.chunks.len(), 10);
    assert_eq!(chunk_count(total_size as u64, chunk_size), 10);

    let recv_root = storage.layout().default_recv_files_dir();
    let final_path = resolve_safe_recv_path(
        &recv_root,
        1_766_000_000_000,
        480,
        "王工",
        "控规总图_v3.dwg",
        "",
    )
    .expect("safe recv path");
    assert!(final_path.starts_with(&recv_root));

    // Phase 1: receive first 5 chunks (50%), persist bitmap, and simulate abrupt restart.
    let ft_id = "ft_resume_001".to_string();
    storage
        .upsert_file_transfer(FileTransferRecord {
            transfer_id: ft_id.clone(),
            msg_id: "01JFILEMSG0000000000000001".into(),
            direction: TransferDirection::Recv,
            peer_did: "dev-wang".into(),
            file_name: "控规总图_v3.dwg".into(),
            rel_path: String::new(),
            total_size: total_size as u64,
            chunk_size,
            blake3_hash: Some(file_hash_hex.clone()),
            local_path: final_path.to_string_lossy().into_owned(),
            chunk_bitmap: Vec::new(),
            transferred: 0,
            state: TransferState::Transferring,
            updated_at: 1_766_000_001_000,
            has_remote_copy: false,
        })
        .await
        .expect("insert transfer");

    {
        let mut writer = PartTransferWriter::open_or_resume(
            final_path.clone(),
            total_size as u64,
            chunk_size,
            chunked.file_hash,
            Vec::new(),
            1, // small reserve so test runs on any disk
        )
        .expect("open part writer");

        for info in &chunked.chunks[0..5] {
            let start = (info.chunk_index as usize) * (chunk_size as usize);
            let end = start + (info.size as usize);
            let transferred = writer
                .write_verified_chunk(info.chunk_index, &payload[start..end], &info.hash)
                .expect("write chunk");
            storage
                .update_transfer_progress(
                    ft_id.clone(),
                    writer.chunk_bitmap().to_vec(),
                    transferred,
                    TransferState::Transferring,
                    1_766_000_002_000,
                )
                .await
                .expect("save bitmap");
        }
        writer.sync_data().expect("sync part");
    }

    // Simulate process restart: drop Storage and reopen from disk.
    drop(storage);
    assert!(
        !final_path.exists(),
        "final path must not exist before 100%"
    );
    assert!(
        part_path_for(&final_path).is_file(),
        ".part must exist in same directory"
    );

    // Phase 2: reopen Storage, discover resumable transfer, reject corrupt chunk, finish 5..10.
    let storage = Storage::open(tmp.path()).expect("reopen storage");
    let resumed = storage
        .find_resumable_transfer(file_hash_hex.clone(), total_size as u64, chunk_size)
        .await
        .expect("find resumable")
        .expect("resumable record exists");
    assert_eq!(resumed.transfer_id, ft_id);
    for i in 0..5 {
        assert!(bitmap_has_chunk(&resumed.chunk_bitmap, i));
    }
    for i in 5..10 {
        assert!(!bitmap_has_chunk(&resumed.chunk_bitmap, i));
    }

    let mut writer = PartTransferWriter::open_or_resume(
        PathBuf::from(&resumed.local_path),
        resumed.total_size,
        resumed.chunk_size,
        chunked.file_hash,
        resumed.chunk_bitmap.clone(),
        1,
    )
    .expect("resume part writer");

    // Corrupt chunk must be rejected before writing.
    let bad_chunk = vec![0xFFu8; chunk_size as usize];
    let bad_res = writer.write_verified_chunk(5, &bad_chunk, &chunked.chunks[5].hash);
    assert!(matches!(
        bad_res,
        Err(StorageError::ChunkHashMismatch { chunk_index: 5 })
    ));

    // Write remaining chunks 5..10.
    for info in &chunked.chunks[5..10] {
        let start = (info.chunk_index as usize) * (chunk_size as usize);
        let end = start + (info.size as usize);
        let transferred = writer
            .write_verified_chunk(info.chunk_index, &payload[start..end], &info.hash)
            .expect("write remaining chunk");
        storage
            .update_transfer_progress(
                ft_id.clone(),
                writer.chunk_bitmap().to_vec(),
                transferred,
                TransferState::Transferring,
                1_766_000_003_000,
            )
            .await
            .expect("save bitmap");
    }

    let committed_path = writer.finalize_and_rename().expect("atomic finalize");
    assert_eq!(committed_path, final_path);
    assert!(!part_path_for(&final_path).exists());
    assert_eq!(std::fs::read(&final_path).expect("read committed"), payload);

    storage
        .update_transfer_state(
            ft_id.clone(),
            TransferState::Done,
            Some(committed_path.to_string_lossy().into_owned()),
            1_766_000_004_000,
        )
        .await
        .expect("mark done");

    // Duplicate filename allocation must append ` (1)` without overwriting.
    let second_path = resolve_safe_recv_path(
        &recv_root,
        1_766_000_000_000,
        480,
        "王工",
        "控规总图_v3.dwg",
        "",
    )
    .expect("second unique path");
    assert_eq!(
        second_path.file_name().and_then(|s| s.to_str()),
        Some("控规总图_v3 (1).dwg")
    );

    // Instant match must hit while file exists with exact size, and miss if deleted.
    let matched = storage
        .find_verified_instant_match(file_hash_hex.clone(), total_size as u64)
        .await
        .expect("instant match");
    assert!(matched.is_some());

    std::fs::remove_file(&final_path).expect("delete committed file");
    let after_delete = storage
        .find_verified_instant_match(file_hash_hex, total_size as u64)
        .await
        .expect("instant match after delete");
    assert!(after_delete.is_none());
}

#[tokio::test]
async fn cas_deduplication_and_lru_eviction_with_pin_protection() {
    let tmp = TestDir::new("cas-lru");
    let storage = Storage::open(tmp.path()).expect("open storage");

    let img_bytes = vec![0x89u8, b'P', b'N', b'G', 1, 2, 3, 4, 5, 6, 7, 8];
    let mut first_hash = String::new();
    let mut first_path = PathBuf::new();

    // Write the exact same image 20 times -> must result in only 1 physical CAS file.
    for i in 0..20i64 {
        let (rec, path) = storage
            .put_cas_object(img_bytes.clone(), "image/png".into(), false, 1_000 + i)
            .await
            .expect("put cas");
        if i == 0 {
            first_hash = rec.hash;
            first_path = path;
        } else {
            assert_eq!(rec.hash, first_hash);
            assert_eq!(path, first_path);
        }
    }

    // Count physical .bin files under cas/
    let count_cas_files = |cas_dir: &Path| -> usize {
        let mut count = 0;
        if let Ok(buckets) = std::fs::read_dir(cas_dir) {
            for b in buckets.flatten() {
                if let Ok(files) = std::fs::read_dir(b.path()) {
                    count += files
                        .flatten()
                        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("bin"))
                        .count();
                }
            }
        }
        count
    };
    assert_eq!(count_cas_files(&storage.layout().cas_dir()), 1);

    // Add 3 more objects: one pinned old, one unpinned old, one unpinned recent.
    let (pinned_rec, pinned_path) = storage
        .put_cas_object(vec![0xAA; 100], "image/jpeg".into(), true, 100)
        .await
        .expect("put pinned");
    let (old_unpinned, old_path) = storage
        .put_cas_object(vec![0xBB; 100], "image/jpeg".into(), false, 200)
        .await
        .expect("put old unpinned");
    let (new_unpinned, new_path) = storage
        .put_cas_object(vec![0xCC; 100], "image/jpeg".into(), false, 5_000)
        .await
        .expect("put new unpinned");

    // Touch img_bytes at t=4_000 so LRU order among unpinned is: old_unpinned (200) -> img (4000) -> new (5000).
    let read_back = storage
        .get_cas_object(first_hash.clone(), 4_000)
        .await
        .expect("get cas")
        .expect("cas exists");
    assert_eq!(read_back.1, img_bytes);

    // Evict down to max_bytes = 220 (total is 12 + 100 + 100 + 100 = 312).
    // Pinned (100B) MUST survive; old_unpinned (100B) must be evicted first -> remaining 212 <= 220.
    let report = storage
        .evict_cas_lru(220, 90, 5_100)
        .await
        .expect("evict lru");
    assert_eq!(report.removed_count, 1);
    assert_eq!(report.freed_bytes, 100);
    assert!(!old_path.exists());
    assert!(pinned_path.is_file());
    assert!(new_path.is_file());
    assert!(first_path.is_file());
    assert!(
        storage
            .get_cas_object(old_unpinned.hash, 5_200)
            .await
            .expect("get evicted")
            .is_none()
    );
    assert!(
        storage
            .get_cas_object(pinned_rec.hash, 5_200)
            .await
            .expect("get pinned")
            .is_some()
    );
    assert!(
        storage
            .get_cas_object(new_unpinned.hash, 5_200)
            .await
            .expect("get new")
            .is_some()
    );
}

#[tokio::test]
async fn encrypted_backup_full_restore_idempotent_merge_and_readable_export() {
    let tmp = TestDir::new("backup-merge");
    let dir_a = tmp.path().join("node_a");
    let dir_restored = tmp.path().join("node_restored");
    let dir_b = tmp.path().join("node_b");
    let backup_file = tmp.path().join("limes-export.limes-backup");

    // 1. Populate Node A with peer, conversation, messages, read receipts, CAS media, and identity.key.
    let storage_a = Storage::open(&dir_a).expect("open A");
    std::fs::write(
        storage_a.layout().identity_key_path(),
        b"fake-encrypted-identity-key",
    )
    .expect("write identity.key");

    storage_a
        .upsert_peer(make_peer("u_alice", "Alice", "设计部", false))
        .await
        .expect("peer");
    storage_a
        .upsert_conversation(make_conv("dm:u_alice", ConversationType::Dm, "Alice"))
        .await
        .expect("conv");
    storage_a
        .insert_message(
            make_text_msg(
                "01JSHARED00000000000000001",
                "dm:u_alice",
                "u_alice",
                "共享消息：施工图会审",
                1_766_000_001_000,
            ),
            None,
        )
        .await
        .expect("m1");
    storage_a
        .insert_message(
            make_text_msg(
                "01JONLYA000000000000000002",
                "dm:u_alice",
                "u_me",
                "来自电脑A的独有记录：管综方案",
                1_766_000_002_000,
            ),
            None,
        )
        .await
        .expect("m2");
    storage_a
        .record_read_receipts(
            vec!["01JONLYA000000000000000002".into()],
            "u_alice".into(),
            1_766_000_003_000,
        )
        .await
        .expect("receipt");
    let (cas_a, _) = storage_a
        .put_cas_object(
            b"cas-image-from-node-a".to_vec(),
            "image/png".into(),
            true,
            1_766_000_004_000,
        )
        .await
        .expect("cas A");

    // Security gate: including identity.key without passphrase MUST fail.
    let err = storage_a
        .export_backup(
            backup_file.clone(),
            BackupExportOptions {
                include_identity_key: true,
                passphrase: None,
            },
        )
        .await
        .expect_err("must require passphrase");
    assert!(matches!(err, StorageError::InvalidArgument(_)));

    // Export encrypted backup with passphrase.
    let export_report = storage_a
        .export_backup(
            backup_file.clone(),
            BackupExportOptions {
                include_identity_key: true,
                passphrase: Some("Limes#Backup2026!".into()),
            },
        )
        .await
        .expect("export encrypted backup");
    assert!(export_report.encrypted);
    assert!(export_report.included_identity_key);
    assert_eq!(export_report.cas_file_count, 1);

    // Wrong passphrase must fail restoration.
    let restored_layout = lm_storage::DataDirLayout::new(&dir_restored);
    let wrong_err = restore_backup_full_sync(&restored_layout, &backup_file, Some("wrong-pass"))
        .expect_err("wrong passphrase");
    assert!(matches!(wrong_err, StorageError::Crypto(_)));

    // 2. Full restore into clean directory.
    let restore_report =
        restore_backup_full_sync(&restored_layout, &backup_file, Some("Limes#Backup2026!"))
            .expect("full restore");
    assert!(restore_report.restored_identity_key);
    assert_eq!(restore_report.merged_messages, 2);
    assert_eq!(
        std::fs::read(restored_layout.identity_key_path()).expect("read restored key"),
        b"fake-encrypted-identity-key"
    );
    let storage_restored = Storage::open(&dir_restored).expect("open restored");
    assert_eq!(
        storage_restored
            .search_messages("管综方案".into(), None, 10, 0)
            .await
            .expect("fts restored")
            .len(),
        1
    );

    // 3. Idempotent cross-DB merge into Node B (which already has 1 overlapping + 1 unique message).
    let storage_b = Storage::open(&dir_b).expect("open B");
    storage_b
        .upsert_peer(make_peer("u_alice", "Alice", "设计部", false))
        .await
        .expect("peer b");
    storage_b
        .upsert_conversation(make_conv("dm:u_alice", ConversationType::Dm, "Alice"))
        .await
        .expect("conv b");
    storage_b
        .insert_message(
            make_text_msg(
                "01JSHARED00000000000000001",
                "dm:u_alice",
                "u_alice",
                "共享消息：施工图会审",
                1_766_000_001_000,
            ),
            None,
        )
        .await
        .expect("shared msg on B");
    storage_b
        .insert_message(
            make_text_msg(
                "01JONLYB000000000000000003",
                "dm:u_alice",
                "u_me",
                "来自电脑B的独有记录：消防验收",
                1_766_000_005_000,
            ),
            None,
        )
        .await
        .expect("unique msg on B");

    let merge1 = storage_b
        .merge_backup(backup_file.clone(), Some("Limes#Backup2026!".into()))
        .await
        .expect("first merge");
    assert_eq!(merge1.merged_messages, 1); // only 01JONLYA... was new!
    assert_eq!(merge1.merged_read_receipts, 1);
    assert_eq!(merge1.rebuilt_fts_entries, 3);

    // Second merge must be 100% idempotent (0 new rows, no duplicates).
    let merge2 = storage_b
        .merge_backup(backup_file.clone(), Some("Limes#Backup2026!".into()))
        .await
        .expect("second idempotent merge");
    assert_eq!(merge2.merged_messages, 0);
    assert_eq!(merge2.merged_read_receipts, 0);

    let all_msgs = storage_b
        .list_messages("dm:u_alice".into(), None, 50)
        .await
        .expect("list merged");
    assert_eq!(all_msgs.len(), 3);
    assert_eq!(
        storage_b
            .search_messages("管综方案".into(), None, 10, 0)
            .await
            .expect("fts merged A")
            .len(),
        1
    );
    assert_eq!(
        storage_b
            .search_messages("消防验收".into(), None, 10, 0)
            .await
            .expect("fts merged B")
            .len(),
        1
    );
    let cas_from_b = storage_b
        .get_cas_object(cas_a.hash, 1_766_000_009_000)
        .await
        .expect("cas merged")
        .expect("cas copied");
    assert_eq!(cas_from_b.1, b"cas-image-from-node-a");

    // 4. Readable Markdown & TXT conversation archive export.
    let md_path = tmp.path().join("chat_export.md");
    let txt_path = tmp.path().join("chat_export.txt");
    let md_count = storage_b
        .export_conversation_readable(
            "dm:u_alice".into(),
            0,
            i64::MAX,
            480,
            ReadableExportFormat::Markdown,
            md_path.clone(),
        )
        .await
        .expect("export md");
    let txt_count = storage_b
        .export_conversation_readable(
            "dm:u_alice".into(),
            0,
            i64::MAX,
            480,
            ReadableExportFormat::PlainText,
            txt_path.clone(),
        )
        .await
        .expect("export txt");
    assert_eq!(md_count, 3);
    assert_eq!(txt_count, 3);
    let md_body = std::fs::read_to_string(&md_path).expect("read md");
    assert!(md_body.contains("# Alice"));
    assert!(md_body.contains("管综方案"));
    assert!(md_body.contains("消防验收"));
}

#[tokio::test]
async fn data_dir_migration_recv_dir_migration_stats_cleanup_and_app_lock() {
    let tmp = TestDir::new("migration-applock");
    let dir_old = tmp.path().join("data_old");
    let dir_new = tmp.path().join("data_new");
    let new_recv = tmp.path().join("custom_recv");
    let bootstrap_path = tmp.path().join("bootstrap.toml");

    // 1. Seed source data dir with DB, CAS, logs, and a completed received file.
    let storage = Storage::open(&dir_old).expect("open old");
    storage
        .upsert_conversation(make_conv("dm:u_zhao", ConversationType::Dm, "赵工"))
        .await
        .expect("conv");
    storage
        .insert_message(
            make_text_msg(
                "01JMIG00000000000000000001",
                "dm:u_zhao",
                "u_zhao",
                "数据目录搬家测试消息",
                1_766_000_010_000,
            ),
            None,
        )
        .await
        .expect("msg");
    storage
        .put_cas_object(
            vec![0x55; 2048],
            "image/webp".into(),
            false,
            1_766_000_011_000,
        )
        .await
        .expect("cas");

    // Create 5 dummy logs and test cleanup keeping 2.
    for i in 0..5 {
        let lp = storage
            .layout()
            .logs_dir()
            .join(format!("limes-2026-12-0{i}.log"));
        std::fs::write(&lp, vec![b'L'; 512]).expect("write log");
    }

    // Create a completed received file under default RecvFiles and test recv_dir migration.
    let recv_file = storage
        .layout()
        .default_recv_files_dir()
        .join("2026-12")
        .join("赵工")
        .join("cad.dwg");
    std::fs::create_dir_all(recv_file.parent().expect("parent")).expect("mkdir");
    std::fs::write(&recv_file, b"DWG-PAYLOAD-BYTES-123456").expect("write recv file");
    storage
        .upsert_file_transfer(FileTransferRecord {
            transfer_id: "ft_mig_1".into(),
            msg_id: "01JMIG00000000000000000001".into(),
            direction: TransferDirection::Recv,
            peer_did: "dev-zhao".into(),
            file_name: "cad.dwg".into(),
            rel_path: String::new(),
            total_size: 24,
            chunk_size: 1_048_576,
            blake3_hash: Some("bb".repeat(32)),
            local_path: recv_file.to_string_lossy().into_owned(),
            chunk_bitmap: vec![1],
            transferred: 24,
            state: TransferState::Done,
            updated_at: 1_766_000_012_000,
            has_remote_copy: false,
        })
        .await
        .expect("insert ft");

    let stats = storage.compute_storage_stats(None).await.expect("stats");
    assert!(stats.db_bytes > 0);
    assert_eq!(stats.cas_unpinned_bytes, 2048);
    assert_eq!(stats.logs_bytes, 5 * 512);
    assert_eq!(stats.recv_files_bytes, 24);

    let log_cleanup = storage.cleanup_old_logs(2).await.expect("cleanup logs");
    assert_eq!(log_cleanup.removed_files, 3);

    // Migrate recv_dir with historical file move.
    let recv_report = storage
        .migrate_recv_dir(&new_recv, true, 1, |_| {})
        .expect("migrate recv_dir");
    assert_eq!(recv_report.files_migrated, 1);
    assert_eq!(recv_report.db_rows_updated, 1);
    let updated_ft = storage
        .get_file_transfer("ft_mig_1".into())
        .await
        .expect("get ft")
        .expect("ft");
    assert!(Path::new(&updated_ft.local_path).starts_with(&new_recv));
    assert_eq!(
        std::fs::read(&updated_ft.local_path).expect("read migrated recv file"),
        b"DWG-PAYLOAD-BYTES-123456"
    );

    // Clear unpinned CAS + vacuum.
    let cas_clean = storage.clear_unpinned_cas().await.expect("clear unpinned");
    assert_eq!(cas_clean.removed_count, 1);
    storage.vacuum().await.expect("vacuum");
    storage.checkpoint_wal_truncate().await.expect("checkpoint");

    // 2. App Lock Argon2id password & one-time 24-char recovery code flow.
    let lock_path = storage.layout().app_lock_path();
    assert!(!is_app_lock_enabled(&lock_path));
    let recovery_code = setup_app_lock(&lock_path, "Office#2026").expect("setup lock");
    assert!(is_app_lock_enabled(&lock_path));
    assert!(verify_app_lock_password(&lock_path, "Office#2026").expect("verify ok"));
    assert!(!verify_app_lock_password(&lock_path, "wrong").expect("verify bad"));

    // Reset with recovery code (lowercase + spaces tolerated) to a new password.
    let formatted_input = recovery_code.to_lowercase().replace('-', " ");
    let rotated =
        reset_app_lock_with_recovery_code(&lock_path, &formatted_input, Some("NewPass#9999"))
            .expect("reset with recovery")
            .expect("recovery accepted")
            .expect("new recovery code returned");
    assert_ne!(*rotated, *recovery_code);
    assert!(verify_app_lock_password(&lock_path, "NewPass#9999").expect("verify new pw"));
    assert!(!verify_app_lock_password(&lock_path, "Office#2026").expect("old pw invalid"));

    assert!(!disable_app_lock(&lock_path, "wrong").expect("disable wrong"));
    assert!(disable_app_lock(&lock_path, "NewPass#9999").expect("disable ok"));
    assert!(!is_app_lock_enabled(&lock_path));

    // 3. One-click <DataDir> migration + bootstrap.toml pointer switch.
    drop(storage);
    let mut progress_events = 0usize;
    let mig_report = migrate_data_dir(&dir_old, &dir_new, &bootstrap_path, 1, |_| {
        progress_events += 1;
    })
    .expect("migrate data dir");
    assert!(mig_report.files_copied >= 2);
    assert_eq!(mig_report.verified_schema_version, LATEST_SCHEMA_VERSION);
    assert!(progress_events > 0);

    let boot = BootstrapConfig::load(&bootstrap_path)
        .expect("load bootstrap")
        .expect("bootstrap exists");
    assert_eq!(boot.data_dir, mig_report.target_dir);

    let migrated_storage = Storage::open(&dir_new).expect("open migrated dir");
    let hits = migrated_storage
        .search_messages("搬家测试".into(), None, 10, 0)
        .await
        .expect("fts after migration");
    assert_eq!(hits.len(), 1);
}

#[tokio::test]
async fn extended_limes_config_and_search_media_jump_queries() {
    let tmp = TestDir::new("session6b-queries");
    let storage = Storage::open(tmp.path()).expect("open storage");

    // 1. Extended LimesConfig persistence roundtrip & backward compatibility
    let mut cfg = storage.load_config().expect("load default config");
    cfg.general.theme_mode = "dark".to_string();
    cfg.general.auto_away_minutes = 7;
    cfg.notifications.hide_preview = true;
    cfg.auto_reply.enabled = true;
    cfg.auto_reply.message = "正在开会，稍后回复".to_string();
    cfg.privacy.auto_lock_minutes = 12;
    cfg.privacy.send_read_receipts = false;
    cfg.network.network_id = "design-team-01".to_string();
    cfg.shortcuts.quick_lock = "Ctrl+Alt+Shift+L".to_string();
    storage.save_config(&cfg).expect("save config");

    let reloaded = storage.load_config().expect("reload config");
    assert_eq!(reloaded, cfg);

    // 2. Group search, conversation media listing, file transfer search & list_messages_around
    let conv_id = "grp:design-group-1".to_string();
    storage
        .upsert_conversation(ConversationRecord {
            conv_id: conv_id.clone(),
            conv_type: ConversationType::Group,
            title: "规划图会审群".to_string(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 1_766_000_000_000,
            is_hidden: false,
        })
        .await
        .expect("upsert conv");
    storage
        .upsert_group_with_members(
            GroupRecord {
                group_id: "design-group-1".to_string(),
                conv_id: conv_id.clone(),
                owner_uid: "u1".to_string(),
                member_version: 1,
                announcement: "本周五下午评审控规总图".to_string(),
                announcement_at: 1_766_000_000_000,
                updated_at: 1_766_000_000_000,
                avatar_hash: None,
                description: String::new(),
            },
            vec![],
        )
        .await
        .expect("upsert group");

    let group_hits = storage
        .search_groups("控规".to_string(), 10)
        .await
        .expect("search groups");
    assert_eq!(group_hits.len(), 1);
    assert_eq!(group_hits[0].1, "规划图会审群");

    for i in 0..20i64 {
        let mid = format!("msg-{i:03}");
        let ts = 1_766_000_000_000 + i * 1000;
        storage
            .insert_message(
                MessageRecord {
                    msg_id: mid.clone(),
                    conv_id: conv_id.clone(),
                    sender_uid: "u1".to_string(),
                    sender_did: "d1".to_string(),
                    msg_type: if i == 5 {
                        MessageType::File
                    } else {
                        MessageType::Text
                    },
                    content: if i == 5 {
                        "控规总图_v3.dwg".to_string()
                    } else {
                        format!("第 {i} 条会议纪要")
                    },
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: ts,
                    sort_ts: ts,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert msg");
        if i == 5 {
            storage
                .upsert_file_transfer(FileTransferRecord {
                    transfer_id: "ft-dwg-1".to_string(),
                    msg_id: mid,
                    direction: TransferDirection::Recv,
                    peer_did: "d2".to_string(),
                    file_name: "控规总图_v3.dwg".to_string(),
                    rel_path: String::new(),
                    total_size: 4096,
                    chunk_size: 1024,
                    blake3_hash: None,
                    local_path: "D:\\LimesData\\RecvFiles\\控规总图_v3.dwg".to_string(),
                    chunk_bitmap: vec![],
                    transferred: 4096,
                    state: TransferState::Done,
                    updated_at: ts,
                    has_remote_copy: false,
                })
                .await
                .expect("upsert transfer");
        }
    }

    let around = storage
        .list_messages_around(conv_id.clone(), 1_766_000_005_000, 3, 3)
        .await
        .expect("list around");
    assert_eq!(around.len(), 6);
    assert_eq!(around[0].msg_id, "msg-003");
    assert_eq!(around[2].msg_id, "msg-005");
    assert_eq!(around[5].msg_id, "msg-008");

    let conv_files = storage
        .list_conversation_transfers(conv_id.clone(), 50)
        .await
        .expect("list conv transfers");
    assert_eq!(conv_files.len(), 1);
    assert_eq!(conv_files[0].0.file_name, "控规总图_v3.dwg");

    let file_hits = storage
        .search_file_transfers("v3.dwg".to_string(), None, 20)
        .await
        .expect("search file transfers");
    assert_eq!(file_hits.len(), 1);
    assert_eq!(file_hits[0].1, conv_id);
}

#[tokio::test]
async fn fix3_filtered_search_and_media_wall_queries() {
    use lm_storage::{MediaKindFilter, MediaQuery, MessageSearchFilter, day_range_utc_ms};

    let tmp = TestDir::new("fix3-media-wall");
    let storage = Storage::open(tmp.path()).expect("open storage");

    let conv_a = "dm:alice".to_string();
    let conv_b = "dm:bob".to_string();
    for (cid, title) in [(&conv_a, "Alice"), (&conv_b, "Bob")] {
        storage
            .upsert_conversation(ConversationRecord {
                conv_id: cid.clone(),
                conv_type: ConversationType::Dm,
                title: title.to_string(),
                is_pinned: false,
                is_muted: false,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: 0,
                is_hidden: false,
            })
            .await
            .expect("upsert conv");
    }

    let (day1_start, day1_end) = day_range_utc_ms(2026, 12, 10, 480).expect("day1");
    let (day2_start, day2_end) = day_range_utc_ms(2026, 12, 15, 480).expect("day2");

    // Day 1 in conv_a: Alice sends an image and a PDF, Self sends text
    let entries = vec![
        (
            "m1",
            &conv_a,
            "alice",
            MessageType::Image,
            "现场踏勘_01.png",
            day1_start + 3_600_000,
        ),
        (
            "m2",
            &conv_a,
            "alice",
            MessageType::File,
            "地下室配筋校审.pdf",
            day1_start + 7_200_000,
        ),
        (
            "m3",
            &conv_a,
            "self",
            MessageType::Text,
            "收到，下午三点开地下室评审会",
            day1_start + 10_800_000,
        ),
        (
            "m4",
            &conv_a,
            "self",
            MessageType::File,
            "预算汇总表.xlsx",
            day2_start + 3_600_000,
        ),
        (
            "m5",
            &conv_b,
            "bob",
            MessageType::Image,
            "会议白板.jpg",
            day2_start + 7_200_000,
        ),
    ];

    for (mid, cid, sender, mtype, content, ts) in &entries {
        storage
            .insert_message(
                MessageRecord {
                    msg_id: (*mid).to_string(),
                    conv_id: (*cid).clone(),
                    sender_uid: (*sender).to_string(),
                    sender_did: "dev1".to_string(),
                    msg_type: *mtype,
                    content: (*content).to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: *ts,
                    sort_ts: *ts,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert msg");

        if matches!(mtype, MessageType::Image | MessageType::File) {
            storage
                .upsert_file_transfer(FileTransferRecord {
                    transfer_id: format!("tr-{mid}"),
                    msg_id: (*mid).to_string(),
                    direction: TransferDirection::Recv,
                    peer_did: "dev1".to_string(),
                    file_name: (*content).to_string(),
                    rel_path: String::new(),
                    total_size: 2048,
                    chunk_size: 1024,
                    blake3_hash: None,
                    local_path: format!("D:\\LimesData\\RecvFiles\\{content}"),
                    chunk_bitmap: vec![],
                    transferred: 2048,
                    state: TransferState::Done,
                    updated_at: *ts,
                    has_remote_copy: false,
                })
                .await
                .expect("upsert ft");
        }
    }

    // 1. Images only in conv_a
    let imgs_a = storage
        .query_media_transfers(MediaQuery {
            conv_id: Some(conv_a.clone()),
            media_kind: MediaKindFilter::Images,
            limit: 50,
            ..Default::default()
        })
        .await
        .expect("images in conv_a");
    assert_eq!(imgs_a.len(), 1);
    assert_eq!(imgs_a[0].transfer.file_name, "现场踏勘_01.png");

    // 2. Global images across all conversations
    let imgs_all = storage
        .query_media_transfers(MediaQuery {
            conv_id: None,
            media_kind: MediaKindFilter::Images,
            limit: 50,
            ..Default::default()
        })
        .await
        .expect("global images");
    assert_eq!(imgs_all.len(), 2);

    // 3. Files only in conv_a filtered by sender = "self"
    let files_self = storage
        .query_media_transfers(MediaQuery {
            conv_id: Some(conv_a.clone()),
            media_kind: MediaKindFilter::Files,
            sender_uid: Some("self".to_string()),
            limit: 50,
            ..Default::default()
        })
        .await
        .expect("files by self");
    assert_eq!(files_self.len(), 1);
    assert_eq!(files_self[0].transfer.file_name, "预算汇总表.xlsx");

    // 4. Files filtered by date range (day1 only)
    let files_day1 = storage
        .query_media_transfers(MediaQuery {
            conv_id: Some(conv_a.clone()),
            media_kind: MediaKindFilter::Files,
            start_ts_ms: Some(day1_start),
            end_ts_ms_exclusive: Some(day1_end),
            limit: 50,
            ..Default::default()
        })
        .await
        .expect("files day1");
    assert_eq!(files_day1.len(), 1);
    assert_eq!(files_day1[0].transfer.file_name, "地下室配筋校审.pdf");

    // 5. Filtered message search: keyword + date range
    let hits = storage
        .search_messages_filtered(MessageSearchFilter {
            query: Some("地下室".to_string()),
            conv_id: Some(conv_a.clone()),
            start_ts_ms: Some(day1_start),
            end_ts_ms_exclusive: Some(day1_end),
            limit: 20,
            ..Default::default()
        })
        .await
        .expect("search filtered");
    assert_eq!(hits.len(), 2);

    // 6. Empty keyword + date range browse (day2 across all conversations)
    let day2_msgs = storage
        .search_messages_filtered(MessageSearchFilter {
            query: None,
            conv_id: None,
            start_ts_ms: Some(day2_start),
            end_ts_ms_exclusive: Some(day2_end),
            limit: 20,
            ..Default::default()
        })
        .await
        .expect("day2 browse");
    assert_eq!(day2_msgs.len(), 2);

    // 7. Distinct senders in conv_a & active dates global scope
    let senders_a = storage
        .list_media_senders(Some(conv_a.clone()))
        .await
        .expect("senders conv_a");
    assert_eq!(senders_a.len(), 2);

    let active_global = storage
        .list_active_dates_in_month_scope(None, 2026, 12, 480)
        .await
        .expect("active dates global");
    assert_eq!(active_global, vec![10, 15]);
}

#[tokio::test]
async fn schema_v1_to_v2_lossless_upgrade_with_auto_backup_and_v1_backup_merge() {
    let tmp_v1 = TestDir::new("v1-upgrade");
    let layout = lm_storage::DataDirLayout::new(tmp_v1.path());
    layout.ensure_dirs().expect("ensure dirs");
    let db_path = layout.db_path();

    // 1. Construct an authentic Schema v1 SQLite database using ONLY frozen 0001_init.sql.
    {
        let conn = rusqlite::Connection::open(&db_path).expect("open raw v1 db");
        lm_storage::db::apply_writer_pragmas(&conn).expect("pragmas");
        conn.execute_batch(lm_storage::MIGRATIONS[0].1)
            .expect("apply 0001_init.sql");
        conn.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (1, 1765000000000)",
            [],
        )
        .expect("record v1");

        conn.execute(
            "INSERT INTO peers (user_id, display_name, department, updated_at)
             VALUES ('u_alice', '林工', '规划所', 1765000001000)",
            [],
        )
        .expect("insert peer");
        conn.execute(
            "INSERT INTO conversations (conv_id, conv_type, title, last_msg_id, last_msg_at)
             VALUES ('dm:u_alice', 'dm', '林工', 'm_v1_2', 1765000003000)",
            [],
        )
        .expect("insert conv");

        // Populate v1 messages (without extra_json column) + FTS5 entries + file_transfers.
        let msgs = [
            (
                "m_v1_1",
                "text",
                "地下室抗浮设计复核意见已上传",
                1765000002000i64,
            ),
            ("m_v1_2", "file", "控规总图_v1.dwg", 1765000003000i64),
        ];
        for (mid, mtype, content, ts) in msgs {
            conn.execute(
                "INSERT INTO messages (msg_id, conv_id, sender_uid, sender_did, msg_type, content, status, created_at)
                 VALUES (?1, 'dm:u_alice', 'u_alice', 'd_alice', ?2, ?3, 'delivered', ?4)",
                rusqlite::params![mid, mtype, content, ts],
            )
            .expect("insert v1 msg");
            let indexed = lm_storage::prepare_fts_text(content);
            conn.execute(
                "INSERT INTO messages_fts (msg_id, conv_id, searchable_text)
                 VALUES (?1, 'dm:u_alice', ?2)",
                rusqlite::params![mid, indexed],
            )
            .expect("insert v1 fts");
        }
        conn.execute(
            "INSERT INTO file_transfers (
                transfer_id, msg_id, direction, peer_did, file_name, rel_path,
                total_size, chunk_size, local_path, transferred, state, updated_at
             ) VALUES (
                'tr_v1_1', 'm_v1_2', 'recv', 'd_alice', '控规总图_v1.dwg', '',
                4096, 1048576, 'D:\\LimesData\\RecvFiles\\控规总图_v1.dwg', 4096, 'done', 1765000003000
             )",
            [],
        )
        .expect("insert v1 transfer");
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .expect("checkpoint v1");
    }

    // Export a raw v1 `.limes-backup` snapshot BEFORE upgrading so we can also test v1 backup merge into v2!
    let v1_backup_path = tmp_v1.path().join("legacy_v1.limes-backup");
    {
        let raw_v1_bytes = std::fs::read(&db_path).expect("read v1 db bytes");
        // Wrap using Limes backup container format (unencrypted LMBU + LMBP v1)
        let mut inner = Vec::new();
        inner.extend_from_slice(b"LMBP");
        inner.extend_from_slice(&1u32.to_le_bytes());
        inner.extend_from_slice(&1_765_000_005_000i64.to_le_bytes());
        inner.extend_from_slice(&(raw_v1_bytes.len() as u64).to_le_bytes());
        inner.extend_from_slice(&raw_v1_bytes);
        inner.push(0); // no identity key
        inner.extend_from_slice(&0u32.to_le_bytes()); // 0 cas entries

        let mut container = Vec::with_capacity(4 + inner.len());
        container.extend_from_slice(b"LMBU");
        container.extend_from_slice(&inner);
        std::fs::write(&v1_backup_path, container).expect("write v1 backup");
    }

    // 2. Open with Storage::open -> MUST automatically create `limes.db.v1.bak` and upgrade losslessly to v2.
    let upgraded = Storage::open(tmp_v1.path()).expect("upgrade v1 -> v2");
    let bak_path = lm_storage::pre_migration_backup_path(&db_path, 1);
    assert!(
        bak_path.is_file(),
        "automatic pre-migration backup limes.db.v1.bak must exist"
    );

    // Verify backup is still valid v1 SQLite database.
    {
        let bak_conn = rusqlite::Connection::open(&bak_path).expect("open v1 bak");
        let bak_ver: i64 = bak_conn
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                r.get(0)
            })
            .expect("bak version");
        assert_eq!(bak_ver, 1);
    }

    // Verify upgraded DB is at schema v3 and all original messages, transfers, and FTS5 hits are 100% intact.
    let ver: i64 = upgraded
        .db()
        .with_reader(|conn| {
            Ok(
                conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .expect("v3 version");
    assert_eq!(ver, LATEST_SCHEMA_VERSION);
    assert_eq!(ver, 7);

    let msgs = upgraded
        .list_messages("dm:u_alice".into(), None, 50)
        .await
        .expect("list upgraded msgs");
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0].msg_id, "m_v1_2");
    assert_eq!(msgs[1].msg_id, "m_v1_1");
    assert_eq!(msgs[1].content, "地下室抗浮设计复核意见已上传");
    assert_eq!(msgs[1].extra_json, None);

    let fts_hits = upgraded
        .search_messages("抗浮设计".into(), Some("dm:u_alice".into()), 20, 0)
        .await
        .expect("fts hit after upgrade");
    assert_eq!(fts_hits.len(), 1);
    assert_eq!(fts_hits[0].message.msg_id, "m_v1_1");

    let transfers = upgraded
        .list_file_transfers_for_message("m_v1_2".into())
        .await
        .expect("transfers intact");
    assert_eq!(transfers.len(), 1);
    assert_eq!(transfers[0].file_name, "控规总图_v1.dwg");
    assert!(!transfers[0].has_remote_copy);

    // 3. Exercise v2 tables: extra_json, message_reactions (with tombstone LWW), and custom_stickers.
    upgraded
        .insert_message(
            MessageRecord {
                msg_id: "m_v2_sticker".into(),
                conv_id: "dm:u_alice".into(),
                sender_uid: "u_alice".into(),
                sender_did: "d_alice".into(),
                msg_type: MessageType::Image,
                content: "点赞小猫".into(),
                reply_to_id: None,
                status: MessageStatus::Delivered,
                created_at: 1_765_000_010_000,
                sort_ts: 1_765_000_010_000,
                extra_json: Some(r#"{"kind":"sticker","cas_hash":"deadbeef"}"#.into()),
            },
            None,
        )
        .await
        .expect("insert v2 sticker msg");
    let loaded_sticker_msg = upgraded
        .get_message("m_v2_sticker".into())
        .await
        .expect("get v2 msg")
        .expect("exists");
    assert_eq!(
        loaded_sticker_msg.extra_json.as_deref(),
        Some(r#"{"kind":"sticker","cas_hash":"deadbeef"}"#)
    );

    assert!(
        upgraded
            .upsert_message_reaction(lm_storage::MessageReactionRecord {
                msg_id: "m_v1_1".into(),
                user_id: "u_me".into(),
                emoji: "👍".into(),
                removed: false,
                updated_at: 1_765_000_020_000,
            })
            .await
            .expect("add reaction")
    );
    assert!(
        upgraded
            .has_active_reaction("m_v1_1".into(), "u_me".into(), "👍".into())
            .await
            .expect("active reaction")
    );
    let active_reactions = upgraded
        .list_reactions_for_messages(vec!["m_v1_1".into()])
        .await
        .expect("list reactions");
    assert_eq!(active_reactions.len(), 1);
    assert_eq!(active_reactions[0].emoji, "👍");

    // Stale tombstone MUST NOT overwrite newer active reaction.
    assert!(
        !upgraded
            .upsert_message_reaction(lm_storage::MessageReactionRecord {
                msg_id: "m_v1_1".into(),
                user_id: "u_me".into(),
                emoji: "👍".into(),
                removed: true,
                updated_at: 1_765_000_019_000,
            })
            .await
            .expect("stale tombstone ignored")
    );
    assert!(
        upgraded
            .has_active_reaction("m_v1_1".into(), "u_me".into(), "👍".into())
            .await
            .expect("still active")
    );

    // Newer tombstone removes active reaction, while list_reactions_since still returns it for sync.
    assert!(
        upgraded
            .upsert_message_reaction(lm_storage::MessageReactionRecord {
                msg_id: "m_v1_1".into(),
                user_id: "u_me".into(),
                emoji: "👍".into(),
                removed: true,
                updated_at: 1_765_000_025_000,
            })
            .await
            .expect("newer tombstone")
    );
    assert!(
        upgraded
            .list_reactions_for_messages(vec!["m_v1_1".into()])
            .await
            .expect("empty active")
            .is_empty()
    );
    let sync_reactions = upgraded
        .list_reactions_since(Some("dm:u_alice".into()), 1_765_000_000_000, 100)
        .await
        .expect("sync reactions");
    assert_eq!(sync_reactions.len(), 1);
    assert!(sync_reactions[0].1.removed);

    // Custom stickers CRUD + deduplication + reorder.
    let s1 = upgraded
        .upsert_custom_sticker(lm_storage::CustomStickerRecord {
            sticker_id: "st_1".into(),
            cas_hash: "11".repeat(32),
            name: "收到".into(),
            mime_type: "image/png".into(),
            width: 128,
            height: 128,
            sort_order: 0,
            created_at: 1_765_000_030_000,
        })
        .await
        .expect("insert s1");
    let s2 = upgraded
        .upsert_custom_sticker(lm_storage::CustomStickerRecord {
            sticker_id: "st_2".into(),
            cas_hash: "22".repeat(32),
            name: "加油".into(),
            mime_type: "image/gif".into(),
            width: 140,
            height: 140,
            sort_order: 0,
            created_at: 1_765_000_031_000,
        })
        .await
        .expect("insert s2");
    upgraded
        .reorder_custom_stickers(vec![s2.sticker_id.clone(), s1.sticker_id.clone()])
        .await
        .expect("reorder stickers");
    let listed = upgraded
        .list_custom_stickers()
        .await
        .expect("list stickers");
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].sticker_id, s2.sticker_id);
    assert_eq!(listed[1].sticker_id, s1.sticker_id);
    assert!(
        upgraded
            .delete_custom_sticker(s1.sticker_id.clone())
            .await
            .expect("delete sticker")
    );
    assert_eq!(
        upgraded
            .list_custom_stickers()
            .await
            .expect("after del")
            .len(),
        1
    );

    // 4. Verify merging a legacy v1 `.limes-backup` into a brand-new v2 database succeeds losslessly.
    let tmp_v2 = TestDir::new("v2-target");
    let fresh_v2 = Storage::open(tmp_v2.path()).expect("open fresh v2");
    let report = fresh_v2
        .merge_backup(v1_backup_path, None)
        .await
        .expect("merge v1 backup into v2");
    assert_eq!(report.merged_messages, 2);
    assert_eq!(report.merged_file_transfers, 1);

    let merged_hits = fresh_v2
        .search_messages("抗浮设计".into(), Some("dm:u_alice".into()), 20, 0)
        .await
        .expect("fts after v1 backup merge");
    assert_eq!(merged_hits.len(), 1);
}

#[tokio::test]
async fn workbench_clipboard_fts5_eviction_and_quick_phrases_crud() {
    let tmp = TestDir::new("fix5-workbench");
    let storage = Storage::open(tmp.path()).expect("open storage");

    // 1. Insert clipboard entries: verify CJK + English FTS5 search, deduplication, and pinned retention.
    let pinned_entry = storage
        .upsert_clipboard_entry(
            lm_storage::ClipboardHistoryRecord {
                entry_id: "clip_pin".into(),
                content_kind: lm_storage::ClipboardContentKind::Text,
                text_content: r"\\192.168.10.8\共享图纸\地下室配筋_v3.dwg".into(),
                cas_hash: None,
                content_hash: "h_pin".into(),
                byte_size: 48,
                is_pinned: true,
                created_at: 1000,
                updated_at: 1000,
            },
            3,
        )
        .await
        .expect("insert pinned");
    assert!(pinned_entry.is_pinned);

    for i in 1..=5 {
        storage
            .upsert_clipboard_entry(
                lm_storage::ClipboardHistoryRecord {
                    entry_id: format!("clip_{i}"),
                    content_kind: lm_storage::ClipboardContentKind::Text,
                    text_content: format!("会审纪要第{i}条：结构专业复核 report_v{i}.pdf"),
                    cas_hash: None,
                    content_hash: format!("h_{i}"),
                    byte_size: 64,
                    is_pinned: false,
                    created_at: 2000 + i * 10,
                    updated_at: 2000 + i * 10,
                },
                3,
            )
            .await
            .expect("insert rolling");
    }

    // Cap = 3 non-pinned + 1 pinned = 4 total rows.
    let all_clips = storage
        .list_clipboard_history(None, None, 100)
        .await
        .expect("list all clips");
    assert_eq!(all_clips.len(), 4);
    assert_eq!(all_clips[0].entry_id, "clip_pin");
    assert_eq!(all_clips[1].entry_id, "clip_5");
    assert_eq!(all_clips[2].entry_id, "clip_4");
    assert_eq!(all_clips[3].entry_id, "clip_3");

    // Deduplication by content_hash floats existing item to top instead of creating duplicate.
    let dedup = storage
        .upsert_clipboard_entry(
            lm_storage::ClipboardHistoryRecord {
                entry_id: "clip_3_dup".into(),
                content_kind: lm_storage::ClipboardContentKind::Text,
                text_content: "会审纪要第3条：结构专业复核 report_v3.pdf".into(),
                cas_hash: None,
                content_hash: "h_3".into(),
                byte_size: 64,
                is_pinned: false,
                created_at: 9000,
                updated_at: 9000,
            },
            3,
        )
        .await
        .expect("dedup");
    assert_eq!(dedup.entry_id, "clip_3");
    assert_eq!(dedup.updated_at, 9000);

    // FTS5 CJK + English prefix search works instantaneously.
    let cjk_hits = storage
        .list_clipboard_history(Some("地下室配筋".into()), None, 20)
        .await
        .expect("fts cjk");
    assert_eq!(cjk_hits.len(), 1);
    assert_eq!(cjk_hits[0].entry_id, "clip_pin");

    let eng_hits = storage
        .list_clipboard_history(Some("report_v5".into()), None, 20)
        .await
        .expect("fts eng");
    assert_eq!(eng_hits.len(), 1);
    assert_eq!(eng_hits[0].entry_id, "clip_5");

    // Clear unpinned keeps pinned entry intact.
    let cleared = storage
        .clear_clipboard_history(true)
        .await
        .expect("clear unpinned");
    assert_eq!(cleared, 3);
    assert_eq!(
        storage
            .list_clipboard_history(None, None, 20)
            .await
            .expect("after clear")
            .len(),
        1
    );

    // 2. Quick phrases CRUD, category filtering, usage counter, and search.
    let p1 = storage
        .upsert_quick_phrase(lm_storage::QuickPhraseRecord {
            phrase_id: "qp_1".into(),
            category: "工作路径".into(),
            title: "图纸归档目录".into(),
            content: r"\\192.168.10.5\Projects\2026\施工图终版".into(),
            sort_order: 1,
            use_count: 0,
            created_at: 100,
            updated_at: 100,
        })
        .await
        .expect("upsert qp1");
    assert_eq!(p1.category, "工作路径");

    storage
        .upsert_quick_phrase(lm_storage::QuickPhraseRecord {
            phrase_id: "qp_2".into(),
            category: "标准回复".into(),
            title: "收到核对".into(),
            content: "已收到，正在核对图纸，稍后回复您。".into(),
            sort_order: 2,
            use_count: 0,
            created_at: 200,
            updated_at: 200,
        })
        .await
        .expect("upsert qp2");

    assert!(
        storage
            .increment_quick_phrase_use("qp_2".into(), 300)
            .await
            .expect("inc use")
    );
    let cats = storage
        .list_quick_phrase_categories()
        .await
        .expect("list categories");
    assert_eq!(cats, vec!["工作路径".to_string(), "标准回复".to_string()]);

    let filtered = storage
        .list_quick_phrases(Some("标准回复".into()), Some("核对".into()))
        .await
        .expect("filter phrases");
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].use_count, 1);

    assert!(
        storage
            .delete_quick_phrase("qp_1".into())
            .await
            .expect("delete qp1")
    );
    assert_eq!(
        storage
            .list_quick_phrases(None, None)
            .await
            .expect("list remaining")
            .len(),
        1
    );

    // 3. Message extra_json update & query helper.
    storage
        .upsert_conversation(make_conv("grp:g_cards", ConversationType::Group, "会审群"))
        .await
        .expect("conv");
    storage
        .insert_message(
            make_text_msg("m_card_1", "grp:g_cards", "u_a", "请确认今天下午例会", 5000),
            None,
        )
        .await
        .expect("insert msg");
    assert!(
        storage
            .update_message_extra_json(
                "m_card_1".into(),
                Some(r#"{"kind":"ack_notice","title":"例会","require_ack":true}"#.into()),
            )
            .await
            .expect("update extra_json")
    );
    let with_extra = storage
        .list_messages_with_extra_json(Some("grp:g_cards".into()), 50)
        .await
        .expect("list extra");
    assert_eq!(with_extra.len(), 1);
    assert!(
        with_extra[0]
            .extra_json
            .as_deref()
            .unwrap()
            .contains("ack_notice")
    );
}

#[tokio::test]
async fn fix6_transfer_history_delete_and_bulk_cleanup_preserves_active_and_disk_files() {
    let tmp = TestDir::new("fix6-transfer-cleanup");
    let storage = Storage::open(tmp.path()).expect("open storage");

    let conv_id = "dm:u_li".to_string();
    storage
        .upsert_conversation(make_conv(&conv_id, ConversationType::Dm, "李工"))
        .await
        .expect("conv");
    storage
        .insert_message(
            make_text_msg("m_ft_1", &conv_id, "u_li", "图纸包.zip", 10_000),
            None,
        )
        .await
        .expect("msg");

    let real_file = tmp.path().join("图纸包.zip");
    std::fs::write(&real_file, b"REAL-FILE-MUST-STAY").expect("write real file");
    let real_path = real_file.to_string_lossy().into_owned();

    let states = [
        ("tr_done_1", TransferState::Done, 1001),
        ("tr_done_2", TransferState::Done, 1002),
        ("tr_failed_1", TransferState::Failed, 1003),
        ("tr_canceled_1", TransferState::Canceled, 1004),
        ("tr_active_q", TransferState::Queued, 1005),
        ("tr_active_t", TransferState::Transferring, 1006),
        ("tr_active_p", TransferState::Paused, 1007),
        ("tr_active_m", TransferState::PendingManual, 1008),
    ];

    for (tid, st, ts) in states {
        storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: tid.to_string(),
                msg_id: "m_ft_1".to_string(),
                direction: TransferDirection::Recv,
                peer_did: "dev_li".to_string(),
                file_name: format!("{tid}.zip"),
                rel_path: String::new(),
                total_size: 19,
                chunk_size: 1024,
                blake3_hash: None,
                local_path: real_path.clone(),
                chunk_bitmap: vec![],
                transferred: 19,
                state: st,
                updated_at: ts,
                has_remote_copy: false,
            })
            .await
            .expect("upsert ft");
    }

    // 1. Joined query exposes owning conv_id for jump-to-message.
    let joined = storage
        .list_all_file_transfers_with_conv()
        .await
        .expect("list with conv");
    assert_eq!(joined.len(), 8);
    assert!(
        joined
            .iter()
            .all(|(_, cid)| cid.as_deref() == Some(conv_id.as_str()))
    );

    // 2. Single delete refuses active transfer rows, succeeds on ended row, preserves disk file & message.
    assert!(
        !storage
            .delete_ended_file_transfer("tr_active_t".to_string())
            .await
            .expect("active not deleted")
    );
    assert!(
        storage
            .delete_ended_file_transfer("tr_done_1".to_string())
            .await
            .expect("done deleted")
    );
    assert!(real_file.is_file(), "disk file must never be deleted");
    assert!(
        storage
            .get_message("m_ft_1".to_string())
            .await
            .expect("msg lookup")
            .is_some(),
        "owning chat message must remain intact"
    );

    // 3. Bulk clear failed + canceled skips active and done rows.
    let removed_fc = storage
        .clear_ended_file_transfers(vec![
            TransferState::Failed,
            TransferState::Canceled,
            TransferState::Transferring, // Must be ignored!
        ])
        .await
        .expect("clear failed/canceled");
    assert_eq!(removed_fc, 2);

    // 4. Bulk clear all ended removes remaining done row, keeping all 4 active rows untouched.
    let removed_done = storage
        .clear_ended_file_transfers(vec![
            TransferState::Done,
            TransferState::Failed,
            TransferState::Canceled,
        ])
        .await
        .expect("clear done");
    assert_eq!(removed_done, 1);

    let remaining = storage
        .list_all_file_transfers_with_conv()
        .await
        .expect("remaining");
    assert_eq!(remaining.len(), 4);
    assert!(remaining.iter().all(|(ft, _)| !ft.state.is_ended()));
    assert!(real_file.is_file(), "disk file must still exist on disk");

    // 5. Soft-hide guarantee: chat message cards, media library, search & direct lookup stay intact!
    let for_msg = storage
        .list_file_transfers_for_message("m_ft_1".to_string())
        .await
        .expect("list for msg");
    assert_eq!(
        for_msg.len(),
        8,
        "hidden transfer records must remain linked to owning chat message"
    );
    assert!(for_msg.iter().all(|ft| ft.local_path == real_path));

    let conv_media = storage
        .list_conversation_transfers(conv_id.clone(), 50)
        .await
        .expect("conv media");
    assert_eq!(conv_media.len(), 8);

    let search_hits = storage
        .search_file_transfers("tr_done_1".to_string(), None, 10)
        .await
        .expect("search hidden transfer");
    assert_eq!(search_hits.len(), 1);
    assert_eq!(search_hits[0].0.transfer_id, "tr_done_1");

    let direct = storage
        .get_file_transfer("tr_done_1".to_string())
        .await
        .expect("get hidden transfer")
        .expect("hidden transfer must still exist");
    assert_eq!(direct.local_path, real_path);
}

#[tokio::test]
async fn part_transfer_stale_bitmap_missing_part_enforces_disk_space_check() {
    let tmp = TestDir::new("part-stale-bitmap");
    let final_path = tmp.path().join("big.bin");
    let total_size: u64 = 128 * 1024 * 1024;
    let chunk_size: u32 = 1024 * 1024;
    // Mark every chunk as "already verified" while no `.part` file exists on disk.
    let stale_bitmap = vec![0xFFu8; 16];
    let avail_bytes =
        lm_storage::available_disk_bytes(tmp.path()).expect("query available disk bytes");
    let avail_mb = avail_bytes / (1024 * 1024);
    if avail_mb <= 64 {
        return;
    }
    // Set reserve so `remaining == 0` would pass, but real `remaining == 128 MiB` fails.
    let reserve_mb = avail_mb - 64;
    let res = PartTransferWriter::open_or_resume(
        final_path,
        total_size,
        chunk_size,
        [7u8; 32],
        stale_bitmap,
        reserve_mb,
    );
    assert!(
        matches!(res, Err(StorageError::InsufficientDiskSpace { .. })),
        "stale bitmap must not bypass disk space check when .part is missing"
    );
}

#[tokio::test]
async fn upsert_device_cannot_unrevoke_revoked_device() {
    let tmp = TestDir::new("upsert-device-revoke");
    let storage = Storage::open(tmp.path()).expect("open storage");
    let dev = DeviceRecord {
        device_id: "aa".repeat(32),
        user_id: "bb".repeat(32),
        device_name: "Desktop".to_string(),
        device_type: DeviceKind::Desktop,
        pub_key: vec![1u8; 32],
        dh_pub_key: vec![2u8; 32],
        cert_sig: vec![3u8; 64],
        issued_at: 100,
        is_revoked: true,
        last_seen_at: 100,
    };
    storage
        .upsert_peer(make_peer(&"bb".repeat(32), "Alice", "Dept", false))
        .await
        .expect("insert peer");
    storage
        .upsert_device(dev.clone())
        .await
        .expect("insert revoked");
    let mut stale = dev;
    stale.is_revoked = false;
    stale.last_seen_at = 200;
    storage
        .upsert_device(stale)
        .await
        .expect("upsert stale unrevoked");
    let loaded = storage
        .get_device("aa".repeat(32))
        .await
        .expect("get device")
        .expect("device present");
    assert!(loaded.is_revoked, "revoked flag must be sticky via MAX()");
}

#[tokio::test]
async fn heal_placeholder_file_message_moves_fts_updates_last_msg_and_cleans_ghost_conv() {
    let tmp = TestDir::new("heal-placeholder-msg");
    let storage = Storage::open(tmp.path()).expect("open storage");

    let own_uid = "11".repeat(32);
    let other_did = "22".repeat(32);
    let colleague_uid = "33".repeat(32);
    let ghost_conv = format!("dm:{other_did}");
    let colleague_conv = format!("dm:{colleague_uid}");

    // Seed self (empty with newer timestamp than placeholder) + colleague + ghost conversations.
    storage
        .upsert_conversation(ConversationRecord {
            conv_id: "self".to_string(),
            conv_type: ConversationType::SelfChat,
            title: "文件传输助手".to_string(),
            is_pinned: true,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 9_000,
            is_hidden: false,
        })
        .await
        .expect("upsert self");
    storage
        .upsert_conversation(ConversationRecord {
            conv_id: colleague_conv.clone(),
            conv_type: ConversationType::Dm,
            title: "Bob".to_string(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 0,
            is_hidden: false,
        })
        .await
        .expect("upsert colleague conv");
    storage
        .upsert_conversation(ConversationRecord {
            conv_id: ghost_conv.clone(),
            conv_type: ConversationType::Dm,
            title: other_did[..12].to_string(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 0,
            is_hidden: false,
        })
        .await
        .expect("upsert ghost conv");

    // Two placeholder messages inside `dm:<other_did>` plus one normal colleague message.
    let msg1 = MessageRecord {
        msg_id: "msg_heal_1".to_string(),
        conv_id: ghost_conv.clone(),
        sender_uid: other_did.clone(),
        sender_did: other_did.clone(),
        msg_type: MessageType::File,
        content: "年度预算终版.xlsx".to_string(),
        reply_to_id: None,
        status: MessageStatus::Delivered,
        created_at: 2_000,
        sort_ts: 2_000,
        extra_json: None,
    };
    let msg2 = MessageRecord {
        msg_id: "msg_heal_2".to_string(),
        conv_id: ghost_conv.clone(),
        sender_uid: other_did.clone(),
        sender_did: other_did.clone(),
        msg_type: MessageType::File,
        content: "设计评审纪要.pdf".to_string(),
        reply_to_id: None,
        status: MessageStatus::Delivered,
        created_at: 1_500,
        sort_ts: 1_500,
        extra_json: None,
    };
    let msg_normal = MessageRecord {
        msg_id: "msg_normal".to_string(),
        conv_id: colleague_conv.clone(),
        sender_uid: colleague_uid.clone(),
        sender_did: "44".repeat(32),
        msg_type: MessageType::File,
        content: "合同.pdf".to_string(),
        reply_to_id: None,
        status: MessageStatus::Delivered,
        created_at: 3_000,
        sort_ts: 3_000,
        extra_json: None,
    };
    storage
        .insert_message(msg1, Some("年度预算终版.xlsx".to_string()))
        .await
        .expect("insert msg1");
    storage
        .insert_message(msg2, Some("设计评审纪要.pdf".to_string()))
        .await
        .expect("insert msg2");
    storage
        .insert_message(msg_normal, Some("合同.pdf".to_string()))
        .await
        .expect("insert msg_normal");

    storage
        .upsert_file_transfer(FileTransferRecord {
            transfer_id: "tf_heal_1".to_string(),
            msg_id: "msg_heal_1".to_string(),
            direction: TransferDirection::Recv,
            peer_did: other_did.clone(),
            file_name: "年度预算终版.xlsx".to_string(),
            rel_path: String::new(),
            total_size: 1024,
            chunk_size: 65536,
            blake3_hash: Some("55".repeat(32)),
            local_path: "D:/Recv/年度预算终版.xlsx".to_string(),
            chunk_bitmap: Vec::new(),
            transferred: 1024,
            state: TransferState::Done,
            updated_at: 2_000,
            has_remote_copy: false,
        })
        .await
        .expect("upsert tf1");

    // 1. Heal msg1 first: ghost conv still has msg2, so ghost conv stays and updates last_msg_id.
    assert!(
        storage
            .heal_placeholder_file_message(
                "msg_heal_1".to_string(),
                "self".to_string(),
                own_uid.clone(),
            )
            .await
            .expect("heal msg1")
    );
    let healed1 = storage
        .get_message("msg_heal_1".to_string())
        .await
        .expect("get msg1")
        .expect("msg1 exists");
    assert_eq!(healed1.conv_id, "self");
    assert_eq!(healed1.sender_uid, own_uid);

    let self_conv = storage
        .get_conversation("self".to_string())
        .await
        .expect("get self")
        .expect("self exists");
    assert_eq!(self_conv.last_msg_id.as_deref(), Some("msg_heal_1"));
    assert_eq!(self_conv.last_msg_at, 2_000);

    let ghost_after_first = storage
        .get_conversation(ghost_conv.clone())
        .await
        .expect("get ghost")
        .expect("ghost still has msg2");
    assert_eq!(ghost_after_first.last_msg_id.as_deref(), Some("msg_heal_2"));
    assert_eq!(ghost_after_first.last_msg_at, 1_500);

    // FTS index moved to `self` and no longer matches `ghost_conv`.
    let hits_self = storage
        .search_messages("年度预算".to_string(), Some("self".to_string()), 10, 0)
        .await
        .expect("search self");
    assert_eq!(hits_self.len(), 1);
    assert_eq!(hits_self[0].message.msg_id, "msg_heal_1");
    let hits_ghost = storage
        .search_messages("年度预算".to_string(), Some(ghost_conv.clone()), 10, 0)
        .await
        .expect("search ghost");
    assert!(hits_ghost.is_empty());

    // Linked file_transfers row stays intact.
    assert!(
        storage
            .get_file_transfer("tf_heal_1".to_string())
            .await
            .expect("get tf1")
            .is_some()
    );

    // 2. Heal msg2: ghost conv becomes empty and MUST be deleted; self keeps newer msg_heal_1.
    assert!(
        storage
            .heal_placeholder_file_message(
                "msg_heal_2".to_string(),
                "self".to_string(),
                own_uid.clone(),
            )
            .await
            .expect("heal msg2")
    );
    assert!(
        storage
            .get_conversation(ghost_conv)
            .await
            .expect("query ghost")
            .is_none(),
        "empty placeholder dm:<peer_did> conversation must be deleted"
    );
    let self_conv_after = storage
        .get_conversation("self".to_string())
        .await
        .expect("get self after")
        .expect("self exists");
    assert_eq!(self_conv_after.last_msg_id.as_deref(), Some("msg_heal_1"));
    assert_eq!(self_conv_after.last_msg_at, 2_000);

    // 3. Idempotent on already-healed message and no-op on normal colleague DM message.
    assert!(
        !storage
            .heal_placeholder_file_message(
                "msg_heal_1".to_string(),
                "self".to_string(),
                own_uid.clone(),
            )
            .await
            .expect("re-heal msg1")
    );
    assert!(
        !storage
            .heal_placeholder_file_message("msg_normal".to_string(), "self".to_string(), own_uid,)
            .await
            .expect("non-placeholder msg")
    );
    let still_colleague = storage
        .get_message("msg_normal".to_string())
        .await
        .expect("get msg_normal")
        .expect("msg_normal exists");
    assert_eq!(still_colleague.conv_id, colleague_conv);
    assert_eq!(still_colleague.sender_uid, colleague_uid);
}

#[tokio::test]
async fn heal_placeholder_file_message_unhides_hidden_target_conversation() {
    let tmp = TestDir::new("heal-placeholder-unhide");
    let storage = Storage::open(tmp.path()).expect("open storage");

    let colleague_uid = "33".repeat(32);
    let colleague_did = "44".repeat(32);
    let ghost_conv = format!("dm:{colleague_did}");
    let target_conv = format!("dm:{colleague_uid}");

    // Case 1: Target conversation is hidden with an older last_msg_at (<= healed sort_ts).
    storage
        .upsert_conversation(ConversationRecord {
            conv_id: target_conv.clone(),
            conv_type: ConversationType::Dm,
            title: "Bob".to_string(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 1_000,
            is_hidden: true,
        })
        .await
        .expect("upsert hidden target");
    storage
        .upsert_conversation(ConversationRecord {
            conv_id: ghost_conv.clone(),
            conv_type: ConversationType::Dm,
            title: colleague_did[..12].to_string(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 0,
            is_hidden: false,
        })
        .await
        .expect("upsert ghost");
    storage
        .insert_message(
            MessageRecord {
                msg_id: "msg_unhide_1".to_string(),
                conv_id: ghost_conv.clone(),
                sender_uid: colleague_did.clone(),
                sender_did: colleague_did.clone(),
                msg_type: MessageType::File,
                content: "photo.png".to_string(),
                reply_to_id: None,
                status: MessageStatus::Delivered,
                created_at: 2_000,
                sort_ts: 2_000,
                extra_json: None,
            },
            Some("photo.png".to_string()),
        )
        .await
        .expect("insert placeholder 1");
    assert!(
        storage
            .heal_placeholder_file_message(
                "msg_unhide_1".to_string(),
                target_conv.clone(),
                colleague_uid.clone(),
            )
            .await
            .expect("heal 1")
    );
    let after1 = storage
        .get_conversation(target_conv.clone())
        .await
        .expect("get target 1")
        .expect("target 1 exists");
    assert!(!after1.is_hidden, "healed message must unhide target conv");
    assert_eq!(after1.last_msg_id.as_deref(), Some("msg_unhide_1"));
    assert_eq!(after1.last_msg_at, 2_000);

    // Case 2: Target conversation is hidden with a NEWER last_msg_at (> healed sort_ts).
    // Healing must still unhide it without regressing last_msg_id/last_msg_at.
    storage
        .upsert_conversation(ConversationRecord {
            conv_id: target_conv.clone(),
            conv_type: ConversationType::Dm,
            title: "Bob".to_string(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: Some("msg_newer".to_string()),
            last_msg_at: 9_000,
            is_hidden: true,
        })
        .await
        .expect("re-hide target with newer timestamp");
    storage
        .upsert_conversation(ConversationRecord {
            conv_id: ghost_conv.clone(),
            conv_type: ConversationType::Dm,
            title: colleague_did[..12].to_string(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 0,
            is_hidden: false,
        })
        .await
        .expect("re-upsert ghost");
    storage
        .insert_message(
            MessageRecord {
                msg_id: "msg_unhide_2".to_string(),
                conv_id: ghost_conv,
                sender_uid: colleague_did.clone(),
                sender_did: colleague_did,
                msg_type: MessageType::File,
                content: "photo2.png".to_string(),
                reply_to_id: None,
                status: MessageStatus::Delivered,
                created_at: 3_000,
                sort_ts: 3_000,
                extra_json: None,
            },
            Some("photo2.png".to_string()),
        )
        .await
        .expect("insert placeholder 2");
    assert!(
        storage
            .heal_placeholder_file_message(
                "msg_unhide_2".to_string(),
                target_conv.clone(),
                colleague_uid,
            )
            .await
            .expect("heal 2")
    );
    let after2 = storage
        .get_conversation(target_conv)
        .await
        .expect("get target 2")
        .expect("target 2 exists");
    assert!(
        !after2.is_hidden,
        "healed message must unhide even when target last_msg_at is newer"
    );
    assert_eq!(after2.last_msg_id.as_deref(), Some("msg_newer"));
    assert_eq!(after2.last_msg_at, 9_000);
}

#[tokio::test]
async fn schema_v2_to_v3_upgrade_backup_and_has_remote_copy_mappings() {
    let tmp_v2 = TestDir::new("v2-upgrade-v3");
    let layout = lm_storage::DataDirLayout::new(tmp_v2.path());
    layout.ensure_dirs().expect("ensure dirs");
    let db_path = layout.db_path();
    let sample_file = tmp_v2.path().join("sent_report.pdf");
    let payload = b"remote-copy-test-payload";
    std::fs::write(&sample_file, payload).expect("write sample file");
    let sample_hash = blake3::hash(payload).to_hex().to_string();
    let sample_path_str = sample_file.to_string_lossy().into_owned();

    // 1. Construct an authentic Schema v2 SQLite database (without `has_remote_copy`).
    {
        let conn = rusqlite::Connection::open(&db_path).expect("open raw v2 db");
        lm_storage::db::apply_writer_pragmas(&conn).expect("pragmas");
        conn.execute_batch(lm_storage::MIGRATIONS[0].1)
            .expect("apply 0001_init.sql");
        conn.execute_batch(lm_storage::MIGRATIONS[1].1)
            .expect("apply 0002_social_and_workbench.sql");
        conn.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (1, 1765000000000)",
            [],
        )
        .expect("record v1");
        conn.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (2, 1765000001000)",
            [],
        )
        .expect("record v2");
        conn.execute(
            "INSERT INTO conversations (conv_id, conv_type, title, last_msg_id, last_msg_at)
             VALUES ('dm:u_bob', 'dm', 'Bob', 'm_send_1', 1765000003000)",
            [],
        )
        .expect("insert conv");
        conn.execute(
            "INSERT INTO messages (msg_id, conv_id, sender_uid, sender_did, msg_type, content, status, created_at)
             VALUES ('m_send_1', 'dm:u_bob', 'u_me', 'd_me', 'file', 'sent_report.pdf', 'delivered', 1765000002000)",
            [],
        )
        .expect("insert send msg");
        conn.execute(
            "INSERT INTO messages (msg_id, conv_id, sender_uid, sender_did, msg_type, content, status, created_at)
             VALUES ('m_recv_1', 'dm:u_bob', 'u_bob', 'd_bob', 'file', 'recv_note.txt', 'delivered', 1765000003000)",
            [],
        )
        .expect("insert recv msg");
        conn.execute(
            "INSERT INTO file_transfers (
                transfer_id, msg_id, direction, peer_did, file_name, rel_path,
                total_size, chunk_size, blake3_hash, local_path, transferred, state, updated_at
             ) VALUES (
                'tr_send_1', 'm_send_1', 'send', 'd_bob', 'sent_report.pdf', '',
                ?1, 1048576, ?2, ?3, ?1, 'done', 1765000002000
             )",
            rusqlite::params![payload.len() as i64, sample_hash, sample_path_str],
        )
        .expect("insert v2 send transfer");
        conn.execute(
            "INSERT INTO file_transfers (
                transfer_id, msg_id, direction, peer_did, file_name, rel_path,
                total_size, chunk_size, blake3_hash, local_path, transferred, state, updated_at
             ) VALUES (
                'tr_recv_1', 'm_recv_1', 'recv', 'd_bob', 'recv_note.txt', '',
                128, 1048576, 'aa', 'D:\\Recv\\recv_note.txt', 0, 'paused', 1765000003000
             )",
            [],
        )
        .expect("insert v2 recv transfer");
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .expect("checkpoint v2");
    }

    // 2. Opening with Storage::open creates `limes.db.v2.bak` and migrates losslessly to v3.
    let upgraded = Storage::open(tmp_v2.path()).expect("upgrade v2 -> v3");
    let bak_v2 = lm_storage::pre_migration_backup_path(&db_path, 2);
    assert!(
        bak_v2.is_file(),
        "automatic pre-migration backup limes.db.v2.bak must exist"
    );
    {
        let bak_conn = rusqlite::Connection::open(&bak_v2).expect("open v2 bak");
        let bak_ver: i64 = bak_conn
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                r.get(0)
            })
            .expect("bak version");
        assert_eq!(bak_ver, 2);
    }

    let cur_ver: i64 = upgraded
        .db()
        .with_reader(|conn| {
            Ok(
                conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .expect("cur version");
    assert_eq!(cur_ver, 7);
    assert_eq!(cur_ver, LATEST_SCHEMA_VERSION);

    let send_before = upgraded
        .get_file_transfer("tr_send_1".into())
        .await
        .expect("get send")
        .expect("exists");
    assert!(!send_before.has_remote_copy);

    // 3. mark_transfer_has_remote_copy rejects recv rows and missing rows, transitions send 0 -> 1 once.
    assert!(
        !upgraded
            .mark_transfer_has_remote_copy("tr_recv_1".into(), 1_765_000_010_000)
            .await
            .expect("mark recv ignored")
    );
    assert!(
        !upgraded
            .mark_transfer_has_remote_copy("tr_missing".into(), 1_765_000_010_000)
            .await
            .expect("mark missing ignored")
    );
    assert!(
        upgraded
            .mark_transfer_has_remote_copy("tr_send_1".into(), 1_765_000_010_000)
            .await
            .expect("mark send 0 -> 1")
    );
    assert!(
        !upgraded
            .mark_transfer_has_remote_copy("tr_send_1".into(), 1_765_000_020_000)
            .await
            .expect("repeat mark is no-op")
    );

    // Upserting with has_remote_copy=false MUST NOT regress an existing true flag.
    let mut stale_upsert = send_before.clone();
    stale_upsert.has_remote_copy = false;
    stale_upsert.updated_at = 1_765_000_011_000;
    upgraded
        .upsert_file_transfer(stale_upsert)
        .await
        .expect("upsert stale false");

    // 4. Verify EVERY file_transfers query maps `has_remote_copy` and shifted join columns cleanly.
    assert!(
        upgraded
            .get_file_transfer("tr_send_1".into())
            .await
            .unwrap()
            .unwrap()
            .has_remote_copy
    );
    let for_msg = upgraded
        .list_file_transfers_for_message("m_send_1".into())
        .await
        .unwrap();
    assert!(for_msg[0].has_remote_copy);
    let by_state = upgraded
        .list_file_transfers_by_state(vec![TransferState::Done])
        .await
        .unwrap();
    assert!(by_state[0].has_remote_copy);
    let with_conv = upgraded.list_all_file_transfers_with_conv().await.unwrap();
    let (send_wc, conv_id) = with_conv
        .iter()
        .find(|(ft, _)| ft.transfer_id == "tr_send_1")
        .unwrap();
    assert!(send_wc.has_remote_copy);
    assert_eq!(conv_id.as_deref(), Some("dm:u_bob"));
    let conv_tx = upgraded
        .list_conversation_transfers("dm:u_bob".into(), 10)
        .await
        .unwrap();
    let (send_ct, created_at, sender_uid) = conv_tx
        .iter()
        .find(|(ft, _, _)| ft.transfer_id == "tr_send_1")
        .unwrap();
    assert!(send_ct.has_remote_copy);
    assert_eq!(*created_at, 1_765_000_002_000);
    assert_eq!(sender_uid, "u_me");
    let searched_scoped = upgraded
        .search_file_transfers("sent_report".into(), Some("dm:u_bob".into()), 10)
        .await
        .unwrap();
    assert!(searched_scoped[0].0.has_remote_copy);
    assert_eq!(searched_scoped[0].1, "dm:u_bob");
    assert_eq!(searched_scoped[0].2, 1_765_000_002_000);
    let searched_global = upgraded
        .search_file_transfers("sent_report".into(), None, 10)
        .await
        .unwrap();
    assert!(searched_global[0].0.has_remote_copy);
    assert_eq!(searched_global[0].1, "dm:u_bob");
    let media_rows = upgraded
        .query_media_transfers(lm_storage::MediaQuery {
            conv_id: Some("dm:u_bob".into()),
            limit: 10,
            ..Default::default()
        })
        .await
        .unwrap();
    let send_media = media_rows
        .iter()
        .find(|r| r.transfer.transfer_id == "tr_send_1")
        .unwrap();
    assert!(send_media.transfer.has_remote_copy);
    assert_eq!(send_media.conv_id, "dm:u_bob");
    assert_eq!(send_media.sender_uid, "u_me");
    let instant = upgraded
        .find_verified_instant_match(sample_hash, payload.len() as u64)
        .await
        .unwrap()
        .unwrap();
    assert!(instant.has_remote_copy);
    assert!(
        upgraded
            .find_resumable_transfer("aa".into(), 128, 1_048_576)
            .await
            .unwrap()
            .is_none()
    );

    // 5. Verify backup export & merge propagates has_remote_copy=1 onto an existing send row with 0.
    let backup_path = tmp_v2.path().join("with_remote_copy.limes-backup");
    upgraded
        .export_backup(
            backup_path.clone(),
            lm_storage::BackupExportOptions {
                include_identity_key: false,
                passphrase: None,
            },
        )
        .await
        .expect("export backup");

    let tmp_target = TestDir::new("v3-merge-target");
    let target = Storage::open(tmp_target.path()).expect("open target");
    target
        .merge_backup(backup_path.clone(), None)
        .await
        .expect("initial merge");
    assert!(
        target
            .get_file_transfer("tr_send_1".into())
            .await
            .unwrap()
            .unwrap()
            .has_remote_copy
    );
    // Reset target row back to 0 to verify re-merge propagates 1 without double-counting inserts.
    target
        .db()
        .with_writer(|conn| {
            conn.execute(
                "UPDATE file_transfers SET has_remote_copy = 0 WHERE transfer_id = 'tr_send_1'",
                [],
            )?;
            Ok(())
        })
        .expect("reset flag");
    let remerge = target
        .merge_backup(backup_path, None)
        .await
        .expect("remerge");
    assert_eq!(remerge.merged_file_transfers, 0);
    assert!(
        target
            .get_file_transfer("tr_send_1".into())
            .await
            .unwrap()
            .unwrap()
            .has_remote_copy
    );
}

#[tokio::test]
async fn schema_v3_to_v4_migration_and_sort_ts_ordering() {
    let tmp_v3 = TestDir::new("migrate-v3-v4");
    let db_path = tmp_v3.path().join("limes.db");
    let base_ts = 1_766_000_000_000i64;

    // 1. Construct a genuine schema v3 database with historical messages and no `sort_ts` column.
    {
        let conn = rusqlite::Connection::open(&db_path).expect("create v3 db");
        lm_storage::db::apply_writer_pragmas(&conn).expect("pragmas");
        conn.execute_batch(lm_storage::MIGRATIONS[0].1)
            .expect("apply 0001_init.sql");
        conn.execute_batch(lm_storage::MIGRATIONS[1].1)
            .expect("apply 0002_social_and_workbench.sql");
        conn.execute_batch(lm_storage::MIGRATIONS[2].1)
            .expect("apply 0003_file_transfer_remote_copy.sql");
        for ver in 1..=3i64 {
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                rusqlite::params![ver, base_ts + ver],
            )
            .expect("record migration");
        }
        conn.execute(
            "INSERT INTO conversations (conv_id, conv_type, title, last_msg_id, last_msg_at)
             VALUES ('dm:u_peer', 'dm', 'Peer', 'm_hist_2', ?1)",
            rusqlite::params![base_ts + 2_000],
        )
        .expect("insert conv");
        conn.execute(
            "INSERT INTO messages (msg_id, conv_id, sender_uid, sender_did, msg_type, content, status, created_at)
             VALUES ('m_hist_1', 'dm:u_peer', 'u_me', 'd_me', 'text', '历史消息 1', 'delivered', ?1)",
            rusqlite::params![base_ts + 1_000],
        )
        .expect("insert hist 1");
        conn.execute(
            "INSERT INTO messages (msg_id, conv_id, sender_uid, sender_did, msg_type, content, status, created_at)
             VALUES ('m_hist_2', 'dm:u_peer', 'u_peer', 'd_peer', 'text', '历史消息 2', 'delivered', ?1)",
            rusqlite::params![base_ts + 2_000],
        )
        .expect("insert hist 2");
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .expect("checkpoint v3");
    }

    // 2. Opening with Storage::open creates `limes.db.v3.bak` and migrates losslessly to v4.
    let storage = Storage::open(tmp_v3.path()).expect("upgrade v3 -> v4");
    let bak_v3 = lm_storage::pre_migration_backup_path(&db_path, 3);
    assert!(bak_v3.is_file(), "expected pre-migration backup v3.bak");

    let (ver, has_sort_idx): (i64, bool) = storage
        .db()
        .with_reader(|conn| {
            let ver: i64 =
                conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                    r.get(0)
                })?;
            let idx_count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_msg_conv_sort'",
                [],
                |r| r.get(0),
            )?;
            Ok((ver, idx_count == 1))
        })
        .expect("verify schema v4");
    assert_eq!(ver, 7);
    assert_eq!(ver, LATEST_SCHEMA_VERSION);
    assert!(has_sort_idx, "idx_msg_conv_sort index must exist");

    // Historical rows must keep original timestamps as both `created_at` and backfilled `sort_ts`.
    let mut hist = storage
        .list_messages("dm:u_peer".into(), None, 50)
        .await
        .expect("list hist");
    hist.reverse();
    assert_eq!(
        hist.iter().map(|m| m.msg_id.as_str()).collect::<Vec<_>>(),
        vec!["m_hist_1", "m_hist_2"]
    );
    assert_eq!(hist[0].sort_ts, base_ts + 1_000);
    assert_eq!(hist[1].sort_ts, base_ts + 2_000);

    // 3. Simulate peer clock running 5 minutes (300_000 ms) behind local clock while alternating:
    //    M1 (self, T+10s) -> M2 (peer, T-290s) -> M3 (self, T+20s) -> M4 (peer, T-280s).
    let now_base = base_ts + 600_000;
    let m1 = MessageRecord {
        msg_id: "m1_self".into(),
        conv_id: "dm:u_peer".into(),
        sender_uid: "u_me".into(),
        sender_did: "d_me".into(),
        msg_type: MessageType::Text,
        content: "M1 我方".into(),
        reply_to_id: None,
        status: MessageStatus::Sent,
        created_at: now_base + 10_000,
        sort_ts: now_base + 10_000,
        extra_json: None,
    };
    let m2 = MessageRecord {
        msg_id: "m2_peer".into(),
        conv_id: "dm:u_peer".into(),
        sender_uid: "u_peer".into(),
        sender_did: "d_peer".into(),
        msg_type: MessageType::Text,
        content: "M2 对方(慢5分钟)".into(),
        reply_to_id: None,
        status: MessageStatus::Delivered,
        created_at: now_base - 290_000,
        sort_ts: now_base - 290_000,
        extra_json: None,
    };
    let m3 = MessageRecord {
        msg_id: "m3_self".into(),
        conv_id: "dm:u_peer".into(),
        sender_uid: "u_me".into(),
        sender_did: "d_me".into(),
        msg_type: MessageType::Text,
        content: "M3 我方".into(),
        reply_to_id: None,
        status: MessageStatus::Sent,
        created_at: now_base + 20_000,
        sort_ts: now_base + 20_000,
        extra_json: None,
    };
    let m4 = MessageRecord {
        msg_id: "m4_peer".into(),
        conv_id: "dm:u_peer".into(),
        sender_uid: "u_peer".into(),
        sender_did: "d_peer".into(),
        msg_type: MessageType::Text,
        content: "M4 对方(慢5分钟)".into(),
        reply_to_id: None,
        status: MessageStatus::Delivered,
        created_at: now_base - 280_000,
        sort_ts: now_base - 280_000,
        extra_json: None,
    };

    let s1 = storage
        .insert_message_monotonic(m1, None)
        .await
        .expect("insert m1")
        .expect("m1 inserted");
    let s2 = storage
        .insert_message_monotonic(m2, None)
        .await
        .expect("insert m2")
        .expect("m2 inserted");
    let s3 = storage
        .insert_message_monotonic(m3, None)
        .await
        .expect("insert m3")
        .expect("m3 inserted");
    let s4 = storage
        .insert_message_monotonic(m4, None)
        .await
        .expect("insert m4")
        .expect("m4 inserted");

    assert!(
        s1 < s2 && s2 < s3 && s3 < s4,
        "sort_ts must strictly increase"
    );

    let mut ordered = storage
        .list_messages("dm:u_peer".into(), None, 4)
        .await
        .expect("list latest 4");
    ordered.reverse();
    assert_eq!(
        ordered
            .iter()
            .map(|m| m.msg_id.as_str())
            .collect::<Vec<_>>(),
        vec!["m1_self", "m2_peer", "m3_self", "m4_peer"]
    );
    // Raw origin timestamps remain untouched for SyncBatch compatibility.
    assert_eq!(ordered[1].created_at, now_base - 290_000);
    assert_eq!(ordered[3].created_at, now_base - 280_000);

    // Conversation preview & ordering must advance to M4 even though M4.created_at is 5 minutes behind.
    let conv = storage
        .get_conversation("dm:u_peer".into())
        .await
        .expect("get conv")
        .expect("conv exists");
    assert_eq!(conv.last_msg_id.as_deref(), Some("m4_peer"));
    assert_eq!(conv.last_msg_at, s4);

    // Pagination `before_ts` compares `sort_ts`.
    let page_before_m3 = storage
        .list_messages("dm:u_peer".into(), Some(s3), 2)
        .await
        .expect("page before m3");
    assert_eq!(
        page_before_m3
            .iter()
            .map(|m| m.msg_id.as_str())
            .collect::<Vec<_>>(),
        vec!["m2_peer", "m1_self"]
    );

    // `list_messages_around` returns ascending `sort_ts` order.
    let around_m2 = storage
        .list_messages_around("dm:u_peer".into(), s2, 2, 2)
        .await
        .expect("around m2");
    assert_eq!(
        around_m2
            .iter()
            .map(|m| m.msg_id.as_str())
            .collect::<Vec<_>>(),
        vec!["m1_self", "m2_peer", "m3_self", "m4_peer"]
    );

    // `list_messages_since` continues using raw `created_at` so SyncBatch cursors stay compatible.
    let since_raw = storage
        .list_messages_since("dm:u_peer".into(), now_base - 295_000, 50)
        .await
        .expect("since raw");
    assert_eq!(
        since_raw
            .iter()
            .map(|m| m.msg_id.as_str())
            .collect::<Vec<_>>(),
        vec!["m2_peer", "m4_peer", "m1_self", "m3_self"]
    );

    assert_eq!(
        storage
            .get_conversation_max_sort_ts("dm:u_peer".into())
            .await
            .expect("max sort_ts"),
        Some(s4)
    );
}

#[tokio::test]
async fn schema_v4_to_v5_hidden_conversations_auto_unhide_and_clear_keeps_group() {
    let tmp_v4 = TestDir::new("migrate-v4-v5");
    let db_path = tmp_v4.path().join("limes.db");
    let base_ts = 1_766_100_000_000i64;
    let downloaded_file = tmp_v4.path().join("keep_me.pdf");
    std::fs::write(&downloaded_file, b"keep-local-file-bytes").expect("write downloaded file");

    // 1. Construct an authentic Schema v4 DB (without `conversations.is_hidden`).
    {
        let conn = rusqlite::Connection::open(&db_path).expect("create v4 db");
        lm_storage::db::apply_writer_pragmas(&conn).expect("pragmas");
        for i in 0..4usize {
            conn.execute_batch(lm_storage::MIGRATIONS[i].1)
                .expect("apply v1..v4 migration");
        }
        for ver in 1..=4i64 {
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                rusqlite::params![ver, base_ts + ver],
            )
            .expect("record v4 migration");
        }
        conn.execute(
            "INSERT INTO conversations (conv_id, conv_type, title, unread_count, last_msg_id, last_msg_at)
             VALUES ('grp:g_keep', 'group', '工程评审群', 3, 'm_grp_1', ?1)",
            rusqlite::params![base_ts + 10_000],
        )
        .expect("insert v4 group conv");
        conn.execute(
            "INSERT INTO groups (group_id, conv_id, owner_uid, member_version, announcement, announcement_at, updated_at)
             VALUES ('g_keep', 'grp:g_keep', 'u_owner', 2, '周五提交终稿', ?1, ?1)",
            rusqlite::params![base_ts + 5_000],
        )
        .expect("insert v4 group");
        conn.execute(
            "INSERT INTO group_members (group_id, user_id, role, joined_at)
             VALUES ('g_keep', 'u_owner', 'owner', ?1), ('g_keep', 'u_member', 'member', ?1)",
            rusqlite::params![base_ts + 5_000],
        )
        .expect("insert v4 group members");
        conn.execute(
            "INSERT INTO messages (msg_id, conv_id, sender_uid, sender_did, msg_type, content, status, created_at, sort_ts)
             VALUES ('m_grp_1', 'grp:g_keep', 'u_owner', 'd_owner', 'text', '欢迎进入工程评审群', 'delivered', ?1, ?1)",
            rusqlite::params![base_ts + 10_000],
        )
        .expect("insert v4 message");
        conn.execute(
            "INSERT INTO drafts (conv_id, content, updated_at)
             VALUES ('grp:g_keep', '草稿待发送', ?1)",
            rusqlite::params![base_ts + 11_000],
        )
        .expect("insert v4 draft");
        conn.execute(
            "INSERT INTO file_transfers (
                transfer_id, msg_id, direction, peer_did, file_name, rel_path,
                total_size, chunk_size, blake3_hash, local_path, transferred, state, updated_at, has_remote_copy
             ) VALUES (
                'tr_grp_1', 'm_grp_1', 'recv', 'd_owner', 'keep_me.pdf', '',
                21, 1048576, 'aa', ?1, 21, 'done', ?2, 0
             )",
            rusqlite::params![downloaded_file.to_string_lossy().into_owned(), base_ts + 10_000],
        )
        .expect("insert v4 transfer");
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .expect("checkpoint v4");
    }

    // 2. Open with Storage::open -> creates `limes.db.v4.bak` and migrates losslessly to v5.
    let storage = Storage::open(tmp_v4.path()).expect("upgrade v4 -> v5");
    assert!(lm_storage::pre_migration_backup_path(&db_path, 4).is_file());
    let ver: i64 = storage
        .db()
        .with_reader(|conn| {
            Ok(
                conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .expect("read schema version");
    assert_eq!(ver, 7);
    assert_eq!(ver, LATEST_SCHEMA_VERSION);

    let conv_initial = storage
        .get_conversation("grp:g_keep".into())
        .await
        .expect("get conv")
        .expect("exists");
    assert!(!conv_initial.is_hidden);
    assert_eq!(conv_initial.unread_count, 3);

    // 3. Hide conversation: zeroes unread, omits from list_conversations, keeps messages/group/members/draft.
    assert!(
        storage
            .set_conversation_hidden("grp:g_keep".into(), true)
            .await
            .expect("hide group")
    );
    let hidden = storage
        .get_conversation("grp:g_keep".into())
        .await
        .expect("get hidden")
        .expect("still exists");
    assert!(hidden.is_hidden);
    assert_eq!(hidden.unread_count, 0);
    assert!(
        storage
            .list_conversations()
            .await
            .expect("visible list")
            .is_empty()
    );
    assert_eq!(
        storage
            .list_all_conversations()
            .await
            .expect("all list")
            .len(),
        1
    );
    assert_eq!(
        storage
            .list_messages("grp:g_keep".into(), None, 10)
            .await
            .expect("msgs preserved")
            .len(),
        1
    );
    assert!(storage.get_group("g_keep".into()).await.unwrap().is_some());
    assert_eq!(
        storage
            .list_group_members("g_keep".into())
            .await
            .unwrap()
            .len(),
        2
    );

    // Duplicate msg_id must NOT unhide the conversation.
    assert!(
        !storage
            .insert_message(
                make_text_msg("m_grp_1", "grp:g_keep", "u_owner", "dup", base_ts + 10_000),
                None,
            )
            .await
            .expect("dup insert")
    );
    assert!(
        storage
            .get_conversation("grp:g_keep".into())
            .await
            .unwrap()
            .unwrap()
            .is_hidden
    );

    // 4. Backup export & merge must preserve `is_hidden = true`.
    let backup_path = tmp_v4.path().join("v5_hidden.limes-backup");
    storage
        .export_backup(
            backup_path.clone(),
            BackupExportOptions {
                include_identity_key: false,
                passphrase: None,
            },
        )
        .await
        .expect("export v5 backup");
    let tmp_merge = TestDir::new("v5-merge-target");
    let target = Storage::open(tmp_merge.path()).expect("open merge target");
    target
        .merge_backup(backup_path, None)
        .await
        .expect("merge v5 backup");
    let merged_conv = target
        .get_conversation("grp:g_keep".into())
        .await
        .expect("get merged conv")
        .expect("merged conv exists");
    assert!(merged_conv.is_hidden);
    assert!(target.list_conversations().await.unwrap().is_empty());
    assert_eq!(target.list_all_conversations().await.unwrap().len(), 1);

    // 5. Auto-unhide on insert_message (even with older sort_ts than last_msg_at),
    //    insert_message_monotonic, and insert_messages_batch.
    assert!(
        storage
            .insert_message(
                make_text_msg(
                    "m_grp_old",
                    "grp:g_keep",
                    "u_member",
                    "补发旧消息",
                    base_ts + 1_000
                ),
                None,
            )
            .await
            .expect("insert older msg")
    );
    let after_old = storage
        .get_conversation("grp:g_keep".into())
        .await
        .unwrap()
        .unwrap();
    assert!(!after_old.is_hidden);
    assert_eq!(after_old.last_msg_id.as_deref(), Some("m_grp_1"));

    storage
        .set_conversation_hidden("grp:g_keep".into(), true)
        .await
        .unwrap();
    assert!(
        storage
            .insert_message_monotonic(
                make_text_msg(
                    "m_grp_mono",
                    "grp:g_keep",
                    "u_member",
                    "新单调消息",
                    base_ts + 12_000
                ),
                None,
            )
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        !storage
            .get_conversation("grp:g_keep".into())
            .await
            .unwrap()
            .unwrap()
            .is_hidden
    );

    storage
        .set_conversation_hidden("grp:g_keep".into(), true)
        .await
        .unwrap();
    assert_eq!(
        storage
            .insert_messages_batch(vec![make_text_msg(
                "m_grp_batch",
                "grp:g_keep",
                "u_member",
                "批量同步消息",
                base_ts + 13_000,
            )])
            .await
            .unwrap(),
        1
    );
    assert!(
        !storage
            .get_conversation("grp:g_keep".into())
            .await
            .unwrap()
            .unwrap()
            .is_hidden
    );

    // 6. Add read receipt & reaction, then clear_conversation_messages:
    //    must wipe messages, FTS, transfers, drafts, receipts, reactions — NEVER groups, members, or disk files!
    storage
        .record_read_receipts(vec!["m_grp_1".into()], "u_member".into(), base_ts + 15_000)
        .await
        .unwrap();
    storage
        .upsert_message_reaction(lm_storage::MessageReactionRecord {
            msg_id: "m_grp_1".into(),
            user_id: "u_member".into(),
            emoji: "👍".into(),
            removed: false,
            updated_at: base_ts + 15_000,
        })
        .await
        .unwrap();

    let deleted = storage
        .clear_conversation_messages("grp:g_keep".into())
        .await
        .expect("clear messages");
    assert_eq!(deleted, 4);
    assert!(
        storage
            .list_messages("grp:g_keep".into(), None, 50)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        storage
            .search_messages("批量同步".into(), Some("grp:g_keep".into()), 10, 0)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        storage
            .get_file_transfer("tr_grp_1".into())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        storage
            .get_draft("grp:g_keep".into())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        storage
            .list_read_receipts("m_grp_1".into())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        storage
            .list_reactions_for_messages(vec!["m_grp_1".into()])
            .await
            .unwrap()
            .is_empty()
    );
    let conv_after_clear = storage
        .get_conversation("grp:g_keep".into())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(conv_after_clear.last_msg_id, None);
    assert_eq!(conv_after_clear.last_msg_at, 0);
    assert_eq!(conv_after_clear.unread_count, 0);

    // Group metadata, members, announcement, and downloaded disk file MUST remain intact!
    let grp_after_clear = storage
        .get_group("g_keep".into())
        .await
        .unwrap()
        .expect("group must survive clear");
    assert_eq!(grp_after_clear.announcement, "周五提交终稿");
    assert_eq!(
        storage
            .list_group_members("g_keep".into())
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        std::fs::read(&downloaded_file).expect("disk file must survive clear"),
        b"keep-local-file-bytes"
    );
}

#[tokio::test]
async fn schema_v6_migration_is_idempotent_with_preexisting_column() {
    let tmp = TestDir::new("schema-v6-idempotent");
    let db_path = tmp.path().join("limes.db");
    {
        let conn = rusqlite::Connection::open(&db_path).expect("open raw db");
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at INTEGER NOT NULL
            );",
        )
        .expect("create schema_migrations");
        for &(ver, sql) in lm_storage::MIGRATIONS {
            if ver <= 5 {
                conn.execute_batch(sql).expect("apply v1..v5");
                conn.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 1000)",
                    rusqlite::params![ver],
                )
                .expect("record ver");
            }
        }
        // Simulate a DB where `hidden_in_center` column was already added manually before v6 row existed.
        conn.execute_batch(
            "ALTER TABLE file_transfers ADD COLUMN hidden_in_center INTEGER NOT NULL DEFAULT 0;",
        )
        .expect("pre-add hidden_in_center");
    }

    let storage = Storage::open(tmp.path()).expect("upgrade idempotently to v6");
    let ver: i64 = storage
        .db()
        .with_reader(|conn| {
            Ok(
                conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .expect("read version");
    assert_eq!(ver, LATEST_SCHEMA_VERSION);
    assert!(storage.layout().burn_media_dir().is_dir());
}

#[tokio::test]
async fn schema_v6_to_v7_migration_backup_and_group_profile_search() {
    let tmp = TestDir::new("schema-v6-to-v7");
    let db_path = tmp.path().join("limes.db");
    {
        let conn = rusqlite::Connection::open(&db_path).expect("open raw v6 db");
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at INTEGER NOT NULL
            );",
        )
        .expect("create schema_migrations");
        for &(ver, sql) in lm_storage::MIGRATIONS {
            if ver <= 6 {
                conn.execute_batch(sql).expect("apply v1..v6");
                conn.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 1000)",
                    rusqlite::params![ver],
                )
                .expect("record ver");
            }
        }
        conn.execute(
            "INSERT INTO conversations (conv_id, conv_type, title, is_pinned, is_muted, unread_count, last_msg_id, last_msg_at, is_hidden)
             VALUES ('grp:legacy_g1', 'group', '旧版项目群', 0, 0, 0, NULL, 1000, 0)",
            [],
        )
        .expect("seed conv");
        conn.execute(
            "INSERT INTO groups (group_id, conv_id, owner_uid, member_version, announcement, announcement_at, updated_at)
             VALUES ('legacy_g1', 'grp:legacy_g1', 'owner_1', 2, '旧公告', 1000, 1000)",
            [],
        )
        .expect("seed group");
    }

    let storage = Storage::open(tmp.path()).expect("upgrade v6 -> v7");
    assert!(
        lm_storage::pre_migration_backup_path(&db_path, 6).is_file(),
        "automatic limes.db.v6.bak backup must be created"
    );
    let ver: i64 = storage
        .db()
        .with_reader(|conn| {
            Ok(
                conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .expect("read schema version");
    assert_eq!(ver, 7);
    assert_eq!(ver, LATEST_SCHEMA_VERSION);

    let migrated = storage
        .get_group("legacy_g1".into())
        .await
        .expect("get group")
        .expect("group exists");
    assert_eq!(migrated.avatar_hash, None);
    assert_eq!(migrated.description, "");
    assert_eq!(migrated.announcement, "旧公告");

    let avatar_hex = "a".repeat(64);
    let updated = storage
        .update_group_profile(
            "legacy_g1".into(),
            "grp:legacy_g1".into(),
            "新版总图评审群".into(),
            "负责地下室结构施工图协同审校".into(),
            Some(avatar_hex.clone()),
            3,
            2000,
        )
        .await
        .expect("update_group_profile")
        .expect("group returned");
    assert_eq!(updated.member_version, 3);
    assert_eq!(updated.avatar_hash.as_deref(), Some(avatar_hex.as_str()));
    assert_eq!(updated.description, "负责地下室结构施工图协同审校");

    let conv = storage
        .get_conversation("grp:legacy_g1".into())
        .await
        .expect("get conv")
        .expect("conv exists");
    assert_eq!(conv.title, "新版总图评审群");

    let hits = storage
        .search_groups("施工图协同".into(), 10)
        .await
        .expect("search by description");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].0.group_id, "legacy_g1");
    assert_eq!(hits[0].1, "新版总图评审群");
}

#[tokio::test]
async fn schema_v7_migration_is_idempotent_with_preexisting_columns() {
    let tmp = TestDir::new("schema-v7-idempotent");
    let db_path = tmp.path().join("limes.db");
    {
        let conn = rusqlite::Connection::open(&db_path).expect("open raw db");
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at INTEGER NOT NULL
            );",
        )
        .expect("create schema_migrations");
        for &(ver, sql) in lm_storage::MIGRATIONS {
            if ver <= 6 {
                conn.execute_batch(sql).expect("apply v1..v6");
                conn.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 1000)",
                    rusqlite::params![ver],
                )
                .expect("record ver");
            }
        }
        conn.execute_batch("ALTER TABLE groups ADD COLUMN avatar_hash TEXT;")
            .expect("pre-add avatar_hash");
    }

    let storage = Storage::open(tmp.path()).expect("upgrade idempotently to v7");
    let ver: i64 = storage
        .db()
        .with_reader(|conn| {
            Ok(
                conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .expect("read version");
    assert_eq!(ver, LATEST_SCHEMA_VERSION);
}

#[tokio::test]
async fn burn_messages_are_excluded_from_fts_masked_in_export_and_wiped_atomically() {
    let tmp = TestDir::new("burn-fts-and-wipe");
    let storage = Storage::open(tmp.path()).expect("open storage");
    let conv_id = "dm:u_secret_peer".to_string();
    storage
        .upsert_conversation(ConversationRecord {
            conv_id: conv_id.clone(),
            conv_type: ConversationType::Dm,
            title: "保密联系人".to_string(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 1000,
            is_hidden: false,
        })
        .await
        .expect("upsert conv");

    let burn_extra = serde_json::json!({
        "limes_burn": {
            "ttl_secs": 30,
            "revealed_at_ms": null,
            "expires_at_ms": null,
            "burned": false
        }
    })
    .to_string();
    let burned_extra = serde_json::json!({
        "limes_burn": {
            "ttl_secs": 30,
            "revealed_at_ms": 1000,
            "expires_at_ms": 31000,
            "burned": true
        }
    })
    .to_string();

    storage
        .insert_message(
            MessageRecord {
                msg_id: "m_burn_1".to_string(),
                conv_id: conv_id.clone(),
                sender_uid: "u_me".to_string(),
                sender_did: "d_me".to_string(),
                msg_type: MessageType::Text,
                content: "机密招标底价TOKEN888".to_string(),
                reply_to_id: None,
                status: MessageStatus::Delivered,
                created_at: 1000,
                sort_ts: 1000,
                extra_json: Some(burn_extra),
            },
            None,
        )
        .await
        .expect("insert burn msg");

    // 1. Plaintext must never be searchable via FTS5.
    assert!(
        storage
            .search_messages("招标底价".to_string(), None, 20, 0)
            .await
            .expect("fts cn")
            .is_empty()
    );
    assert!(
        storage
            .search_messages("TOKEN888".to_string(), None, 20, 0)
            .await
            .expect("fts en")
            .is_empty()
    );

    // 2. Rebuilding FTS index must continue excluding unburned burn messages.
    let rebuilt = storage
        .db()
        .with_writer_async(lm_storage::repo::rebuild_fts_index)
        .await
        .expect("rebuild fts");
    assert_eq!(rebuilt, 0);

    // 3. Readable export masks unburned burn plaintext.
    let md_path = tmp.path().join("export_unburned.md");
    storage
        .export_conversation_readable(
            conv_id.clone(),
            0,
            10_000,
            480,
            ReadableExportFormat::Markdown,
            md_path.clone(),
        )
        .await
        .expect("export md");
    let md = std::fs::read_to_string(&md_path).expect("read md");
    assert!(!md.contains("TOKEN888"));
    assert!(md.contains("[阅后即焚消息]"));

    // 4. Atomic burn wipes content, updates extra_json, and keeps message listed in list_burn_messages.
    assert!(
        storage
            .burn_message_atomic("m_burn_1".to_string(), burned_extra)
            .await
            .expect("burn atomic")
    );
    let after = storage
        .get_message("m_burn_1".to_string())
        .await
        .expect("get msg")
        .expect("exists");
    assert_eq!(after.content, "");
    assert!(
        after
            .extra_json
            .as_deref()
            .is_some_and(|s| s.contains("\"burned\":true"))
    );
    let listed = storage
        .list_burn_messages(Some(conv_id.clone()))
        .await
        .expect("list burn msgs");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].msg_id, "m_burn_1");

    let md_after = tmp.path().join("export_burned.md");
    storage
        .export_conversation_readable(
            conv_id,
            0,
            10_000,
            480,
            ReadableExportFormat::Markdown,
            md_after.clone(),
        )
        .await
        .expect("export burned md");
    let md2 = std::fs::read_to_string(&md_after).expect("read md2");
    assert!(md2.contains("[阅后即焚消息已销毁]"));
}

#[tokio::test]
async fn session12_hidden_transfer_restores_on_non_terminal_update() {
    let tmp = TestDir::new("s12-hidden-restore");
    let storage = Storage::open(tmp.path()).expect("open storage");
    let conv_id = "dm:u_retry".to_string();
    storage
        .upsert_conversation(ConversationRecord {
            conv_id: conv_id.clone(),
            conv_type: ConversationType::Dm,
            title: "Retry".to_string(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 1000,
            is_hidden: false,
        })
        .await
        .unwrap();
    storage
        .insert_message(
            MessageRecord {
                msg_id: "m_retry".to_string(),
                conv_id,
                sender_uid: "u_retry".to_string(),
                sender_did: "d_retry".to_string(),
                msg_type: MessageType::File,
                content: "a.bin".to_string(),
                reply_to_id: None,
                status: MessageStatus::Delivered,
                created_at: 1000,
                sort_ts: 1000,
                extra_json: None,
            },
            None,
        )
        .await
        .unwrap();

    for (tid, init_state) in [
        ("t_via_state", TransferState::Failed),
        ("t_via_prog", TransferState::Failed),
        ("t_via_upsert", TransferState::Done),
        ("t_stay_hidden", TransferState::Failed),
    ] {
        storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: tid.to_string(),
                msg_id: "m_retry".to_string(),
                direction: TransferDirection::Recv,
                peer_did: "d_retry".to_string(),
                file_name: "a.bin".to_string(),
                rel_path: String::new(),
                total_size: 100,
                chunk_size: 64,
                blake3_hash: None,
                local_path: String::new(),
                chunk_bitmap: Vec::new(),
                transferred: 0,
                state: init_state,
                updated_at: 1000,
                has_remote_copy: false,
            })
            .await
            .unwrap();
        assert!(
            storage
                .delete_ended_file_transfer(tid.to_string())
                .await
                .unwrap()
        );
    }
    assert!(
        storage
            .list_all_file_transfers_with_conv()
            .await
            .unwrap()
            .is_empty()
    );

    // Non-terminal transitions must reset hidden_in_center = 0.
    assert!(
        storage
            .update_transfer_state("t_via_state".into(), TransferState::Queued, None, 2000)
            .await
            .unwrap()
    );
    assert!(
        storage
            .update_transfer_progress(
                "t_via_prog".into(),
                vec![1],
                64,
                TransferState::Transferring,
                2001,
            )
            .await
            .unwrap()
    );
    storage
        .upsert_file_transfer(FileTransferRecord {
            transfer_id: "t_via_upsert".to_string(),
            msg_id: "m_retry".to_string(),
            direction: TransferDirection::Recv,
            peer_did: "d_retry".to_string(),
            file_name: "a.bin".to_string(),
            rel_path: String::new(),
            total_size: 100,
            chunk_size: 64,
            blake3_hash: None,
            local_path: String::new(),
            chunk_bitmap: Vec::new(),
            transferred: 0,
            state: TransferState::Queued,
            updated_at: 2002,
            has_remote_copy: false,
        })
        .await
        .unwrap();
    // Terminal-to-terminal transition must preserve hidden_in_center = 1.
    assert!(
        storage
            .update_transfer_state("t_stay_hidden".into(), TransferState::Canceled, None, 2003)
            .await
            .unwrap()
    );

    let visible: std::collections::HashSet<String> = storage
        .list_all_file_transfers_with_conv()
        .await
        .unwrap()
        .into_iter()
        .map(|(ft, _)| ft.transfer_id)
        .collect();
    assert!(visible.contains("t_via_state"));
    assert!(visible.contains("t_via_prog"));
    assert!(visible.contains("t_via_upsert"));
    assert!(!visible.contains("t_stay_hidden"));
}

#[tokio::test]
async fn session12_delete_message_recomputes_last_msg_and_group_delete_clears_cursor() {
    let tmp = TestDir::new("s12-del-msg-preview");
    let storage = Storage::open(tmp.path()).expect("open storage");
    let dm = "dm:u_prev".to_string();
    let grp = "grp:g_prev".to_string();
    for (cid, ctype) in [
        (dm.clone(), ConversationType::Dm),
        (grp.clone(), ConversationType::Group),
    ] {
        storage
            .upsert_conversation(ConversationRecord {
                conv_id: cid,
                conv_type: ctype,
                title: "Prev".to_string(),
                is_pinned: false,
                is_muted: false,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: 0,
                is_hidden: false,
            })
            .await
            .unwrap();
    }
    for (id, ts, text) in [("m1", 1000, "first"), ("m2", 2000, "second")] {
        storage
            .insert_message(
                MessageRecord {
                    msg_id: id.into(),
                    conv_id: dm.clone(),
                    sender_uid: "u_prev".into(),
                    sender_did: "d_prev".into(),
                    msg_type: MessageType::Text,
                    content: text.into(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: ts,
                    sort_ts: ts,
                    extra_json: None,
                },
                None,
            )
            .await
            .unwrap();
    }
    let c0 = storage.get_conversation(dm.clone()).await.unwrap().unwrap();
    assert_eq!(c0.last_msg_id.as_deref(), Some("m2"));
    assert_eq!(c0.last_msg_at, 2000);

    assert!(storage.delete_message("m2".into()).await.unwrap());
    let c1 = storage.get_conversation(dm.clone()).await.unwrap().unwrap();
    assert_eq!(c1.last_msg_id.as_deref(), Some("m1"));
    assert_eq!(c1.last_msg_at, 1000);

    assert!(storage.delete_message("m1".into()).await.unwrap());
    let c2 = storage.get_conversation(dm).await.unwrap().unwrap();
    assert_eq!(c2.last_msg_id, None);
    assert_eq!(c2.last_msg_at, 0);

    storage
        .upsert_sync_cursor(SyncCursorRecord {
            scope_id: grp.clone(),
            last_msg_ts: 5000,
            updated_at: 5000,
        })
        .await
        .unwrap();
    assert!(storage.delete_conversation(grp.clone()).await.unwrap());
    assert!(storage.get_sync_cursor(grp).await.unwrap().is_none());
}

#[tokio::test]
async fn session12_cas_cleanup_protects_stickers_and_pinned_clipboard_images() {
    let tmp = TestDir::new("s12-cas-protect");
    let storage = Storage::open(tmp.path()).expect("open storage");

    let (plain_rec, plain_path) = storage
        .put_cas_object(b"plain-unpinned".to_vec(), "image/png".into(), false, 100)
        .await
        .unwrap();
    let (sticker_rec, sticker_path) = storage
        .put_cas_object(b"sticker-bytes".to_vec(), "image/png".into(), false, 100)
        .await
        .unwrap();
    let (pinned_clip_rec, pinned_clip_path) = storage
        .put_cas_object(b"pinned-clip-img".to_vec(), "image/png".into(), false, 100)
        .await
        .unwrap();
    let (unpinned_clip_rec, unpinned_clip_path) = storage
        .put_cas_object(
            b"unpinned-clip-img".to_vec(),
            "image/png".into(),
            false,
            100,
        )
        .await
        .unwrap();

    storage
        .upsert_custom_sticker(lm_storage::CustomStickerRecord {
            sticker_id: "stk_1".into(),
            cas_hash: sticker_rec.hash.clone(),
            name: "ok".into(),
            mime_type: "image/png".into(),
            width: 32,
            height: 32,
            sort_order: 0,
            created_at: 100,
        })
        .await
        .unwrap();
    storage
        .upsert_clipboard_entry(
            lm_storage::ClipboardHistoryRecord {
                entry_id: "clip_pin".into(),
                content_kind: lm_storage::ClipboardContentKind::Image,
                text_content: String::new(),
                cas_hash: Some(pinned_clip_rec.hash.clone()),
                content_hash: pinned_clip_rec.hash.clone(),
                byte_size: 15,
                is_pinned: true,
                created_at: 100,
                updated_at: 100,
            },
            100,
        )
        .await
        .unwrap();
    storage
        .upsert_clipboard_entry(
            lm_storage::ClipboardHistoryRecord {
                entry_id: "clip_unpin".into(),
                content_kind: lm_storage::ClipboardContentKind::Image,
                text_content: String::new(),
                cas_hash: Some(unpinned_clip_rec.hash.clone()),
                content_hash: unpinned_clip_rec.hash.clone(),
                byte_size: 17,
                is_pinned: false,
                created_at: 100,
                updated_at: 100,
            },
            100,
        )
        .await
        .unwrap();

    let evict = storage.evict_cas_lru(0, 0, 999_999_999).await.unwrap();
    assert_eq!(evict.removed_count, 2);
    assert!(!plain_path.exists());
    assert!(!unpinned_clip_path.exists());
    assert!(
        sticker_path.is_file(),
        "custom sticker CAS must survive LRU"
    );
    assert!(
        pinned_clip_path.is_file(),
        "pinned clipboard image CAS must survive LRU"
    );

    // Re-add plain blob and test clear_unpinned_cas as well.
    let (_plain2, plain2_path) = storage
        .put_cas_object(b"plain-unpinned-2".to_vec(), "image/png".into(), false, 200)
        .await
        .unwrap();
    let cleared = storage.clear_unpinned_cas().await.unwrap();
    assert_eq!(cleared.removed_count, 1);
    assert!(!plain2_path.exists());
    assert!(
        sticker_path.is_file(),
        "custom sticker CAS must survive clear"
    );
    assert!(
        pinned_clip_path.is_file(),
        "pinned clipboard image CAS must survive clear"
    );
    assert!(
        storage
            .get_cas_object_meta(plain_rec.hash)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn session12_backup_export_scrubs_burn_and_merge_converges_monotonically() {
    let dir_src = TestDir::new("s12-bkp-src");
    let dir_restored = TestDir::new("s12-bkp-restored");
    let dir_main = TestDir::new("s12-bkp-main");
    let src = Storage::open(dir_src.path()).unwrap();
    let conv_id = "dm:u_peer".to_string();

    src.upsert_conversation(ConversationRecord {
        conv_id: conv_id.clone(),
        conv_type: ConversationType::Dm,
        title: "Peer".into(),
        is_pinned: false,
        is_muted: false,
        unread_count: 0,
        last_msg_id: None,
        last_msg_at: 1000,
        is_hidden: false,
    })
    .await
    .unwrap();

    let unburned_txt_extra = serde_json::json!({
        "limes_burn": {
            "ttl_secs": 30,
            "revealed_at_ms": null,
            "expires_at_ms": null,
            "burned": false
        }
    })
    .to_string();
    let unburned_img_extra = serde_json::json!({
        "limes_burn": {
            "ttl_secs": 30,
            "revealed_at_ms": null,
            "expires_at_ms": null,
            "burned": false,
            "media_file": "m_bkp_img.png",
            "media_mime": "image/png",
            "media_size": 10
        }
    })
    .to_string();

    src.insert_message(
        MessageRecord {
            msg_id: "m_bkp_txt".into(),
            conv_id: conv_id.clone(),
            sender_uid: "u_peer".into(),
            sender_did: "d_peer".into(),
            msg_type: MessageType::Text,
            content: "EXPORT_SECRET_PLAIN".into(),
            reply_to_id: None,
            status: MessageStatus::Delivered,
            created_at: 1000,
            sort_ts: 1000,
            extra_json: Some(unburned_txt_extra.clone()),
        },
        None,
    )
    .await
    .unwrap();
    src.insert_message(
        MessageRecord {
            msg_id: "m_bkp_img".into(),
            conv_id: conv_id.clone(),
            sender_uid: "u_peer".into(),
            sender_did: "d_peer".into(),
            msg_type: MessageType::Image,
            content: "[阅后即焚图片]".into(),
            reply_to_id: None,
            status: MessageStatus::Delivered,
            created_at: 1001,
            sort_ts: 1001,
            extra_json: Some(unburned_img_extra.clone()),
        },
        None,
    )
    .await
    .unwrap();

    // 1. Export backup (both unencrypted raw byte scan and encrypted restore) and verify zero plaintext remnants.
    let bkp_plain_path = dir_src.path().join("scrub_plain.limes-backup");
    src.export_backup(
        bkp_plain_path.clone(),
        BackupExportOptions {
            include_identity_key: false,
            passphrase: None,
        },
    )
    .await
    .unwrap();
    let raw_backup_bytes = std::fs::read(&bkp_plain_path).unwrap();
    let secret = "EXPORT_SECRET_PLAIN";
    assert!(
        !raw_backup_bytes
            .windows(secret.len())
            .any(|w| w == secret.as_bytes()),
        "raw unencrypted backup SQLite pages must not retain burn plaintext remnants"
    );
    let media_secret = "m_bkp_img.png";
    assert!(
        !raw_backup_bytes
            .windows(media_secret.len())
            .any(|w| w == media_secret.as_bytes()),
        "raw unencrypted backup SQLite pages must not retain burn media_file remnants"
    );

    let bkp_path = dir_src.path().join("scrub.limes-backup");
    src.export_backup(
        bkp_path.clone(),
        BackupExportOptions {
            include_identity_key: false,
            passphrase: Some("pw-123".into()),
        },
    )
    .await
    .unwrap();
    let restored_layout = lm_storage::DataDirLayout::new(dir_restored.path());
    restore_backup_full_sync(&restored_layout, &bkp_path, Some("pw-123")).unwrap();
    let restored = Storage::open(dir_restored.path()).unwrap();
    let r_txt = restored
        .get_message("m_bkp_txt".into())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(r_txt.content, "");
    assert!(
        r_txt
            .extra_json
            .as_deref()
            .unwrap()
            .contains("\"burned\":true")
    );
    let r_img = restored
        .get_message("m_bkp_img".into())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(r_img.content, "");
    assert!(
        r_img
            .extra_json
            .as_deref()
            .unwrap()
            .contains("\"burned\":true")
    );
    assert!(!r_img.extra_json.as_deref().unwrap().contains("media_file"));

    // 2. Merge backup monotonically converges recalled & burned messages onto live main DB.
    let main = Storage::open(dir_main.path()).unwrap();
    main.upsert_conversation(ConversationRecord {
        conv_id: conv_id.clone(),
        conv_type: ConversationType::Dm,
        title: "Peer".into(),
        is_pinned: false,
        is_muted: false,
        unread_count: 0,
        last_msg_id: None,
        last_msg_at: 1000,
        is_hidden: false,
    })
    .await
    .unwrap();
    let local_media_path = main.layout().burn_media_dir().join("m_bkp_img.png");
    std::fs::write(&local_media_path, b"burn-local").unwrap();

    main.insert_message(
        MessageRecord {
            msg_id: "m_bkp_img".into(),
            conv_id: conv_id.clone(),
            sender_uid: "u_peer".into(),
            sender_did: "d_peer".into(),
            msg_type: MessageType::Image,
            content: "LOCAL_IMG_SECRET".into(),
            reply_to_id: None,
            status: MessageStatus::Delivered,
            created_at: 1001,
            sort_ts: 1001,
            extra_json: Some(unburned_img_extra),
        },
        None,
    )
    .await
    .unwrap();
    main.insert_message(
        MessageRecord {
            msg_id: "m_recalled_merge".into(),
            conv_id: conv_id.clone(),
            sender_uid: "u_peer".into(),
            sender_did: "d_peer".into(),
            msg_type: MessageType::Text,
            content: "SHOULD_RECALL_ON_MERGE".into(),
            reply_to_id: None,
            status: MessageStatus::Delivered,
            created_at: 1002,
            sort_ts: 1002,
            extra_json: None,
        },
        None,
    )
    .await
    .unwrap();
    main.enqueue_outbox(DeliveryOutboxRecord {
        msg_id: "m_bkp_img".into(),
        target_user_id: "u_peer".into(),
        attempts: 0,
        next_retry_at: 2000,
        created_at: 1001,
    })
    .await
    .unwrap();

    // Mark m_bkp_img burned (with reveal timestamps) and m_recalled_merge recalled in src.
    src.burn_message_atomic(
        "m_bkp_img".into(),
        serde_json::json!({
            "limes_burn": {
                "ttl_secs": 30,
                "revealed_at_ms": 2000,
                "expires_at_ms": 32000,
                "burned": true
            }
        })
        .to_string(),
    )
    .await
    .unwrap();
    src.insert_message(
        MessageRecord {
            msg_id: "m_recalled_merge".into(),
            conv_id,
            sender_uid: "u_peer".into(),
            sender_did: "d_peer".into(),
            msg_type: MessageType::Text,
            content: String::new(),
            reply_to_id: None,
            status: MessageStatus::Recalled,
            created_at: 1002,
            sort_ts: 1002,
            extra_json: None,
        },
        None,
    )
    .await
    .unwrap();

    let bkp_merge_path = dir_src.path().join("merge.limes-backup");
    src.export_backup(
        bkp_merge_path.clone(),
        BackupExportOptions {
            include_identity_key: false,
            passphrase: Some("pw-merge".into()),
        },
    )
    .await
    .unwrap();

    main.merge_backup(bkp_merge_path, Some("pw-merge".into()))
        .await
        .unwrap();

    let m_img = main.get_message("m_bkp_img".into()).await.unwrap().unwrap();
    assert_eq!(m_img.content, "");
    let extra_str = m_img.extra_json.as_deref().unwrap();
    assert!(extra_str.contains("\"burned\":true"));
    assert!(extra_str.contains("\"revealed_at_ms\":2000"));
    assert!(extra_str.contains("\"expires_at_ms\":32000"));
    assert!(!extra_str.contains("media_file"));
    assert!(
        !local_media_path.exists(),
        "merged burn must delete local burn_media file"
    );

    let m_rec = main
        .get_message("m_recalled_merge".into())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(m_rec.status, MessageStatus::Recalled);
    assert_eq!(m_rec.content, "");
    assert!(
        main.search_messages("SHOULD_RECALL_ON_MERGE".into(), None, 10, 0)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        main.list_due_outbox(None, i64::MAX, 20)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn session16_list_protected_outgoing_paths_respects_hidden_state_and_cutoff() {
    let tmp = TestDir::new("s16-protected-outgoing");
    let storage = Storage::open(tmp.path()).expect("open storage");

    let conv_id = "dm:u_s16".to_string();
    storage
        .upsert_conversation(ConversationRecord {
            conv_id: conv_id.clone(),
            conv_type: ConversationType::Dm,
            title: "S16".to_string(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 0,
            is_hidden: false,
        })
        .await
        .unwrap();
    storage
        .insert_message(
            MessageRecord {
                msg_id: "m_s16".to_string(),
                conv_id: conv_id.clone(),
                sender_uid: "u_me".to_string(),
                sender_did: "d_me".to_string(),
                msg_type: MessageType::File,
                content: "file.bin".to_string(),
                reply_to_id: None,
                status: MessageStatus::Sent,
                created_at: 1_000,
                sort_ts: 1_000,
                extra_json: None,
            },
            None,
        )
        .await
        .unwrap();

    let now_ms = 1_700_000_000_000i64;
    let seven_days_ms = 7 * 86_400_000i64;
    let cutoff_ms = now_ms - seven_days_ms;

    let rows = vec![
        // Protected: hidden_in_center = 1, done, unclaimed, within 7 days.
        (
            "t_hidden_unclaimed_fresh",
            TransferDirection::Send,
            TransferState::Done,
            "/cache/hidden_unclaimed_fresh.bin",
            false,
            cutoff_ms + 1,
        ),
        // Duplicate path to verify DISTINCT.
        (
            "t_hidden_unclaimed_dup",
            TransferDirection::Send,
            TransferState::Done,
            "/cache/hidden_unclaimed_fresh.bin",
            false,
            cutoff_ms + 50,
        ),
        // NOT protected: unclaimed, older than 7 days.
        (
            "t_unclaimed_expired",
            TransferDirection::Send,
            TransferState::Done,
            "/cache/unclaimed_expired.bin",
            false,
            cutoff_ms - 1,
        ),
        // NOT protected: claimed (has_remote_copy = 1), even if fresh.
        (
            "t_claimed_fresh",
            TransferDirection::Send,
            TransferState::Done,
            "/cache/claimed_fresh.bin",
            true,
            now_ms,
        ),
        // Protected: active/pending/paused sends regardless of cutoff or has_remote_copy.
        (
            "t_pending",
            TransferDirection::Send,
            TransferState::PendingManual,
            "/cache/pending.bin",
            true,
            0,
        ),
        (
            "t_queued",
            TransferDirection::Send,
            TransferState::Queued,
            "/cache/queued.bin",
            true,
            0,
        ),
        (
            "t_transferring",
            TransferDirection::Send,
            TransferState::Transferring,
            "/cache/transferring.bin",
            true,
            0,
        ),
        (
            "t_paused",
            TransferDirection::Send,
            TransferState::Paused,
            "/cache/paused.bin",
            true,
            0,
        ),
        // Protected: failed send within 7 days (supports retry without pinning stale files).
        (
            "t_failed_fresh",
            TransferDirection::Send,
            TransferState::Failed,
            "/cache/failed_fresh.bin",
            false,
            cutoff_ms + 1,
        ),
        // NOT protected: failed send older than 7 days.
        (
            "t_failed_expired",
            TransferDirection::Send,
            TransferState::Failed,
            "/cache/failed_expired.bin",
            false,
            cutoff_ms - 1,
        ),
        // NOT protected: canceled send.
        (
            "t_canceled",
            TransferDirection::Send,
            TransferState::Canceled,
            "/cache/canceled.bin",
            false,
            now_ms,
        ),
        // NOT protected: empty local_path.
        (
            "t_empty_path",
            TransferDirection::Send,
            TransferState::Queued,
            "",
            false,
            now_ms,
        ),
        // NOT protected: incoming recv transfers.
        (
            "t_recv_active",
            TransferDirection::Recv,
            TransferState::Transferring,
            "/recv/active.bin",
            false,
            now_ms,
        ),
        (
            "t_recv_done",
            TransferDirection::Recv,
            TransferState::Done,
            "/recv/done.bin",
            false,
            now_ms,
        ),
    ];

    for (tid, direction, state, local_path, has_remote_copy, updated_at) in rows {
        storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: tid.to_string(),
                msg_id: "m_s16".to_string(),
                direction,
                peer_did: "d_peer".to_string(),
                file_name: "file.bin".to_string(),
                rel_path: String::new(),
                total_size: 128,
                chunk_size: 64,
                blake3_hash: None,
                local_path: local_path.to_string(),
                chunk_bitmap: Vec::new(),
                transferred: if state == TransferState::Done { 128 } else { 0 },
                state,
                updated_at,
                has_remote_copy,
            })
            .await
            .unwrap();
    }

    // Soft-hide all ended rows from Transfer Center (simulating "Clear Transfer History").
    let hidden_count = storage
        .clear_ended_file_transfers(vec![
            TransferState::Done,
            TransferState::Failed,
            TransferState::Canceled,
        ])
        .await
        .unwrap();
    assert!(hidden_count >= 5);

    // Conversation-scoped query still returns the soft-hidden row for chat bubbles.
    let conv_rows = storage
        .list_file_transfers_for_conversation(conv_id)
        .await
        .unwrap();
    assert!(
        conv_rows
            .iter()
            .any(|r| r.transfer_id == "t_hidden_unclaimed_fresh")
    );

    // Protected paths query ignores hidden_in_center and deduplicates.
    let mut protected = storage
        .list_protected_outgoing_paths(cutoff_ms)
        .await
        .unwrap();
    protected.sort();
    assert_eq!(
        protected,
        vec![
            "/cache/failed_fresh.bin",
            "/cache/hidden_unclaimed_fresh.bin",
            "/cache/paused.bin",
            "/cache/pending.bin",
            "/cache/queued.bin",
            "/cache/transferring.bin",
        ]
    );
}

#[tokio::test]
async fn session19_get_messages_by_ids_batches_over_200_and_handles_mixed_ids() {
    let tmp = TestDir::new("s19-get-messages-by-ids");
    let storage = Storage::open(tmp.path()).expect("open storage");

    let conv_id = "dm:u_batch".to_string();
    storage
        .upsert_conversation(ConversationRecord {
            conv_id: conv_id.clone(),
            conv_type: ConversationType::Dm,
            title: "Batch Test".into(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 0,
            is_hidden: false,
        })
        .await
        .unwrap();

    // Empty input returns empty map without hitting SQL errors.
    assert!(
        storage
            .get_messages_by_ids(Vec::new())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        storage
            .get_messages_by_ids(vec![String::new()])
            .await
            .unwrap()
            .is_empty()
    );

    // Seed 260 messages (> single 200-item SQL IN batch).
    let base_ts = 1_750_000_000_000i64;
    let total = 260usize;
    let mut records = Vec::with_capacity(total);
    for i in 0..total {
        records.push(MessageRecord {
            msg_id: format!("m_batch_{i:03}"),
            conv_id: conv_id.clone(),
            sender_uid: "u_sender".into(),
            sender_did: "d_sender".into(),
            msg_type: MessageType::Text,
            content: format!("payload-{i}"),
            reply_to_id: None,
            status: MessageStatus::Sent,
            created_at: base_ts + i as i64,
            sort_ts: base_ts + i as i64,
            extra_json: None,
        });
    }
    storage.insert_messages_batch(records).await.unwrap();

    // Mix existing IDs across batch boundary, duplicates, empty strings, and missing IDs.
    let mut query_ids: Vec<String> = (0..total).map(|i| format!("m_batch_{i:03}")).collect();
    query_ids.push("m_batch_000".into());
    query_ids.push("m_batch_205".into());
    query_ids.push("m_missing_1".into());
    query_ids.push("m_missing_2".into());
    query_ids.push(String::new());

    let found = storage.get_messages_by_ids(query_ids).await.unwrap();
    assert_eq!(found.len(), total);
    assert_eq!(found.get("m_batch_000").unwrap().content, "payload-0");
    assert_eq!(found.get("m_batch_199").unwrap().content, "payload-199");
    assert_eq!(found.get("m_batch_200").unwrap().content, "payload-200");
    assert_eq!(found.get("m_batch_259").unwrap().content, "payload-259");
    assert!(!found.contains_key("m_missing_1"));
    assert!(!found.contains_key("m_missing_2"));
}

#[tokio::test]
async fn session19_count_group_read_receipts_filters_sender_outsiders_and_batches() {
    let tmp = TestDir::new("s19-group-read-counts");
    let storage = Storage::open(tmp.path()).expect("open storage");

    let gid = "g_s19_counts".to_string();
    let conv_id = format!("grp:{gid}");
    let base_ts = 1_750_000_000_000i64;
    storage
        .upsert_conversation(ConversationRecord {
            conv_id: conv_id.clone(),
            conv_type: ConversationType::Group,
            title: "Read Count Group".into(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 0,
            is_hidden: false,
        })
        .await
        .unwrap();
    storage
        .upsert_group_with_members(
            GroupRecord {
                group_id: gid.clone(),
                conv_id: conv_id.clone(),
                owner_uid: "u_sender".into(),
                member_version: 1,
                announcement: String::new(),
                announcement_at: 0,
                updated_at: base_ts,
                avatar_hash: None,
                description: String::new(),
            },
            vec![
                GroupMemberRecord {
                    group_id: gid.clone(),
                    user_id: "u_sender".into(),
                    role: GroupRole::Owner,
                    joined_at: base_ts,
                },
                GroupMemberRecord {
                    group_id: gid.clone(),
                    user_id: "u_m1".into(),
                    role: GroupRole::Member,
                    joined_at: base_ts,
                },
                GroupMemberRecord {
                    group_id: gid.clone(),
                    user_id: "u_m2".into(),
                    role: GroupRole::Member,
                    joined_at: base_ts,
                },
                GroupMemberRecord {
                    group_id: gid.clone(),
                    user_id: "u_m3".into(),
                    role: GroupRole::Member,
                    joined_at: base_ts,
                },
            ],
        )
        .await
        .unwrap();

    // Empty message list returns empty map.
    assert!(
        storage
            .count_group_read_receipts_for_messages(gid.clone(), Vec::new(), "u_sender".into())
            .await
            .unwrap()
            .is_empty()
    );

    // Seed 215 messages to verify >200 chunking as well.
    let mut msg_ids = Vec::with_capacity(215);
    let mut records = Vec::with_capacity(215);
    for i in 0..215usize {
        let mid = format!("m_rc_{i:03}");
        msg_ids.push(mid.clone());
        records.push(MessageRecord {
            msg_id: mid,
            conv_id: conv_id.clone(),
            sender_uid: "u_sender".into(),
            sender_did: "d_sender".into(),
            msg_type: MessageType::Text,
            content: format!("msg {i}"),
            reply_to_id: None,
            status: MessageStatus::Sent,
            created_at: base_ts + i as i64,
            sort_ts: base_ts + i as i64,
            extra_json: None,
        });
    }
    storage.insert_messages_batch(records).await.unwrap();

    // m_rc_000: u_sender (excluded), u_m1 (twice -> dedup), u_m2, u_outsider (excluded) => 2.
    // m_rc_001: u_outsider only => omitted (0).
    // m_rc_210 (second batch): u_m1, u_m2, u_m3 => 3.
    storage
        .record_read_receipts(vec!["m_rc_000".into()], "u_sender".into(), base_ts + 10)
        .await
        .unwrap();
    storage
        .record_read_receipts(
            vec!["m_rc_000".into(), "m_rc_210".into()],
            "u_m1".into(),
            base_ts + 11,
        )
        .await
        .unwrap();
    storage
        .record_read_receipts(vec!["m_rc_000".into()], "u_m1".into(), base_ts + 12)
        .await
        .unwrap();
    storage
        .record_read_receipts(
            vec!["m_rc_000".into(), "m_rc_210".into()],
            "u_m2".into(),
            base_ts + 13,
        )
        .await
        .unwrap();
    storage
        .record_read_receipts(vec!["m_rc_210".into()], "u_m3".into(), base_ts + 14)
        .await
        .unwrap();
    storage
        .record_read_receipts(
            vec!["m_rc_000".into(), "m_rc_001".into(), "m_rc_210".into()],
            "u_outsider".into(),
            base_ts + 15,
        )
        .await
        .unwrap();

    let counts = storage
        .count_group_read_receipts_for_messages(gid.clone(), msg_ids, "u_sender".into())
        .await
        .unwrap();
    assert_eq!(counts.get("m_rc_000").copied(), Some(2));
    assert_eq!(counts.get("m_rc_001"), None);
    assert_eq!(counts.get("m_rc_210").copied(), Some(3));
    assert_eq!(counts.len(), 2);

    // Verify exact parity with get_group_message_read_status.
    let detail_0 = storage
        .get_group_message_read_status(gid.clone(), "m_rc_000".into(), Some("u_sender".into()))
        .await
        .unwrap();
    assert_eq!(detail_0.read_count as u32, counts["m_rc_000"]);
    let detail_210 = storage
        .get_group_message_read_status(gid, "m_rc_210".into(), Some("u_sender".into()))
        .await
        .unwrap();
    assert_eq!(detail_210.read_count as u32, counts["m_rc_210"]);
}

#[tokio::test]
async fn migrate_data_dir_rewrites_local_paths_and_survives_old_dir_deletion() {
    // Unit-check verbatim stripping and prefix boundary matching.
    assert_eq!(
        normalize_migration_path(Path::new(r"\\?\D:\LimesData")),
        PathBuf::from(r"D:\LimesData")
    );
    assert_eq!(
        normalize_migration_path(Path::new(r"\\?\UNC\server\share\Limes")),
        PathBuf::from(r"\\server\share\Limes")
    );
    assert_eq!(
        normalize_migration_path(Path::new(r"\\?\Volume{abc-123}\")),
        PathBuf::from(r"\\?\Volume{abc-123}\")
    );
    #[cfg(windows)]
    {
        assert_eq!(
            rewrite_path_prefix(
                r"\\?\d:/limesdata/RecvFiles/2026-12/doc.pdf",
                Path::new(r"D:\LimesData"),
                Path::new(r"E:\NewLimes"),
            )
            .as_deref(),
            Some(r"E:\NewLimes\RecvFiles\2026-12\doc.pdf")
        );
        assert_eq!(
            rewrite_path_prefix(
                r"D:\LimesData2\keep.dwg",
                Path::new(r"D:\LimesData"),
                Path::new(r"E:\NewLimes"),
            ),
            None
        );
    }

    let tmp = TestDir::new("s21-data-dir-rewrite");
    let dir_old = tmp.path().join("data_old");
    let dir_old_sibling = tmp.path().join("data_old2");
    let dir_new = tmp.path().join("data_new");
    let dir_ext = tmp.path().join("external");
    let bootstrap_path = tmp.path().join("bootstrap.toml");
    std::fs::create_dir_all(&dir_old_sibling).expect("mkdir sibling");
    std::fs::create_dir_all(&dir_ext).expect("mkdir ext");

    let storage = Storage::open(&dir_old).expect("open old");
    let mut cfg = storage.load_config().expect("load cfg");
    let old_custom_recv = dir_old.join("RecvFiles").join("custom_sub");
    std::fs::create_dir_all(&old_custom_recv).expect("mkdir old_custom_recv");
    cfg.storage.recv_dir = Some(old_custom_recv.clone());
    storage.save_config(&cfg).expect("save cfg");

    storage
        .upsert_conversation(make_conv("dm:u_lin", ConversationType::Dm, "林工"))
        .await
        .expect("conv");
    storage
        .insert_message(
            make_text_msg(
                "01JS2100000000000000000001",
                "dm:u_lin",
                "u_lin",
                "无感搬家路径重写验证",
                1_766_100_000_000,
            ),
            None,
        )
        .await
        .expect("msg");

    let recv_file = old_custom_recv.join("2026-12").join("report.pdf");
    std::fs::create_dir_all(recv_file.parent().expect("parent")).expect("mkdir");
    std::fs::write(&recv_file, b"PDF-RECV-BYTES").expect("write recv");

    let send_copy = storage.layout().cas_dir().join("ab").join("send_copy.png");
    std::fs::create_dir_all(send_copy.parent().expect("parent")).expect("mkdir");
    std::fs::write(&send_copy, b"PNG-SEND-COPY-BYTES").expect("write send copy");

    let ext_file = dir_ext.join("orig.dwg");
    std::fs::write(&ext_file, b"DWG-EXT-BYTES").expect("write ext");

    let sibling_file = dir_old_sibling.join("keep.dwg");
    std::fs::write(&sibling_file, b"DWG-SIBLING-BYTES").expect("write sibling");

    let recv_local_raw = if cfg!(windows) {
        format!(r"\\?\{}", normalize_migration_path(&recv_file).display())
    } else {
        recv_file.to_string_lossy().into_owned()
    };
    let rows = [
        (
            "ft_recv_internal",
            TransferDirection::Recv,
            recv_local_raw,
            14u64,
        ),
        (
            "ft_send_internal",
            TransferDirection::Send,
            send_copy.to_string_lossy().into_owned(),
            19u64,
        ),
        (
            "ft_ext",
            TransferDirection::Send,
            ext_file.to_string_lossy().into_owned(),
            13u64,
        ),
        (
            "ft_sibling",
            TransferDirection::Recv,
            sibling_file.to_string_lossy().into_owned(),
            17u64,
        ),
    ];
    for (tid, dir, path, size) in rows {
        storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: tid.to_string(),
                msg_id: "01JS2100000000000000000001".to_string(),
                direction: dir,
                peer_did: "dev-lin".to_string(),
                file_name: "file.bin".to_string(),
                rel_path: String::new(),
                total_size: size,
                chunk_size: 1_048_576,
                blake3_hash: None,
                local_path: path,
                chunk_bitmap: vec![1],
                transferred: size,
                state: TransferState::Done,
                updated_at: 1_766_100_000_000,
                has_remote_copy: false,
            })
            .await
            .expect("upsert ft");
    }
    storage.checkpoint_wal_truncate().await.expect("checkpoint");
    drop(storage);

    // Pre-flight rejects identical and nested target directories without touching source.
    assert!(preflight_data_dir_migration(&dir_old, &dir_old, 1).is_err());
    assert!(preflight_data_dir_migration(&dir_old, &dir_old.join("nested_child"), 1).is_err());

    let (preflight_files, preflight_bytes) =
        preflight_data_dir_migration(&dir_old, &dir_new, 1).expect("preflight ok");
    assert!(preflight_files >= 4);
    assert!(preflight_bytes > 0);
    // Ensure probe file was removed.
    let probe_leftover = std::fs::read_dir(&dir_new)
        .expect("read dir_new")
        .filter_map(Result::ok)
        .any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(".limes-write-probe-")
        });
    assert!(!probe_leftover);

    let report = migrate_data_dir_with_options(
        &dir_old,
        &dir_new,
        &bootstrap_path,
        1,
        DataDirMigrationOptions {
            delete_source_after_restart: true,
        },
        |_| {},
    )
    .expect("migrate data dir with options");
    assert_eq!(report.db_rows_updated, 2);
    assert!(report.cleanup_scheduled);
    assert_eq!(report.verified_schema_version, LATEST_SCHEMA_VERSION);
    assert!(!report.target_dir.to_string_lossy().starts_with(r"\\?\"));

    // Verify bootstrap.toml contains clean paths and pending_cleanup_dir.
    let raw_boot = std::fs::read_to_string(&bootstrap_path).expect("read bootstrap");
    assert!(!raw_boot.contains(r"\\?\"));
    let boot = BootstrapConfig::load(&bootstrap_path)
        .expect("load bootstrap")
        .expect("bootstrap exists");
    assert_eq!(boot.data_dir, report.target_dir);
    assert_eq!(
        boot.pending_cleanup_dir.as_deref(),
        Some(report.source_dir.as_path())
    );

    // Delete old directory completely and verify all rewritten paths remain readable in new dir.
    std::fs::remove_dir_all(&dir_old).expect("delete old dir");
    assert!(!dir_old.exists());

    let migrated = Storage::open(&dir_new).expect("open migrated");
    let migrated_cfg = migrated.load_config().expect("load migrated cfg");
    let migrated_recv_dir = migrated_cfg.storage.recv_dir.expect("recv_dir rewritten");
    assert!(migrated_recv_dir.starts_with(&report.target_dir));
    assert!(!migrated_recv_dir.to_string_lossy().starts_with(r"\\?\"));

    let ft_recv = migrated
        .get_file_transfer("ft_recv_internal".into())
        .await
        .expect("get recv")
        .expect("recv exists");
    assert!(Path::new(&ft_recv.local_path).starts_with(&report.target_dir));
    assert!(!ft_recv.local_path.starts_with(r"\\?\"));
    assert_eq!(
        std::fs::read(&ft_recv.local_path).expect("read migrated recv"),
        b"PDF-RECV-BYTES"
    );

    let ft_send = migrated
        .get_file_transfer("ft_send_internal".into())
        .await
        .expect("get send")
        .expect("send exists");
    assert!(Path::new(&ft_send.local_path).starts_with(&report.target_dir));
    assert_eq!(
        std::fs::read(&ft_send.local_path).expect("read migrated send copy"),
        b"PNG-SEND-COPY-BYTES"
    );

    let ft_ext = migrated
        .get_file_transfer("ft_ext".into())
        .await
        .expect("get ext")
        .expect("ext exists");
    assert_eq!(PathBuf::from(&ft_ext.local_path), ext_file);
    assert_eq!(
        std::fs::read(&ft_ext.local_path).expect("read ext"),
        b"DWG-EXT-BYTES"
    );

    let ft_sib = migrated
        .get_file_transfer("ft_sibling".into())
        .await
        .expect("get sibling")
        .expect("sibling exists");
    assert_eq!(PathBuf::from(&ft_sib.local_path), sibling_file);
    assert_eq!(
        std::fs::read(&ft_sib.local_path).expect("read sibling"),
        b"DWG-SIBLING-BYTES"
    );

    let hits = migrated
        .search_messages("路径重写".into(), None, 10, 0)
        .await
        .expect("fts search");
    assert_eq!(hits.len(), 1);
}

#[test]
fn cleanup_pending_old_data_dir_guards_and_cleans() {
    let tmp = TestDir::new("s21-cleanup-guards");
    let active_dir = tmp.path().join("active_data");
    let old_valid = tmp.path().join("old_valid");
    let plain_dir = tmp.path().join("ordinary_folder");
    let bootstrap_path = tmp.path().join("bootstrap.toml");

    std::fs::create_dir_all(&active_dir).expect("mkdir active");
    std::fs::write(active_dir.join("limes.toml"), "").expect("write active marker");
    std::fs::create_dir_all(&old_valid).expect("mkdir old_valid");
    std::fs::write(old_valid.join("limes.db"), b"sqlite").expect("write old marker");
    std::fs::create_dir_all(&plain_dir).expect("mkdir plain_dir");
    std::fs::write(plain_dir.join("notes.txt"), b"keep me").expect("write plain note");

    // Legacy bootstrap.toml without `pending_cleanup_dir` still loads cleanly.
    let legacy_raw = format!(
        "data_dir = {}\n",
        toml::Value::String(active_dir.to_string_lossy().into_owned())
    );
    std::fs::write(&bootstrap_path, legacy_raw).expect("write legacy bootstrap");
    let loaded_legacy = BootstrapConfig::load(&bootstrap_path)
        .expect("load legacy")
        .expect("exists");
    assert_eq!(loaded_legacy.pending_cleanup_dir, None);
    assert_eq!(
        cleanup_pending_old_data_dir(&bootstrap_path, &active_dir).expect("no pending"),
        None
    );

    // 1. Guard: refuses filesystem / drive root and clears pending marker.
    let fs_root = if cfg!(windows) {
        PathBuf::from(r"D:\")
    } else {
        PathBuf::from("/")
    };
    BootstrapConfig {
        data_dir: active_dir.clone(),
        pending_cleanup_dir: Some(fs_root),
    }
    .save_atomic(&bootstrap_path)
    .expect("save root pending");
    assert_eq!(
        cleanup_pending_old_data_dir(&bootstrap_path, &active_dir).expect("guard root"),
        None
    );
    assert_eq!(
        BootstrapConfig::load(&bootstrap_path)
            .expect("reload")
            .expect("exists")
            .pending_cleanup_dir,
        None
    );

    // 2. Guard: refuses deleting active_data_dir and clears pending marker.
    BootstrapConfig {
        data_dir: active_dir.clone(),
        pending_cleanup_dir: Some(active_dir.clone()),
    }
    .save_atomic(&bootstrap_path)
    .expect("save active pending");
    assert_eq!(
        cleanup_pending_old_data_dir(&bootstrap_path, &active_dir).expect("guard active"),
        None
    );
    assert!(active_dir.is_dir());
    assert_eq!(
        BootstrapConfig::load(&bootstrap_path)
            .expect("reload")
            .expect("exists")
            .pending_cleanup_dir,
        None
    );

    // 3. Guard: refuses deleting ordinary directory lacking limes.db / limes.toml markers.
    BootstrapConfig {
        data_dir: active_dir.clone(),
        pending_cleanup_dir: Some(plain_dir.clone()),
    }
    .save_atomic(&bootstrap_path)
    .expect("save plain pending");
    assert_eq!(
        cleanup_pending_old_data_dir(&bootstrap_path, &active_dir).expect("guard plain"),
        None
    );
    assert!(plain_dir.join("notes.txt").is_file());
    assert_eq!(
        BootstrapConfig::load(&bootstrap_path)
            .expect("reload")
            .expect("exists")
            .pending_cleanup_dir,
        None
    );

    // 4. Valid old <DataDir> is removed and pending_cleanup_dir is cleared.
    BootstrapConfig {
        data_dir: active_dir.clone(),
        pending_cleanup_dir: Some(old_valid.clone()),
    }
    .save_atomic(&bootstrap_path)
    .expect("save valid pending");
    let removed = cleanup_pending_old_data_dir(&bootstrap_path, &active_dir)
        .expect("cleanup valid")
        .expect("removed path");
    assert_eq!(
        removed,
        normalize_migration_path(
            &std::fs::canonicalize(&active_dir)
                .expect("canon")
                .parent()
                .expect("parent")
                .join("old_valid")
        )
    );
    assert!(!old_valid.exists());
    assert_eq!(
        BootstrapConfig::load(&bootstrap_path)
            .expect("reload")
            .expect("exists")
            .pending_cleanup_dir,
        None
    );
}

#[tokio::test]
async fn migrate_recv_dir_with_delete_source_and_overlap_guard() {
    let tmp = TestDir::new("s21-recv-dir-delete");
    let data_dir = tmp.path().join("data");
    let new_recv = tmp.path().join("recv_new");
    let storage = Storage::open(&data_dir).expect("open storage");
    let old_recv = storage.layout().default_recv_files_dir();

    // Overlap guards: identical, child inside source, parent containing source.
    assert!(validate_non_overlapping_dirs(&old_recv, &old_recv).is_err());
    assert!(
        storage
            .migrate_recv_dir_with_options(
                &old_recv.join("sub"),
                RecvDirMigrationOptions {
                    move_existing_files: true,
                    delete_source_files: true,
                },
                1,
                |_| {},
            )
            .is_err()
    );
    assert!(
        storage
            .migrate_recv_dir_with_options(
                &data_dir,
                RecvDirMigrationOptions {
                    move_existing_files: true,
                    delete_source_files: false,
                },
                1,
                |_| {},
            )
            .is_err()
    );

    storage
        .upsert_conversation(make_conv("dm:u_alice", ConversationType::Dm, "Alice"))
        .await
        .expect("conv");
    storage
        .insert_message(
            make_text_msg(
                "01JS21RECV0000000000000001",
                "dm:u_alice",
                "u_alice",
                "recv dir delete test",
                1_766_200_000_000,
            ),
            None,
        )
        .await
        .expect("msg");

    // Seed two tracked files in old_recv plus one unrelated file, and external files
    // (including two same-named `report.pdf` files from distinct external folders).
    let doc1 = old_recv.join("2026-12").join("Alice").join("doc1.dwg");
    let unrelated = old_recv.join("2026-12").join("Alice").join("unrelated.txt");
    let doc2 = old_recv.join("2026-11").join("Bob").join("doc2.pdf");
    let external_saved = tmp.path().join("desktop_saved.txt");
    let ext_dup_a = tmp.path().join("ext_a").join("report.pdf");
    let ext_dup_b = tmp.path().join("ext_b").join("report.pdf");

    std::fs::create_dir_all(doc1.parent().expect("parent1")).expect("mkdir1");
    std::fs::create_dir_all(doc2.parent().expect("parent2")).expect("mkdir2");
    std::fs::create_dir_all(ext_dup_a.parent().expect("parent_ea")).expect("mkdir_ea");
    std::fs::create_dir_all(ext_dup_b.parent().expect("parent_eb")).expect("mkdir_eb");
    std::fs::write(&doc1, b"DOC1-BYTES").expect("write doc1");
    std::fs::write(&unrelated, b"UNRELATED-KEEP").expect("write unrelated");
    std::fs::write(&doc2, b"DOC2-BYTES").expect("write doc2");
    std::fs::write(&external_saved, b"EXTERNAL-KEEP").expect("write external");
    std::fs::write(&ext_dup_a, b"REPORT-FROM-EXT-A").expect("write ext_dup_a");
    std::fs::write(&ext_dup_b, b"REPORT-FROM-EXT-B").expect("write ext_dup_b");

    // Pre-place an existing `report.pdf` in new_recv to ensure external copies also avoid it.
    std::fs::create_dir_all(&new_recv).expect("mkdir new_recv");
    let pre_existing_report = new_recv.join("report.pdf");
    std::fs::write(&pre_existing_report, b"PRE-EXISTING-REPORT").expect("write existing");

    for (tid, path, size) in [
        ("ft_r1", &doc1, 10u64),
        ("ft_r2", &doc2, 10u64),
        ("ft_ext", &external_saved, 13u64),
        ("ft_ext_dup_a", &ext_dup_a, 17u64),
        ("ft_ext_dup_b", &ext_dup_b, 17u64),
    ] {
        storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: tid.to_string(),
                msg_id: "01JS21RECV0000000000000001".to_string(),
                direction: TransferDirection::Recv,
                peer_did: "dev-alice".to_string(),
                file_name: path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_string(),
                rel_path: String::new(),
                total_size: size,
                chunk_size: 1_048_576,
                blake3_hash: None,
                local_path: path.to_string_lossy().into_owned(),
                chunk_bitmap: vec![1],
                transferred: size,
                state: TransferState::Done,
                updated_at: 1_766_200_000_000,
                has_remote_copy: false,
            })
            .await
            .expect("insert ft");
    }

    let report = storage
        .migrate_recv_dir_with_options(
            &new_recv,
            RecvDirMigrationOptions {
                move_existing_files: true,
                delete_source_files: true,
            },
            1,
            |_| {},
        )
        .expect("migrate recv dir with delete");

    assert_eq!(report.files_migrated, 5);
    assert_eq!(report.db_rows_updated, 5);
    assert_eq!(report.source_files_deleted, 2);
    assert_eq!(report.source_delete_failed, 0);
    assert!(!report.new_recv_dir.to_string_lossy().starts_with(r"\\?\"));

    // All DB records point into new_recv and migrated files match bytes.
    let mut dup_paths = Vec::new();
    let mut dup_contents = Vec::new();
    for (tid, expected) in [
        ("ft_r1", b"DOC1-BYTES".as_slice()),
        ("ft_r2", b"DOC2-BYTES".as_slice()),
        ("ft_ext", b"EXTERNAL-KEEP".as_slice()),
        ("ft_ext_dup_a", b"REPORT-FROM-EXT-A".as_slice()),
        ("ft_ext_dup_b", b"REPORT-FROM-EXT-B".as_slice()),
    ] {
        let rec = storage
            .get_file_transfer(tid.to_string())
            .await
            .expect("get ft")
            .expect("exists");
        assert!(Path::new(&rec.local_path).starts_with(&report.new_recv_dir));
        assert!(!rec.local_path.starts_with(r"\\?\"));
        let bytes = std::fs::read(&rec.local_path).expect("read new file");
        assert_eq!(bytes.as_slice(), expected);
        if tid == "ft_ext_dup_a" || tid == "ft_ext_dup_b" {
            dup_paths.push(rec.local_path);
            dup_contents.push(bytes);
        }
    }
    assert_ne!(dup_paths[0], dup_paths[1]);
    assert!(dup_paths.iter().all(|p| p.contains("report (")));
    assert_eq!(
        std::fs::read(&pre_existing_report).expect("read pre-existing"),
        b"PRE-EXISTING-REPORT"
    );

    // Source files inside old_recv were deleted, empty month dir pruned, unrelated & root kept.
    assert!(!doc1.exists());
    assert!(!doc2.exists());
    assert!(!old_recv.join("2026-11").exists());
    assert!(unrelated.is_file());
    assert!(old_recv.is_dir());
    assert!(external_saved.is_file());
    assert!(ext_dup_a.is_file());
    assert!(ext_dup_b.is_file());

    let saved_cfg = storage.load_config().expect("load cfg");
    assert_eq!(saved_cfg.storage.recv_dir, Some(report.new_recv_dir));
}

#[tokio::test]
async fn list_all_group_members_orders_by_group_owner_joined_and_user() {
    let tmp = TestDir::new("list-all-group-members");
    let storage = Storage::open(tmp.path()).expect("open storage");

    for (cid, title) in [("grp:g_alpha", "Alpha 群"), ("grp:g_beta", "Beta 群")] {
        storage
            .upsert_conversation(make_conv(cid, ConversationType::Group, title))
            .await
            .expect("upsert group conv");
    }

    let make_group = |gid: &str, owner: &str| GroupRecord {
        group_id: gid.into(),
        conv_id: format!("grp:{gid}"),
        owner_uid: owner.into(),
        member_version: 1,
        announcement: String::new(),
        announcement_at: 0,
        updated_at: 1_700_000_000_000,
        avatar_hash: None,
        description: String::new(),
    };

    storage
        .upsert_group_with_members(
            make_group("g_beta", "u_beta_owner"),
            vec![
                GroupMemberRecord {
                    group_id: "g_beta".into(),
                    user_id: "u_z".into(),
                    role: GroupRole::Member,
                    joined_at: 200,
                },
                GroupMemberRecord {
                    group_id: "g_beta".into(),
                    user_id: "u_beta_owner".into(),
                    role: GroupRole::Owner,
                    joined_at: 999,
                },
                GroupMemberRecord {
                    group_id: "g_beta".into(),
                    user_id: "u_a".into(),
                    role: GroupRole::Member,
                    joined_at: 200,
                },
            ],
        )
        .await
        .expect("upsert g_beta");

    storage
        .upsert_group_with_members(
            make_group("g_alpha", "u_alpha_owner"),
            vec![
                GroupMemberRecord {
                    group_id: "g_alpha".into(),
                    user_id: "u_late".into(),
                    role: GroupRole::Member,
                    joined_at: 500,
                },
                GroupMemberRecord {
                    group_id: "g_alpha".into(),
                    user_id: "u_early".into(),
                    role: GroupRole::Member,
                    joined_at: 100,
                },
                GroupMemberRecord {
                    group_id: "g_alpha".into(),
                    user_id: "u_alpha_owner".into(),
                    role: GroupRole::Owner,
                    joined_at: 800,
                },
            ],
        )
        .await
        .expect("upsert g_alpha");

    let all = storage
        .list_all_group_members()
        .await
        .expect("list_all_group_members");
    let got: Vec<(&str, &str, GroupRole)> = all
        .iter()
        .map(|m| (m.group_id.as_str(), m.user_id.as_str(), m.role))
        .collect();
    assert_eq!(
        got,
        vec![
            ("g_alpha", "u_alpha_owner", GroupRole::Owner),
            ("g_alpha", "u_early", GroupRole::Member),
            ("g_alpha", "u_late", GroupRole::Member),
            ("g_beta", "u_beta_owner", GroupRole::Owner),
            ("g_beta", "u_a", GroupRole::Member),
            ("g_beta", "u_z", GroupRole::Member),
        ]
    );
}
