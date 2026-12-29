#[cfg(test)]
mod review1_tests {
    use super::super::chat::*;
    use super::super::file_sync::*;
    use super::super::group::*;
    use super::super::sync::*;
    use super::super::*;
    use crate::identity::{
        SELF_CONV_ID, dm_conv_id, group_conv_id, hex_to_id, id_to_hex, now_unix_ms,
    };
    use crate::state::{AuthorizedPullMatch, SharedCoreState};
    use lm_net::{EphemeralStreamHandler, FileOfferDecision, FileOfferPolicy, PeerCertIdentity};
    use lm_proto::{
        ChatMessage, DEFAULT_CHUNK_SIZE, EphemeralFrame, FileOffer, FilePullRequest,
        FilePullResponse, FileRejectReason, FileTransferMetaSync, MessageKind,
    };
    use lm_proto::{
        DeviceType, GroupMetaSync, MessageReaction, MessageRecall, PresenceStatus, ProfileSync,
        ReadReceipt, SyncBatch, SyncScope,
    };
    use lm_storage::{
        ConversationRecord, ConversationType, FileTransferRecord, TransferDirection, TransferState,
    };
    use lm_storage::{MessageRecord, MessageStatus, MessageType};
    use std::collections::{HashMap, HashSet};
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::sync::{Mutex, RwLock};
    use tokio::sync::{broadcast, mpsc};

    use crate::config::CoreConfig;
    use crate::identity::CoreIdentity;
    use crate::share::ShareManagerState;
    use crate::state::LocalProfileState;
    use crate::update::UpdateManagerState;

    struct TestDir(std::path::PathBuf);
    impl TestDir {
        fn new(label: &str) -> Self {
            let base = if Path::new("D:\\").exists() {
                std::path::PathBuf::from("D:\\Cache\\limes\\test-tmp")
            } else {
                std::env::temp_dir().join("limes-test-tmp")
            };
            let path = base.join(format!("{label}-{}", ulid::Ulid::new()));
            std::fs::create_dir_all(&path).expect("create test temp dir");
            Self(path)
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn make_state(dir: &Path, name: &str) -> (Arc<SharedCoreState>, CoreIdentity) {
        let storage = lm_storage::Storage::open(dir).expect("open storage");
        let id = CoreIdentity::load_or_create(
            &storage.layout().identity_key_path(),
            name,
            "Dept",
            "PC",
            DeviceType::Desktop,
        )
        .expect("create identity");
        let cfg = CoreConfig::desktop(dir, name, "PC");
        let (events_tx, _) = broadcast::channel(64);
        let (outbox_wake_tx, _) = mpsc::channel(8);
        let (send_queue_tx, _) = mpsc::channel(8);
        let local_uid = id.user_id();
        let local_did = id.device_id();
        let profile = LocalProfileState {
            display_name: name.to_string(),
            department: "Dept".to_string(),
            avatar_hash: None,
            presence: PresenceStatus::Online,
            status_text: String::new(),
            offline_notice: String::new(),
            profile_version: 1,
            updated_at_ms: 1000,
        };
        let state = Arc::new(SharedCoreState {
            auto_reply_cfg: RwLock::new(cfg.auto_reply.clone()),
            file_policy: RwLock::new(cfg.file_policy.clone()),
            multi_device_file_policy: RwLock::new(
                lm_storage::MultiDeviceFileSettingsConfig::default(),
            ),
            effective_primary_device: RwLock::new(None),
            claimed_transfers: Mutex::new(HashMap::new()),
            burn_deadlines: Mutex::new(HashMap::new()),
            max_sort_ts_by_conv: Mutex::new(HashMap::new()),
            allow_nudge: AtomicBool::new(cfg.allow_nudge),
            send_read_receipts: AtomicBool::new(cfg.send_read_receipts),
            config: cfg.clone(),
            storage,
            identity: RwLock::new(
                CoreIdentity::load_or_create(
                    &dir.join("identity.key"),
                    name,
                    "Dept",
                    "PC",
                    DeviceType::Desktop,
                )
                .expect("reload identity"),
            ),
            profile: RwLock::new(profile),
            network_id: RwLock::new(String::new()),
            network_hash: RwLock::new(lm_crypto::derive_network_hash("")),
            blocked_users: RwLock::new(HashSet::new()),
            revoked_devices: RwLock::new(HashSet::new()),
            pending_revocations: RwLock::new(HashSet::new()),
            device_to_user: RwLock::new(HashMap::new()),
            verified_device_to_user: RwLock::new(HashMap::new()),
            peer_user_pks: RwLock::new(HashMap::new()),
            group_meta_cache: RwLock::new(HashMap::new()),
            group_meta_v2_cache: RwLock::new(HashMap::new()),
            active_pairing: Mutex::new(None),
            nudge_sent_cooldown: Mutex::new(HashMap::new()),
            nudge_recv_cooldown: Mutex::new(HashMap::new()),
            auto_reply_cooldown: Mutex::new(HashMap::new()),
            pending_transfers: Mutex::new(HashMap::new()),
            authorized_pulls: Mutex::new(HashMap::new()),
            active_transfer_stops: Mutex::new(HashMap::new()),
            canceled_transfers: Mutex::new(HashSet::new()),
            raffle_lock: tokio::sync::Mutex::new(()),
            update_manager: Mutex::new(UpdateManagerState::new(cfg.app_version.clone(), None, &[])),
            share_manager: Mutex::new(ShareManagerState::default()),
            clock_authority: RwLock::new(crate::clock::LocalClockAuthority::new_for_device(
                DeviceType::Desktop,
            )),
            app_locked: AtomicBool::new(false),
            events_tx,
            outbox_wake_tx,
            send_queue_tx,
            net: RwLock::new(None),
        });
        state.register_verified_device_user(local_did, local_uid);
        (state, id)
    }

    fn peer_info(id: &CoreIdentity) -> ControlHandshakeInfo {
        ControlHandshakeInfo {
            peer_user_id: id.user_id(),
            peer_device_id: id.device_id(),
            peer_cert: id.device_cert(),
            app_version: "0.1.0".to_string(),
            capability_flags: 0,
            presence: PresenceStatus::Online,
            profile_version: 1,
        }
    }

    #[tokio::test]
    async fn review1_panic_and_security_boundary_regressions() {
        // 1. Non-ASCII 64-byte UTF-8 hex string must not panic.
        let non_ascii = format!("{}aa", "测".repeat(20) + "ab");
        assert_eq!(non_ascii.len(), 64);
        assert!(hex_to_id(&non_ascii).is_err());

        let dir_a = TestDir::new("rev1-alice");
        let dir_b = TestDir::new("rev1-bob");
        let dir_e = TestDir::new("rev1-eve");
        let (state_a, alice) = make_state(&dir_a.0, "Alice");
        let (_state_b, bob) = make_state(&dir_b.0, "Bob");
        let (_state_e, eve) = make_state(&dir_e.0, "Eve");

        // 2. Multi-byte UTF-8 group_id prefix must not panic.
        state_a
            .ensure_conversation_for_id("grp:测试群聊名称超过八字节", 100)
            .await
            .expect("utf8 group conv");

        // 3. Cross-account clipboard spoofing via unverified UDP `device_to_user` hint is rejected.
        state_a.register_device_user(eve.device_id(), alice.user_id());
        assert!(
            !state_a
                .is_verified_same_account_device(&eve.device_id(), &alice.user_id())
                .await
        );

        // 4. Cross-account DeviceRevocation cannot revoke local or Bob's verified device;
        // unknown device revocations are scoped to `(issuer_uid, device_id)`.
        state_a
            .record_verified_peer_cert(&bob.device_cert(), Some("Bob"), 100)
            .await
            .expect("record bob cert");
        let eve_peer = peer_info(&eve);
        let eve_rev_alice = eve
            .user_keypair()
            .expect("eve master")
            .sign_device_revocation(alice.device_id(), 200)
            .expect("sign rev");
        handle_incoming_device_revocation(&state_a, &eve_peer, eve_rev_alice).await;
        assert!(!state_a.is_device_revoked_for_user(&alice.user_id(), &alice.device_id()));

        let eve_rev_bob = eve
            .user_keypair()
            .expect("eve master")
            .sign_device_revocation(bob.device_id(), 201)
            .expect("sign rev");
        handle_incoming_device_revocation(&state_a, &eve_peer, eve_rev_bob).await;
        assert!(!state_a.is_device_revoked_for_user(&bob.user_id(), &bob.device_id()));

        let unseen_did = [42u8; 32];
        let eve_rev_unseen = eve
            .user_keypair()
            .expect("eve master")
            .sign_device_revocation(unseen_did, 202)
            .expect("sign rev");
        handle_incoming_device_revocation(&state_a, &eve_peer, eve_rev_unseen).await;
        assert!(!state_a.is_device_revoked_for_user(&bob.user_id(), &unseen_did));
        assert!(state_a.is_device_revoked_for_user(&eve.user_id(), &unseen_did));

        // 5. GroupMetaSync ownership hijack with higher member_version is rejected.
        let mut alice_meta = GroupMetaSync {
            group_id: "g_owner_test".to_string(),
            group_name: "Core".to_string(),
            owner_uid: alice.user_id(),
            member_version: 1,
            members: vec![alice.user_id(), bob.user_id()],
            announcement: "hello".to_string(),
            announcement_at_ms: 100,
            updated_at_ms: 100,
            owner_signature: [0u8; 64],
        };
        alice
            .user_keypair()
            .expect("alice master")
            .sign_group_meta(&mut alice_meta)
            .expect("sign alice meta");
        handle_incoming_group_meta(&state_a, &peer_info(&alice), alice_meta).await;

        let mut eve_hijack = GroupMetaSync {
            group_id: "g_owner_test".to_string(),
            group_name: "Hijacked".to_string(),
            owner_uid: eve.user_id(),
            member_version: 99,
            members: vec![eve.user_id()],
            announcement: "owned".to_string(),
            announcement_at_ms: 500,
            updated_at_ms: 500,
            owner_signature: [0u8; 64],
        };
        eve.user_keypair()
            .expect("eve master")
            .sign_group_meta(&mut eve_hijack)
            .expect("sign eve meta");
        handle_incoming_group_meta(&state_a, &eve_peer, eve_hijack).await;
        let stored_group = state_a
            .storage
            .get_group("g_owner_test".to_string())
            .await
            .expect("get group")
            .expect("group exists");
        assert_eq!(stored_group.owner_uid, id_to_hex(&alice.user_id()));
        assert_eq!(stored_group.member_version, 1);

        // 6. ProfileSync with mismatched avatar_bytes must not pin garbage into CAS.
        let bad_bytes = b"\x89PNG\r\n\x1a\ngarbage".to_vec();
        let bad_hash = lm_crypto::blake3_hash(&bad_bytes);
        let claimed_hash = [0xABu8; 32];
        let profile_update = ProfileSync {
            user_id: bob.user_id(),
            profile_version: 2,
            display_name: "Bob".to_string(),
            department: "Dept".to_string(),
            avatar_hash: Some(claimed_hash),
            avatar_bytes: Some(bad_bytes),
            presence: PresenceStatus::Online,
            status_text: String::new(),
            offline_notice: String::new(),
            updated_at_ms: 2000,
        };
        let _ = state_a
            .apply_incoming_profile_sync(&profile_update)
            .await
            .expect("apply profile");
        assert!(
            state_a
                .storage
                .get_cas_object_meta(id_to_hex(&bad_hash))
                .await
                .expect("cas meta")
                .is_none()
        );

        // 7. SyncBatch(SyncScope::Group) cannot recall another user's message or touch a DM.
        let dm_conv = dm_conv_id(&bob.user_id());
        let grp_conv = group_conv_id("g_owner_test");
        state_a
            .ensure_conversation_for_id(&dm_conv, 100)
            .await
            .expect("dm conv");
        state_a
            .storage
            .insert_messages_batch(vec![
                MessageRecord {
                    msg_id: "dm_msg_1".to_string(),
                    conv_id: dm_conv.clone(),
                    sender_uid: id_to_hex(&bob.user_id()),
                    sender_did: id_to_hex(&bob.device_id()),
                    msg_type: MessageType::Text,
                    content: "secret dm".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: 100,
                    sort_ts: 100,
                    extra_json: None,
                },
                MessageRecord {
                    msg_id: "grp_msg_1".to_string(),
                    conv_id: grp_conv.clone(),
                    sender_uid: id_to_hex(&alice.user_id()),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::Text,
                    content: "alice group msg".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: 100,
                    sort_ts: 100,
                    extra_json: None,
                },
            ])
            .await
            .expect("insert messages");

        let hostile_batch = SyncBatch {
            scope: SyncScope::Group {
                group_id: "g_owner_test".to_string(),
            },
            messages: Vec::new(),
            read_receipts: vec![ReadReceipt {
                conv_id: dm_conv.clone(),
                msg_ids: vec!["dm_msg_1".to_string()],
                reader_uid: eve.user_id(),
                read_at_ms: 500,
            }],
            recalls: vec![
                MessageRecall {
                    msg_id: "dm_msg_1".to_string(),
                    conv_id: dm_conv.clone(),
                    sender_uid: bob.user_id(),
                    recalled_at_ms: 500,
                },
                MessageRecall {
                    msg_id: "grp_msg_1".to_string(),
                    conv_id: grp_conv.clone(),
                    sender_uid: eve.user_id(),
                    recalled_at_ms: 500,
                },
            ],
            has_more: false,
            next_since_ts_ms: 500,
            reactions: vec![MessageReaction {
                msg_id: "dm_msg_1".to_string(),
                conv_id: dm_conv.clone(),
                user_id: eve.user_id(),
                emoji: "👍".to_string(),
                removed: false,
                updated_at_ms: 500,
            }],
            card_actions: Vec::new(),
            raffle_actions: Vec::new(),
        };
        let (_, recalls_applied, receipts_recorded) = state_a
            .apply_sync_batch(hostile_batch, "grp:g_owner_test", eve.device_id())
            .await
            .expect("apply hostile batch");
        assert_eq!(recalls_applied, 0);
        assert_eq!(receipts_recorded, 0);
        assert_eq!(
            state_a
                .storage
                .get_message("dm_msg_1".to_string())
                .await
                .unwrap()
                .unwrap()
                .status,
            MessageStatus::Delivered
        );
        assert_eq!(
            state_a
                .storage
                .get_message("grp_msg_1".to_string())
                .await
                .unwrap()
                .unwrap()
                .status,
            MessageStatus::Delivered
        );
        assert!(
            state_a
                .storage
                .list_read_receipts("dm_msg_1".to_string())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            state_a
                .storage
                .list_reactions_for_messages(vec!["dm_msg_1".to_string()])
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn review_android_1_file_pull_and_stop_token_guards() {
        let dir_a = TestDir::new("android-rev1-sender");
        let dir_b = TestDir::new("android-rev1-recv");
        let (state_a, alice) = make_state(&dir_a.0, "Alice");
        let (_state_b, bob) = make_state(&dir_b.0, "Bob");
        state_a
            .record_verified_peer_cert(&bob.device_cert(), Some("Bob"), 100)
            .await
            .expect("record bob cert");

        let src_file = dir_a.0.join("report.pdf");
        std::fs::write(&src_file, b"hello pull bytes").expect("write source");
        let src_path = src_file.to_string_lossy().into_owned();
        let dm = dm_conv_id(&bob.user_id());
        state_a
            .ensure_conversation_for_id(&dm, 100)
            .await
            .expect("ensure dm");
        state_a
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m_ok".to_string(),
                    conv_id: dm.clone(),
                    sender_uid: id_to_hex(&alice.user_id()),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::File,
                    content: "report.pdf".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: 100,
                    sort_ts: 100,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert msg");
        state_a
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "__limes_share__:t_sys".to_string(),
                    conv_id: dm,
                    sender_uid: id_to_hex(&alice.user_id()),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::File,
                    content: "report.pdf".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: 101,
                    sort_ts: 101,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert sys msg");

        // 1. Canceled Send record must reject FilePullRequest.
        state_a
            .storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: "t_canceled".to_string(),
                msg_id: "m_ok".to_string(),
                direction: TransferDirection::Send,
                peer_did: id_to_hex(&bob.device_id()),
                file_name: "report.pdf".to_string(),
                rel_path: String::new(),
                total_size: 16,
                chunk_size: DEFAULT_CHUNK_SIZE,
                blake3_hash: None,
                local_path: src_path.clone(),
                chunk_bitmap: Vec::new(),
                transferred: 0,
                state: TransferState::Canceled,
                updated_at: 100,
                has_remote_copy: false,
            })
            .await
            .expect("upsert canceled");
        let bob_peer = peer_info(&bob);
        let canceled_resp = handle_incoming_file_pull_request(
            &state_a,
            &bob_peer,
            FilePullRequest {
                transfer_id: "t_canceled".to_string(),
            },
        )
        .await;
        assert!(
            matches!(canceled_resp, FilePullResponse::Rejected { ref reason, .. } if reason.contains("取消")),
            "expected canceled pull rejection, got {canceled_resp:?}"
        );

        // 2. System transfer (__limes_share__:) must reject FilePullRequest.
        state_a
            .storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: "t_sys".to_string(),
                msg_id: "__limes_share__:t_sys".to_string(),
                direction: TransferDirection::Send,
                peer_did: id_to_hex(&bob.device_id()),
                file_name: "report.pdf".to_string(),
                rel_path: String::new(),
                total_size: 16,
                chunk_size: DEFAULT_CHUNK_SIZE,
                blake3_hash: None,
                local_path: src_path.clone(),
                chunk_bitmap: Vec::new(),
                transferred: 0,
                state: TransferState::Done,
                updated_at: 101,
                has_remote_copy: false,
            })
            .await
            .expect("upsert sys");
        let sys_resp = handle_incoming_file_pull_request(
            &state_a,
            &bob_peer,
            FilePullRequest {
                transfer_id: "t_sys".to_string(),
            },
        )
        .await;
        assert!(
            matches!(sys_resp, FilePullResponse::Rejected { .. }),
            "expected system transfer pull rejection, got {sys_resp:?}"
        );

        // 3. Untrimmed transfer_id must reject FilePullRequest.
        let untrimmed_resp = handle_incoming_file_pull_request(
            &state_a,
            &bob_peer,
            FilePullRequest {
                transfer_id: " t_ok ".to_string(),
            },
        )
        .await;
        assert!(matches!(untrimmed_resp, FilePullResponse::Rejected { .. }));

        // 4. Duplicate concurrent FilePullRequest must not overwrite active stop token.
        state_a
            .storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: "t_active".to_string(),
                msg_id: "m_ok".to_string(),
                direction: TransferDirection::Send,
                peer_did: id_to_hex(&bob.device_id()),
                file_name: "report.pdf".to_string(),
                rel_path: String::new(),
                total_size: 16,
                chunk_size: DEFAULT_CHUNK_SIZE,
                blake3_hash: None,
                local_path: src_path,
                chunk_bitmap: Vec::new(),
                transferred: 0,
                state: TransferState::Transferring,
                updated_at: 102,
                has_remote_copy: false,
            })
            .await
            .expect("upsert active");
        let existing_tok = state_a.register_transfer_stop("t_active".to_string());
        let dup_resp = handle_incoming_file_pull_request(
            &state_a,
            &bob_peer,
            FilePullRequest {
                transfer_id: "t_active".to_string(),
            },
        )
        .await;
        assert!(
            matches!(dup_resp, FilePullResponse::Rejected { ref reason, .. } if reason.contains("正在传输")),
            "expected duplicate pull rejection, got {dup_resp:?}"
        );
        // Existing token must stay intact until explicitly unregistered.
        assert!(state_a.is_transfer_active("t_active"));
        state_a.unregister_transfer_stop("t_active", &existing_tok);
        assert!(!state_a.is_transfer_active("t_active"));

        // 5. authorized_pulls bait-and-switch protection and capacity cap.
        let expected_hash = id_to_hex(&[0x11u8; 32]);
        let wrong_hash = id_to_hex(&[0x22u8; 32]);
        let stranger_did = [0x99u8; 32];
        state_a.register_authorized_pull_expected(
            "t_pin".to_string(),
            bob.device_id(),
            Some(dir_b.0.join("report.pdf")),
            Some(25 * 1024 * 1024),
            Some(expected_hash.clone()),
        );
        // Stranger cannot consume or match bob's authorization.
        assert_eq!(
            state_a.take_authorized_pull_for_offer(
                "t_pin",
                stranger_did,
                25 * 1024 * 1024,
                &expected_hash,
            ),
            AuthorizedPullMatch::NotAuthorized
        );
        // Compromised sender substituting a smaller file or wrong digest returns Mismatch and consumes entry.
        assert_eq!(
            state_a.take_authorized_pull_for_offer("t_pin", bob.device_id(), 1024, &wrong_hash,),
            AuthorizedPullMatch::Mismatch
        );
        assert_eq!(
            state_a.take_authorized_pull_for_offer(
                "t_pin",
                bob.device_id(),
                25 * 1024 * 1024,
                &expected_hash,
            ),
            AuthorizedPullMatch::NotAuthorized
        );

        // Matching identity + size + hash succeeds and consumes the one-shot authorization.
        state_a.register_authorized_pull_expected(
            "t_pin_ok".to_string(),
            bob.device_id(),
            Some(dir_b.0.join("report.pdf")),
            Some(25 * 1024 * 1024),
            Some(expected_hash.clone()),
        );
        assert_eq!(
            state_a.take_authorized_pull_for_offer(
                "t_pin_ok",
                bob.device_id(),
                25 * 1024 * 1024,
                &expected_hash,
            ),
            AuthorizedPullMatch::Matched(Some(dir_b.0.join("report.pdf")))
        );

        // Cap enforcement keeps authorized_pulls bounded.
        for i in 0..(crate::state::MAX_AUTHORIZED_PULLS + 20) {
            state_a.register_authorized_pull(format!("t_cap_{i}"), bob.device_id(), None);
        }
        let len = state_a.authorized_pulls.lock().unwrap().len();
        assert!(len <= crate::state::MAX_AUTHORIZED_PULLS);
        state_a.clear_transient_transfer_state();
        assert_eq!(state_a.authorized_pulls.lock().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn same_account_oversized_offer_and_meta_sync_heal_placeholder_into_self_conv() {
        use lm_proto::FileTransferMetaItem;
        use std::time::Duration;

        let dir_a = TestDir::new("self-offer-and-heal");
        let storage = lm_storage::Storage::open(&dir_a.0).expect("open storage");
        let alice = CoreIdentity::load_or_create(
            &storage.layout().identity_key_path(),
            "Alice",
            "Dept",
            "PC",
            DeviceType::Desktop,
        )
        .expect("create alice");
        let mut cfg = CoreConfig::desktop(&dir_a.0, "Alice", "PC");
        cfg.file_policy.auto_accept_max_bytes_override = Some(64);
        cfg.file_policy.manual_confirm_wait_timeout = Duration::ZERO;
        let (events_tx, mut events_rx) = broadcast::channel(64);
        let (outbox_wake_tx, _) = mpsc::channel(8);
        let (send_queue_tx, _) = mpsc::channel(8);
        let alice_uid = alice.user_id();
        let alice_did = alice.device_id();
        let alice_uid_hex = id_to_hex(&alice_uid);
        let own_phone_did: DeviceId = [0x42u8; 32];
        let own_phone_did_hex = id_to_hex(&own_phone_did);

        let state = Arc::new(SharedCoreState {
            auto_reply_cfg: RwLock::new(cfg.auto_reply.clone()),
            file_policy: RwLock::new(cfg.file_policy.clone()),
            multi_device_file_policy: RwLock::new(
                lm_storage::MultiDeviceFileSettingsConfig::default(),
            ),
            effective_primary_device: RwLock::new(None),
            claimed_transfers: Mutex::new(HashMap::new()),
            burn_deadlines: Mutex::new(HashMap::new()),
            max_sort_ts_by_conv: Mutex::new(HashMap::new()),
            allow_nudge: AtomicBool::new(cfg.allow_nudge),
            send_read_receipts: AtomicBool::new(cfg.send_read_receipts),
            config: cfg.clone(),
            storage,
            identity: RwLock::new(
                CoreIdentity::load_or_create(
                    &dir_a.0.join("identity.key"),
                    "Alice",
                    "Dept",
                    "PC",
                    DeviceType::Desktop,
                )
                .expect("reload alice"),
            ),
            profile: RwLock::new(LocalProfileState {
                display_name: "Alice".to_string(),
                department: "Dept".to_string(),
                avatar_hash: None,
                presence: PresenceStatus::Online,
                status_text: String::new(),
                offline_notice: String::new(),
                profile_version: 1,
                updated_at_ms: 1000,
            }),
            network_id: RwLock::new(String::new()),
            network_hash: RwLock::new(lm_crypto::derive_network_hash("")),
            blocked_users: RwLock::new(HashSet::new()),
            revoked_devices: RwLock::new(HashSet::new()),
            pending_revocations: RwLock::new(HashSet::new()),
            device_to_user: RwLock::new(HashMap::new()),
            verified_device_to_user: RwLock::new(HashMap::new()),
            peer_user_pks: RwLock::new(HashMap::new()),
            group_meta_cache: RwLock::new(HashMap::new()),
            group_meta_v2_cache: RwLock::new(HashMap::new()),
            active_pairing: Mutex::new(None),
            nudge_sent_cooldown: Mutex::new(HashMap::new()),
            nudge_recv_cooldown: Mutex::new(HashMap::new()),
            auto_reply_cooldown: Mutex::new(HashMap::new()),
            pending_transfers: Mutex::new(HashMap::new()),
            authorized_pulls: Mutex::new(HashMap::new()),
            active_transfer_stops: Mutex::new(HashMap::new()),
            canceled_transfers: Mutex::new(HashSet::new()),
            raffle_lock: tokio::sync::Mutex::new(()),
            update_manager: Mutex::new(UpdateManagerState::new(cfg.app_version.clone(), None, &[])),
            share_manager: Mutex::new(ShareManagerState::default()),
            clock_authority: RwLock::new(crate::clock::LocalClockAuthority::new_for_device(
                DeviceType::Desktop,
            )),
            app_locked: AtomicBool::new(false),
            events_tx,
            outbox_wake_tx,
            send_queue_tx,
            net: RwLock::new(None),
        });
        state.register_device_user(alice_did, alice_uid);
        state.register_device_user(own_phone_did, alice_uid);

        // 1. CoreFileOfferPolicy oversized offer from own other device must land in SELF_CONV_ID.
        let policy = CoreFileOfferPolicy::new(Arc::clone(&state));
        let offer = FileOffer {
            transfer_id: "tf_self_big".to_string(),
            msg_id: "msg_self_big".to_string(),
            file_id: "tf_self_big".to_string(),
            file_name: "big_video.mp4".to_string(),
            rel_path: String::new(),
            size: 1024,
            blake3_file_hash: [0xAB; 32],
            chunk_size: DEFAULT_CHUNK_SIZE,
            is_cas_media: false,
            mime_type: "video/mp4".to_string(),
        };
        let decision = policy
            .decide_offer(own_phone_did, &offer, &dir_a.0.join("big_video.mp4"), false)
            .await;
        assert!(matches!(
            decision,
            FileOfferDecision::Reject {
                reason: FileRejectReason::TooLargeForAutoAccept,
                ..
            }
        ));
        let big_msg = state
            .storage
            .get_message("msg_self_big".to_string())
            .await
            .expect("query big msg")
            .expect("big msg persisted");
        assert_eq!(big_msg.conv_id, SELF_CONV_ID);
        assert_eq!(big_msg.sender_uid, alice_uid_hex);
        assert!(
            state
                .storage
                .get_conversation(dm_conv_id(&alice_uid))
                .await
                .expect("query dm:<local_uid>")
                .is_none(),
            "must NOT create dm:<local_uid> for same-account oversized offer"
        );
        let big_ft = state
            .storage
            .get_file_transfer("tf_self_big".to_string())
            .await
            .expect("query big ft")
            .expect("big ft persisted");
        assert_eq!(big_ft.state, TransferState::PendingManual);

        // 2. Placeholder created by Stream 0x02 before FileTransferMetaSync heals into SELF_CONV_ID.
        let ghost_conv = format!("dm:{own_phone_did_hex}");
        state
            .storage
            .upsert_conversation(ConversationRecord {
                conv_id: ghost_conv.clone(),
                conv_type: ConversationType::Dm,
                title: own_phone_did_hex[..12].to_string(),
                is_pinned: false,
                is_muted: false,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: 2_000,
                is_hidden: false,
            })
            .await
            .expect("upsert ghost conv");
        state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "msg_race".to_string(),
                    conv_id: ghost_conv.clone(),
                    sender_uid: own_phone_did_hex.clone(),
                    sender_did: own_phone_did_hex.clone(),
                    msg_type: MessageType::File,
                    content: "notes.txt".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: 2_000,
                    sort_ts: 2_000,
                    extra_json: None,
                },
                Some("notes.txt".to_string()),
            )
            .await
            .expect("insert placeholder");
        state
            .storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: "tf_race".to_string(),
                msg_id: "msg_race".to_string(),
                direction: TransferDirection::Recv,
                peer_did: own_phone_did_hex.clone(),
                file_name: "notes.txt".to_string(),
                rel_path: String::new(),
                total_size: 42,
                chunk_size: DEFAULT_CHUNK_SIZE,
                blake3_hash: Some(id_to_hex(&[0xCD; 32])),
                local_path: dir_a.0.join("notes.txt").to_string_lossy().into_owned(),
                chunk_bitmap: Vec::new(),
                transferred: 42,
                state: TransferState::Done,
                updated_at: 2_000,
                has_remote_copy: false,
            })
            .await
            .expect("upsert race ft");

        // Drain earlier events before invoking meta sync.
        while events_rx.try_recv().is_ok() {}

        let own_peer_info = ControlHandshakeInfo {
            peer_user_id: alice_uid,
            peer_device_id: own_phone_did,
            peer_cert: alice.device_cert(),
            app_version: "0.1.0".to_string(),
            capability_flags: lm_proto::CAP_MULTI_DEVICE_FILE_PULL,
            presence: PresenceStatus::Online,
            profile_version: 1,
        };
        handle_incoming_file_transfer_meta_sync(
            &state,
            &own_peer_info,
            FileTransferMetaSync {
                items: vec![
                    FileTransferMetaItem {
                        transfer_id: "tf_race".to_string(),
                        msg_id: "msg_race".to_string(),
                        conv_id: SELF_CONV_ID.to_string(),
                        sender_uid: alice_uid,
                        sender_did: own_phone_did,
                        origin_peer_did: own_phone_did,
                        file_name: "notes.txt".to_string(),
                        rel_path: String::new(),
                        total_size: 42,
                        chunk_size: DEFAULT_CHUNK_SIZE,
                        blake3_hash: Some([0xCD; 32]),
                        created_at_ms: 2_000,
                    },
                    FileTransferMetaItem {
                        transfer_id: "tf_meta_new".to_string(),
                        msg_id: "msg_meta_new".to_string(),
                        conv_id: SELF_CONV_ID.to_string(),
                        sender_uid: alice_uid,
                        sender_did: own_phone_did,
                        origin_peer_did: own_phone_did,
                        file_name: "deck.pptx".to_string(),
                        rel_path: String::new(),
                        total_size: 8192,
                        chunk_size: DEFAULT_CHUNK_SIZE,
                        blake3_hash: Some([0xEF; 32]),
                        created_at_ms: 3_000,
                    },
                ],
            },
        )
        .await;

        let healed = state
            .storage
            .get_message("msg_race".to_string())
            .await
            .expect("query healed")
            .expect("healed msg exists");
        assert_eq!(healed.conv_id, SELF_CONV_ID);
        assert_eq!(healed.sender_uid, alice_uid_hex);
        assert!(
            state
                .storage
                .get_conversation(ghost_conv)
                .await
                .expect("query ghost")
                .is_none(),
            "ghost dm:<peer_did> conversation must be removed after healing"
        );

        let mut saw_msg_race = false;
        let mut saw_msg_new = false;
        let mut saw_pending_new = false;
        while let Ok(ev) = events_rx.try_recv() {
            match ev {
                CoreEvent::MessageReceived { message, .. } if message.msg_id == "msg_race" => {
                    assert_eq!(message.conv_id, SELF_CONV_ID);
                    saw_msg_race = true;
                }
                CoreEvent::MessageReceived { message, .. } if message.msg_id == "msg_meta_new" => {
                    saw_msg_new = true;
                }
                CoreEvent::FileOfferPending { transfer_id, .. } if transfer_id == "tf_meta_new" => {
                    saw_pending_new = true;
                }
                _ => {}
            }
        }
        assert!(saw_msg_race, "expected MessageReceived for healed msg_race");
        assert!(
            !saw_msg_new,
            "must NOT emit duplicate MessageReceived when FileOfferPending is already emitted"
        );
        assert!(
            saw_pending_new,
            "expected FileOfferPending for newly inserted tf_meta_new"
        );

        // 3. Also verify CoreFileOfferPolicy::decide_offer heals a pre-existing placeholder message.
        let ghost_conv_2 = format!("dm:{own_phone_did_hex}");
        state
            .storage
            .upsert_conversation(ConversationRecord {
                conv_id: ghost_conv_2.clone(),
                conv_type: ConversationType::Dm,
                title: own_phone_did_hex[..12].to_string(),
                is_pinned: false,
                is_muted: false,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: 4_000,
                is_hidden: false,
            })
            .await
            .expect("upsert ghost conv 2");
        state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "msg_policy_heal".to_string(),
                    conv_id: ghost_conv_2.clone(),
                    sender_uid: own_phone_did_hex.clone(),
                    sender_did: own_phone_did_hex.clone(),
                    msg_type: MessageType::File,
                    content: "archive.zip".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: 4_000,
                    sort_ts: 4_000,
                    extra_json: None,
                },
                Some("archive.zip".to_string()),
            )
            .await
            .expect("insert policy placeholder");
        let policy_offer = FileOffer {
            transfer_id: "tf_policy_heal".to_string(),
            msg_id: "msg_policy_heal".to_string(),
            file_id: "tf_policy_heal".to_string(),
            file_name: "archive.zip".to_string(),
            rel_path: String::new(),
            size: 2048,
            blake3_file_hash: [0x12; 32],
            chunk_size: DEFAULT_CHUNK_SIZE,
            is_cas_media: false,
            mime_type: "application/zip".to_string(),
        };
        let _ = policy
            .decide_offer(
                own_phone_did,
                &policy_offer,
                &dir_a.0.join("archive.zip"),
                false,
            )
            .await;
        let healed_by_policy = state
            .storage
            .get_message("msg_policy_heal".to_string())
            .await
            .expect("query policy healed")
            .expect("policy healed msg exists");
        assert_eq!(healed_by_policy.conv_id, SELF_CONV_ID);
        assert_eq!(healed_by_policy.sender_uid, alice_uid_hex);
        assert!(
            state
                .storage
                .get_conversation(ghost_conv_2)
                .await
                .expect("query ghost 2")
                .is_none(),
            "ghost dm:<peer_did> must be removed after decide_offer heals placeholder"
        );
    }

    #[tokio::test]
    async fn step3_cancel_during_local_only_hash_does_not_overwrite_done() {
        let dir = TestDir::new("step3-cancel-hash");
        let (state, alice) = make_state(&dir.0, "Alice");
        let alice_uid_hex = id_to_hex(&alice.user_id());
        let alice_did_hex = id_to_hex(&alice.device_id());

        state
            .ensure_conversation_for_id(SELF_CONV_ID, 1_000)
            .await
            .expect("ensure self conv");
        state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m_cancel_db".to_string(),
                    conv_id: SELF_CONV_ID.to_string(),
                    sender_uid: alice_uid_hex.clone(),
                    sender_did: alice_did_hex.clone(),
                    msg_type: MessageType::File,
                    content: "a.bin".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: 1_000,
                    sort_ts: 1_000,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert m_cancel_db");
        state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m_cancel_mem".to_string(),
                    conv_id: SELF_CONV_ID.to_string(),
                    sender_uid: alice_uid_hex,
                    sender_did: alice_did_hex.clone(),
                    msg_type: MessageType::File,
                    content: "b.bin".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: 1_001,
                    sort_ts: 1_001,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert m_cancel_mem");

        // Case 1: DB row was already transitioned to Canceled before hash finished.
        let ft_db = FileTransferRecord {
            transfer_id: "tf_cancel_db".to_string(),
            msg_id: "m_cancel_db".to_string(),
            direction: TransferDirection::Send,
            peer_did: alice_did_hex.clone(),
            file_name: "a.bin".to_string(),
            rel_path: String::new(),
            total_size: 128,
            chunk_size: DEFAULT_CHUNK_SIZE,
            blake3_hash: None,
            local_path: dir.0.join("a.bin").to_string_lossy().into_owned(),
            chunk_bitmap: Vec::new(),
            transferred: 128,
            state: TransferState::Canceled,
            updated_at: 1_000,
            has_remote_copy: false,
        };
        state
            .storage
            .upsert_file_transfer(ft_db.clone())
            .await
            .expect("upsert ft_db");
        assert!(
            crate::engine::finalize_local_only_self_transfer(&state, ft_db, 128, [0xAA; 32], 2_000)
                .await
                .is_none(),
            "canceled DB record must not be finalized to Done"
        );
        let after_db = state
            .storage
            .get_file_transfer("tf_cancel_db".to_string())
            .await
            .expect("query after_db")
            .expect("after_db exists");
        assert_eq!(after_db.state, TransferState::Canceled);
        assert!(after_db.blake3_hash.is_none());

        // Case 2: Cancel recorded in-memory (`canceled_transfers`) before DB update landed.
        let ft_mem = FileTransferRecord {
            transfer_id: "tf_cancel_mem".to_string(),
            msg_id: "m_cancel_mem".to_string(),
            direction: TransferDirection::Send,
            peer_did: alice_did_hex,
            file_name: "b.bin".to_string(),
            rel_path: String::new(),
            total_size: 64,
            chunk_size: DEFAULT_CHUNK_SIZE,
            blake3_hash: None,
            local_path: dir.0.join("b.bin").to_string_lossy().into_owned(),
            chunk_bitmap: Vec::new(),
            transferred: 64,
            state: TransferState::Queued,
            updated_at: 1_001,
            has_remote_copy: false,
        };
        state
            .storage
            .upsert_file_transfer(ft_mem.clone())
            .await
            .expect("upsert ft_mem");
        state
            .canceled_transfers
            .lock()
            .expect("lock canceled")
            .insert("tf_cancel_mem".to_string());
        assert!(
            crate::engine::finalize_local_only_self_transfer(&state, ft_mem, 64, [0xBB; 32], 2_001)
                .await
                .is_none(),
            "in-memory canceled record must not be finalized to Done"
        );
        let after_mem = state
            .storage
            .get_file_transfer("tf_cancel_mem".to_string())
            .await
            .expect("query after_mem")
            .expect("after_mem exists");
        assert_ne!(after_mem.state, TransferState::Done);
    }

    #[tokio::test]
    async fn step3_concurrent_sibling_pull_bypasses_primary_stop_key() {
        let dir = TestDir::new("step3-sibling-pull");
        let (state, alice) = make_state(&dir.0, "Alice");
        let alice_uid = alice.user_id();
        let primary_a_did: DeviceId = [0x11u8; 32];
        let secondary_b_did: DeviceId = [0x22u8; 32];

        let src_file = dir.0.join("concurrent.bin");
        std::fs::write(&src_file, b"concurrent read-only serve").expect("write src");

        state
            .ensure_conversation_for_id(SELF_CONV_ID, 1_000)
            .await
            .expect("ensure self conv");
        state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m_conc".to_string(),
                    conv_id: SELF_CONV_ID.to_string(),
                    sender_uid: id_to_hex(&alice_uid),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::File,
                    content: "concurrent.bin".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Sending,
                    created_at: 1_000,
                    sort_ts: 1_000,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert m_conc");
        state
            .storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: "tf_conc".to_string(),
                msg_id: "m_conc".to_string(),
                direction: TransferDirection::Send,
                peer_did: id_to_hex(&primary_a_did),
                file_name: "concurrent.bin".to_string(),
                rel_path: String::new(),
                total_size: 26,
                chunk_size: DEFAULT_CHUNK_SIZE,
                blake3_hash: None,
                local_path: src_file.to_string_lossy().into_owned(),
                chunk_bitmap: Vec::new(),
                transferred: 0,
                state: TransferState::Transferring,
                updated_at: 1_000,
                has_remote_copy: false,
            })
            .await
            .expect("upsert tf_conc");

        // Primary A's active Stream 0x02 holds the main stop_key `tf_conc`.
        let main_tok = state.register_transfer_stop("tf_conc".to_string());

        // Original target A retrying while active still hits the main stop_key guard.
        let target_a_peer = ControlHandshakeInfo {
            peer_user_id: alice_uid,
            peer_device_id: primary_a_did,
            peer_cert: alice.device_cert(),
            app_version: "0.1.0".to_string(),
            capability_flags: lm_proto::CAP_DEFAULT_DESKTOP,
            presence: PresenceStatus::Online,
            profile_version: 1,
        };
        let a_resp = handle_incoming_file_pull_request(
            &state,
            &target_a_peer,
            FilePullRequest {
                transfer_id: "tf_conc".to_string(),
            },
        )
        .await;
        assert!(
            matches!(a_resp, FilePullResponse::Rejected { ref reason, .. } if reason.contains("正在传输")),
            "same target_did must remain blocked by main stop_key, got {a_resp:?}"
        );

        // Sibling own device B uses `serve:tf_conc:<b_did>` instead of conflicting with `tf_conc`.
        // Because `make_state` has no `net`, reaching `网络引擎未就绪` proves it passed the stop_key guard!
        let sibling_b_peer = ControlHandshakeInfo {
            peer_user_id: alice_uid,
            peer_device_id: secondary_b_did,
            peer_cert: alice.device_cert(),
            app_version: "0.1.0".to_string(),
            capability_flags: lm_proto::CAP_DEFAULT_DESKTOP,
            presence: PresenceStatus::Online,
            profile_version: 1,
        };
        let b_resp = handle_incoming_file_pull_request(
            &state,
            &sibling_b_peer,
            FilePullRequest {
                transfer_id: "tf_conc".to_string(),
            },
        )
        .await;
        assert!(
            matches!(b_resp, FilePullResponse::Rejected { ref reason, .. } if reason.contains("网络引擎未就绪")),
            "sibling device must use independent serve stop_key and not hit 正在传输, got {b_resp:?}"
        );
        assert!(
            state.is_transfer_active("tf_conc"),
            "primary stop_key must remain intact"
        );
        state.unregister_transfer_stop("tf_conc", &main_tok);
    }

    #[tokio::test]
    async fn clock_skew_5min_preserves_causal_order_and_clamps_future_sync() {
        let dir = TestDir::new("clock-skew-5min");
        let (state, alice) = make_state(&dir.0, "Alice");
        let bob_dir = TestDir::new("clock-skew-5min-bob");
        let (_, bob) = make_state(&bob_dir.0, "Bob");
        state
            .record_verified_peer_cert(&bob.device_cert(), Some("Bob"), 1_000)
            .await
            .expect("record bob cert");

        let now_ms = now_unix_ms();
        let now_i64 = now_ms as i64;
        let conv_id = state
            .ensure_dm_conversation(&bob.user_id(), Some("Bob"), now_i64)
            .await
            .expect("ensure dm");
        let bob_peer = ControlHandshakeInfo {
            peer_user_id: bob.user_id(),
            peer_device_id: bob.device_id(),
            peer_cert: bob.device_cert(),
            app_version: "0.1.1".to_string(),
            capability_flags: lm_proto::CAP_DEFAULT_DESKTOP,
            presence: PresenceStatus::Online,
            profile_version: 1,
        };

        // M1: Alice sends at local T
        let m1_sort = state.next_sort_ts(&conv_id, now_i64).await;
        state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m1_alice".to_string(),
                    conv_id: conv_id.clone(),
                    sender_uid: id_to_hex(&alice.user_id()),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::Text,
                    content: "M1 from Alice".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: now_i64,
                    sort_ts: m1_sort,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert m1");

        // M2: Bob replies while Bob's clock is 5 minutes (300_000 ms) behind Alice.
        let m2_origin = now_ms.saturating_sub(300_000);
        let _ = handle_incoming_chat(
            &state,
            &bob_peer,
            ChatMessage {
                msg_id: "m2_bob".to_string(),
                conv_id: conv_id.clone(),
                group_id: None,
                sender_uid: bob.user_id(),
                sender_did: bob.device_id(),
                msg_type: MessageKind::Text,
                content: "M2 from Bob (-5m)".to_string(),
                reply_to_id: None,
                mentions: Vec::new(),
                mention_all: false,
                is_auto_reply: false,
                created_at_ms: m2_origin,
            },
        )
        .await;

        // M3: Alice sends again at T + 5ms.
        let m3_origin = now_i64 + 5;
        let m3_sort = state.next_sort_ts(&conv_id, m3_origin).await;
        state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m3_alice".to_string(),
                    conv_id: conv_id.clone(),
                    sender_uid: id_to_hex(&alice.user_id()),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::Text,
                    content: "M3 from Alice".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: m3_origin,
                    sort_ts: m3_sort,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert m3");

        // M4: Bob replies again at -5m + 10s (still far behind Alice's clock).
        let m4_origin = now_ms.saturating_sub(290_000);
        let _ = handle_incoming_chat(
            &state,
            &bob_peer,
            ChatMessage {
                msg_id: "m4_bob".to_string(),
                conv_id: conv_id.clone(),
                group_id: None,
                sender_uid: bob.user_id(),
                sender_did: bob.device_id(),
                msg_type: MessageKind::Text,
                content: "M4 from Bob (-4m50s)".to_string(),
                reply_to_id: None,
                mentions: Vec::new(),
                mention_all: false,
                is_auto_reply: false,
                created_at_ms: m4_origin,
            },
        )
        .await;

        let mut msgs = state
            .storage
            .list_messages(conv_id.clone(), None, 20)
            .await
            .expect("list messages");
        msgs.reverse();
        assert_eq!(
            msgs.iter().map(|m| m.msg_id.as_str()).collect::<Vec<_>>(),
            vec!["m1_alice", "m2_bob", "m3_alice", "m4_bob"]
        );
        assert!(msgs[0].sort_ts < msgs[1].sort_ts);
        assert!(msgs[1].sort_ts < msgs[2].sort_ts);
        assert!(msgs[2].sort_ts < msgs[3].sort_ts);
        assert_eq!(msgs[1].created_at, m2_origin as i64);
        assert_eq!(msgs[3].created_at, m4_origin as i64);

        let conv = state
            .storage
            .get_conversation(conv_id.clone())
            .await
            .expect("get conv")
            .expect("conv exists");
        assert_eq!(conv.last_msg_id.as_deref(), Some("m4_bob"));
        assert_eq!(conv.last_msg_at, msgs[3].sort_ts);

        // Historical SyncBatch with a far-future clock (+1 hour) must clamp sort_ts to <= local now
        // while keeping raw `created_at` intact.
        let future_origin = now_unix_ms() + 3_600_000;
        let _ = state
            .apply_sync_batch(
                SyncBatch {
                    scope: SyncScope::SelfAccount,
                    messages: vec![ChatMessage {
                        msg_id: "m_future_sync".to_string(),
                        conv_id: conv_id.clone(),
                        group_id: None,
                        sender_uid: bob.user_id(),
                        sender_did: bob.device_id(),
                        msg_type: MessageKind::Text,
                        content: "future skewed sync msg".to_string(),
                        reply_to_id: None,
                        mentions: Vec::new(),
                        mention_all: false,
                        is_auto_reply: false,
                        created_at_ms: future_origin,
                    }],
                    read_receipts: Vec::new(),
                    recalls: Vec::new(),
                    has_more: false,
                    next_since_ts_ms: future_origin,
                    reactions: Vec::new(),
                    card_actions: Vec::new(),
                    raffle_actions: Vec::new(),
                },
                "self:bob",
                bob.device_id(),
            )
            .await
            .expect("apply future sync batch");
        let future_rec = state
            .storage
            .get_message("m_future_sync".to_string())
            .await
            .expect("get future rec")
            .expect("future rec exists");
        assert_eq!(future_rec.created_at, future_origin as i64);
        assert!(
            future_rec.sort_ts <= (now_unix_ms() as i64) + 5_000,
            "far-future SyncBatch message sort_ts must be clamped near local now"
        );
    }

    #[tokio::test]
    async fn historical_file_transfer_meta_sync_preserves_sort_ts_and_latest_conv_msg() {
        let dir = TestDir::new("hist-file-meta-sync");
        let (state, alice) = make_state(&dir.0, "Alice");
        let alice_uid = alice.user_id();
        let own_phone_did: DeviceId = [0x55u8; 32];

        let now_ms = now_unix_ms();
        let now_i64 = now_ms as i64;
        state
            .ensure_conversation_for_id(SELF_CONV_ID, now_i64)
            .await
            .expect("ensure self conv");

        // Today's latest message already sits at the bottom of `self`.
        let today_sort = state.next_sort_ts(SELF_CONV_ID, now_i64).await;
        state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m_today".to_string(),
                    conv_id: SELF_CONV_ID.to_string(),
                    sender_uid: id_to_hex(&alice_uid),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::Text,
                    content: "今天最新消息".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: now_i64,
                    sort_ts: today_sort,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert today msg");

        // A historical 2-day-old file card arrives via FileTransferMetaSync before SyncBatch.
        let two_days_ago_ms = now_ms.saturating_sub(2 * 86_400_000);
        let own_peer = ControlHandshakeInfo {
            peer_user_id: alice_uid,
            peer_device_id: own_phone_did,
            peer_cert: alice.device_cert(),
            app_version: "0.1.1".to_string(),
            capability_flags: lm_proto::CAP_MULTI_DEVICE_FILE_PULL,
            presence: PresenceStatus::Online,
            profile_version: 1,
        };
        handle_incoming_file_transfer_meta_sync(
            &state,
            &own_peer,
            FileTransferMetaSync {
                items: vec![lm_proto::FileTransferMetaItem {
                    transfer_id: "tf_hist_2d".to_string(),
                    msg_id: "m_hist_2d".to_string(),
                    conv_id: SELF_CONV_ID.to_string(),
                    sender_uid: alice_uid,
                    sender_did: own_phone_did,
                    origin_peer_did: own_phone_did,
                    file_name: "两天前归档.pdf".to_string(),
                    rel_path: String::new(),
                    total_size: 4096,
                    chunk_size: DEFAULT_CHUNK_SIZE,
                    blake3_hash: Some([0xAB; 32]),
                    created_at_ms: two_days_ago_ms,
                }],
            },
        )
        .await;

        let hist_rec = state
            .storage
            .get_message("m_hist_2d".to_string())
            .await
            .expect("get hist rec")
            .expect("hist rec exists");
        assert_eq!(hist_rec.created_at, two_days_ago_ms as i64);
        assert_eq!(
            hist_rec.sort_ts, two_days_ago_ms as i64,
            "historical FileTransferMetaSync must preserve historical sort_ts"
        );

        let conv = state
            .storage
            .get_conversation(SELF_CONV_ID.to_string())
            .await
            .expect("get self conv")
            .expect("self conv exists");
        assert_eq!(conv.last_msg_id.as_deref(), Some("m_today"));
        assert_eq!(conv.last_msg_at, today_sort);

        let msgs = state
            .storage
            .list_messages(SELF_CONV_ID.to_string(), None, 10)
            .await
            .expect("list self msgs");
        assert_eq!(
            msgs.iter().map(|m| m.msg_id.as_str()).collect::<Vec<_>>(),
            vec!["m_today", "m_hist_2d"]
        );
    }

    #[tokio::test]
    async fn typing_indicator_normalizes_dm_conv_id_and_preserves_group_conv_id() {
        let dir_bob = TestDir::new("typing-bob");
        let dir_alice = TestDir::new("typing-alice");
        let (bob_state, bob) = make_state(&dir_bob.0, "Bob");
        let (_alice_state, alice) = make_state(&dir_alice.0, "Alice");

        let mut rx = bob_state.events_tx.subscribe();
        let handler = CoreEphemeralHandler::new(Arc::clone(&bob_state));
        let alice_peer = PeerCertIdentity {
            dev_pk: alice.device_keypair().public_key(),
            device_id: alice.device_id(),
        };

        // Alice sends a DM typing indicator addressed from her viewpoint: `dm:<Bob_uid>`.
        let _ = handler
            .handle_frame(
                alice_peer,
                EphemeralFrame::Typing(lm_proto::TypingIndicator {
                    conv_id: dm_conv_id(&bob.user_id()),
                    sender_uid: alice.user_id(),
                    is_typing: true,
                }),
            )
            .await;

        match rx.recv().await.expect("dm typing event emitted") {
            CoreEvent::TypingReceived {
                conv_id,
                sender_uid,
                is_typing,
            } => {
                assert_eq!(conv_id, dm_conv_id(&alice.user_id()));
                assert_eq!(sender_uid, alice.user_id());
                assert!(is_typing);
            }
            other => panic!("unexpected event for dm typing: {other:?}"),
        }

        // Group typing indicator keeps its shared `grp:*` conversation ID intact.
        let group_cid = group_conv_id("team_sync");
        let _ = handler
            .handle_frame(
                alice_peer,
                EphemeralFrame::Typing(lm_proto::TypingIndicator {
                    conv_id: group_cid.clone(),
                    sender_uid: alice.user_id(),
                    is_typing: false,
                }),
            )
            .await;

        match rx.recv().await.expect("group typing event emitted") {
            CoreEvent::TypingReceived {
                conv_id,
                sender_uid,
                is_typing,
            } => {
                assert_eq!(conv_id, group_cid);
                assert_eq!(sender_uid, alice.user_id());
                assert!(!is_typing);
            }
            other => panic!("unexpected event for group typing: {other:?}"),
        }
    }

    #[tokio::test]
    async fn session1_pull_auth_allows_same_account_sibling_and_rejects_cross_account_eve() {
        let dir_a = TestDir::new("s1-pull-auth-a");
        let dir_b = TestDir::new("s1-pull-auth-b");
        let dir_e = TestDir::new("s1-pull-auth-e");
        let (state_a, alice) = make_state(&dir_a.0, "Alice");
        let (_state_b, bob) = make_state(&dir_b.0, "Bob");
        let (_state_e, eve) = make_state(&dir_e.0, "Eve");

        let src_file = dir_a.0.join("report.pdf");
        std::fs::write(&src_file, b"report bytes for bob").expect("write report");

        let dm_bob = dm_conv_id(&bob.user_id());
        state_a
            .ensure_conversation_for_id(&dm_bob, 1_000)
            .await
            .expect("ensure dm bob");
        state_a
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m_dm_bob".to_string(),
                    conv_id: dm_bob,
                    sender_uid: id_to_hex(&alice.user_id()),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::File,
                    content: "report.pdf".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: 1_000,
                    sort_ts: 1_000,
                    extra_json: None,
                },
                Some("report.pdf".to_string()),
            )
            .await
            .expect("insert dm msg");
        state_a
            .storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: "tf_dm_bob".to_string(),
                msg_id: "m_dm_bob".to_string(),
                direction: TransferDirection::Send,
                peer_did: id_to_hex(&bob.device_id()),
                file_name: "report.pdf".to_string(),
                rel_path: String::new(),
                total_size: 20,
                chunk_size: DEFAULT_CHUNK_SIZE,
                blake3_hash: Some(id_to_hex(&[0x11; 32])),
                local_path: src_file.to_string_lossy().into_owned(),
                chunk_bitmap: Vec::new(),
                transferred: 20,
                state: TransferState::Done,
                updated_at: 1_000,
                has_remote_copy: true,
            })
            .await
            .expect("upsert dm transfer");

        // Same-account sibling C must be authorized (reaching `网络引擎未就绪` with no net attached).
        let sibling_c_peer = ControlHandshakeInfo {
            peer_user_id: alice.user_id(),
            peer_device_id: [0xCC; 32],
            peer_cert: alice.device_cert(),
            app_version: "0.1.1".to_string(),
            capability_flags: lm_proto::CAP_DEFAULT_DESKTOP,
            presence: PresenceStatus::Online,
            profile_version: 1,
        };
        let sibling_resp = handle_incoming_file_pull_request(
            &state_a,
            &sibling_c_peer,
            FilePullRequest {
                transfer_id: "tf_dm_bob".to_string(),
            },
        )
        .await;
        assert!(
            matches!(sibling_resp, FilePullResponse::Rejected { ref reason, .. } if reason.contains("网络引擎未就绪")),
            "same-account sibling must pass authorization for Send dm:<B> record, got {sibling_resp:?}"
        );

        // Cross-account non-participant Eve must remain strictly rejected.
        let eve_peer = ControlHandshakeInfo {
            peer_user_id: eve.user_id(),
            peer_device_id: eve.device_id(),
            peer_cert: eve.device_cert(),
            app_version: "0.1.1".to_string(),
            capability_flags: lm_proto::CAP_DEFAULT_DESKTOP,
            presence: PresenceStatus::Online,
            profile_version: 1,
        };
        let eve_resp = handle_incoming_file_pull_request(
            &state_a,
            &eve_peer,
            FilePullRequest {
                transfer_id: "tf_dm_bob".to_string(),
            },
        )
        .await;
        assert!(
            matches!(eve_resp, FilePullResponse::Rejected { ref reason, .. } if reason == "无权拉取该文件"),
            "cross-account Eve must be rejected, got {eve_resp:?}"
        );
    }

    #[test]
    fn session1_pull_error_tracker_preserves_diagnostic_reason_and_offline_origin_message() {
        use crate::engine::PullErrorTracker;

        // Strong origin error must never be overwritten by unreceived sibling error.
        let mut t1 = PullErrorTracker::new(true);
        t1.record_rejection("发送端原文件已移动或删除".to_string(), true, true);
        t1.record_rejection("该设备尚未接收完成该文件".to_string(), false, true);
        assert_eq!(t1.into_message(), "发送端原文件已移动或删除");

        // Canceled reason also beats unreceived sibling even when reported later.
        let mut t2 = PullErrorTracker::new(true);
        t2.record_rejection("该设备尚未接收完成该文件".to_string(), false, true);
        t2.record_rejection("发送端已取消该文件传输".to_string(), true, false);
        assert_eq!(t2.into_message(), "发送端已取消该文件传输");

        // Origin offline + online siblings incomplete/missing -> clear accurate hint.
        let mut t3 = PullErrorTracker::new(false);
        t3.record_rejection("该设备尚未接收完成该文件".to_string(), false, true);
        t3.record_rejection("发送端未找到该文件传输记录".to_string(), false, true);
        assert_eq!(
            t3.into_message(),
            "原发送设备不在线，且其他在线设备尚未下载该文件"
        );
    }

    #[tokio::test]
    async fn session1_file_meta_sync_and_offer_policy_increment_unread_once_for_colleague() {
        let dir_a = TestDir::new("s1-unread-a");
        let dir_b = TestDir::new("s1-unread-b");
        let (state_base, alice) = make_state(&dir_a.0, "Alice");
        let (_state_b, bob) = make_state(&dir_b.0, "Bob");
        let mut cfg = state_base.config.clone();
        cfg.file_policy.auto_accept_max_bytes_override = Some(10);
        cfg.file_policy.manual_confirm_wait_timeout = std::time::Duration::ZERO;
        let state_a = Arc::new(SharedCoreState {
            config: cfg.clone(),
            storage: state_base.storage.clone(),
            identity: RwLock::new(
                CoreIdentity::load_or_create(
                    &dir_a.0.join("identity.key"),
                    "Alice",
                    "Dept",
                    "PC",
                    DeviceType::Desktop,
                )
                .expect("reload alice"),
            ),
            profile: RwLock::new(state_base.profile.read().expect("read profile").clone()),
            network_id: RwLock::new(String::new()),
            network_hash: RwLock::new(lm_crypto::derive_network_hash("")),
            blocked_users: RwLock::new(HashSet::new()),
            revoked_devices: RwLock::new(HashSet::new()),
            pending_revocations: RwLock::new(HashSet::new()),
            device_to_user: RwLock::new(HashMap::new()),
            verified_device_to_user: RwLock::new(HashMap::new()),
            peer_user_pks: RwLock::new(HashMap::new()),
            group_meta_cache: RwLock::new(HashMap::new()),
            group_meta_v2_cache: RwLock::new(HashMap::new()),
            active_pairing: Mutex::new(None),
            nudge_sent_cooldown: Mutex::new(HashMap::new()),
            nudge_recv_cooldown: Mutex::new(HashMap::new()),
            auto_reply_cfg: RwLock::new(cfg.auto_reply.clone()),
            file_policy: RwLock::new(cfg.file_policy.clone()),
            multi_device_file_policy: RwLock::new(
                lm_storage::MultiDeviceFileSettingsConfig::default(),
            ),
            effective_primary_device: RwLock::new(None),
            claimed_transfers: Mutex::new(HashMap::new()),
            burn_deadlines: Mutex::new(HashMap::new()),
            max_sort_ts_by_conv: Mutex::new(HashMap::new()),
            allow_nudge: AtomicBool::new(cfg.allow_nudge),
            send_read_receipts: AtomicBool::new(cfg.send_read_receipts),
            auto_reply_cooldown: Mutex::new(HashMap::new()),
            pending_transfers: Mutex::new(HashMap::new()),
            authorized_pulls: Mutex::new(HashMap::new()),
            active_transfer_stops: Mutex::new(HashMap::new()),
            canceled_transfers: Mutex::new(HashSet::new()),
            raffle_lock: tokio::sync::Mutex::new(()),
            update_manager: Mutex::new(UpdateManagerState::new(
                cfg.app_version.clone(),
                cfg.update_target_platform.clone(),
                &[],
            )),
            share_manager: Mutex::new(ShareManagerState::default()),
            clock_authority: RwLock::new(crate::clock::LocalClockAuthority::new_for_device(
                DeviceType::Desktop,
            )),
            app_locked: AtomicBool::new(false),
            events_tx: state_base.events_tx.clone(),
            outbox_wake_tx: state_base.outbox_wake_tx.clone(),
            send_queue_tx: state_base.send_queue_tx.clone(),
            net: RwLock::new(None),
        });
        state_a.register_verified_device_user(alice.device_id(), alice.user_id());

        let now_ms = now_unix_ms();
        let own_sibling_did: DeviceId = [0x77; 32];
        let own_peer = ControlHandshakeInfo {
            peer_user_id: alice.user_id(),
            peer_device_id: own_sibling_did,
            peer_cert: alice.device_cert(),
            app_version: "0.1.1".to_string(),
            capability_flags: lm_proto::CAP_MULTI_DEVICE_FILE_PULL,
            presence: PresenceStatus::Online,
            profile_version: 1,
        };
        let bob_conv = dm_conv_id(&bob.user_id());

        // 1. Fresh colleague FileTransferMetaSync increments unread once; duplicate does not double.
        let item_fresh = lm_proto::FileTransferMetaItem {
            transfer_id: "tf_colleague_fresh".to_string(),
            msg_id: "m_colleague_fresh".to_string(),
            conv_id: bob_conv.clone(),
            sender_uid: bob.user_id(),
            sender_did: bob.device_id(),
            origin_peer_did: bob.device_id(),
            file_name: "spec.pdf".to_string(),
            rel_path: String::new(),
            total_size: 4096,
            chunk_size: DEFAULT_CHUNK_SIZE,
            blake3_hash: Some([0x22; 32]),
            created_at_ms: now_ms,
        };
        handle_incoming_file_transfer_meta_sync(
            &state_a,
            &own_peer,
            FileTransferMetaSync {
                items: vec![item_fresh.clone()],
            },
        )
        .await;
        handle_incoming_file_transfer_meta_sync(
            &state_a,
            &own_peer,
            FileTransferMetaSync {
                items: vec![item_fresh],
            },
        )
        .await;
        assert_eq!(
            state_a
                .storage
                .get_conversation(bob_conv.clone())
                .await
                .expect("get bob conv")
                .expect("bob conv exists")
                .unread_count,
            1
        );

        // 2. Historical colleague FileTransferMetaSync must NOT bump unread.
        handle_incoming_file_transfer_meta_sync(
            &state_a,
            &own_peer,
            FileTransferMetaSync {
                items: vec![lm_proto::FileTransferMetaItem {
                    transfer_id: "tf_colleague_hist".to_string(),
                    msg_id: "m_colleague_hist".to_string(),
                    conv_id: bob_conv.clone(),
                    sender_uid: bob.user_id(),
                    sender_did: bob.device_id(),
                    origin_peer_did: bob.device_id(),
                    file_name: "old.pdf".to_string(),
                    rel_path: String::new(),
                    total_size: 2048,
                    chunk_size: DEFAULT_CHUNK_SIZE,
                    blake3_hash: Some([0x33; 32]),
                    created_at_ms: now_ms.saturating_sub(3_600_000),
                }],
            },
        )
        .await;
        assert_eq!(
            state_a
                .storage
                .get_conversation(bob_conv.clone())
                .await
                .expect("get bob conv after hist")
                .expect("bob conv exists")
                .unread_count,
            1
        );

        // 3. Own-account FileTransferMetaSync (sender_uid == local_uid) must NOT bump unread.
        handle_incoming_file_transfer_meta_sync(
            &state_a,
            &own_peer,
            FileTransferMetaSync {
                items: vec![lm_proto::FileTransferMetaItem {
                    transfer_id: "tf_self_note".to_string(),
                    msg_id: "m_self_note".to_string(),
                    conv_id: SELF_CONV_ID.to_string(),
                    sender_uid: alice.user_id(),
                    sender_did: own_sibling_did,
                    origin_peer_did: own_sibling_did,
                    file_name: "self.txt".to_string(),
                    rel_path: String::new(),
                    total_size: 128,
                    chunk_size: DEFAULT_CHUNK_SIZE,
                    blake3_hash: Some([0x55; 32]),
                    created_at_ms: now_ms,
                }],
            },
        )
        .await;
        assert_eq!(
            state_a
                .storage
                .get_conversation(SELF_CONV_ID.to_string())
                .await
                .expect("get self conv")
                .expect("self conv exists")
                .unread_count,
            0
        );

        // 4. Large colleague offer in CoreFileOfferPolicy increments unread once; second file with
        //    the same msg_id (folder) does NOT double-increment.
        state_a.register_verified_device_user(bob.device_id(), bob.user_id());
        let policy = CoreFileOfferPolicy::new(Arc::clone(&state_a));
        for tid in ["tf_big_1", "tf_big_2"] {
            let offer = FileOffer {
                transfer_id: tid.to_string(),
                msg_id: "m_big_folder".to_string(),
                file_id: tid.to_string(),
                file_name: format!("{tid}.bin"),
                rel_path: format!("Folder/{tid}.bin"),
                size: 1024,
                chunk_size: DEFAULT_CHUNK_SIZE,
                blake3_file_hash: [0x44; 32],
                is_cas_media: false,
                mime_type: "application/octet-stream".to_string(),
            };
            let decision = policy
                .decide_offer(bob.device_id(), &offer, &dir_a.0.join(tid), false)
                .await;
            assert!(matches!(decision, FileOfferDecision::Reject { .. }));
        }
        assert_eq!(
            state_a
                .storage
                .get_conversation(bob_conv)
                .await
                .expect("get bob conv after big offer")
                .expect("bob conv exists")
                .unread_count,
            2,
            "unread should increase from 1 to 2 for one new folder msg_id"
        );
    }

    #[tokio::test]
    async fn session11_burn_recall_no_resurrection_and_multidevice_reveal_sync() {
        use crate::burn::{
            BURN_IMAGE_PLACEHOLDER, BurnExtra, BurnImageWireEnvelope, schedule_burn_deadline,
            write_burn_media_atomic,
        };
        use crate::state::encode_base64;
        use lm_proto::BurnRevealSync;

        const TINY_PNG: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];

        let dir_alice = TestDir::new("s11-fix-alice");
        let dir_bob = TestDir::new("s11-fix-bob");
        let dir_eve = TestDir::new("s11-fix-eve");
        let (_state_a, alice) = make_state(&dir_alice.0, "Alice");
        let (state_b, bob) = make_state(&dir_bob.0, "Bob");
        let (_state_e, eve) = make_state(&dir_eve.0, "Eve");

        let now_ms = now_unix_ms() as i64;
        let conv_with_alice = dm_conv_id(&alice.user_id());
        let bob_burn_dir = state_b.storage.layout().burn_media_dir();

        state_b
            .storage
            .upsert_conversation(ConversationRecord {
                conv_id: conv_with_alice.clone(),
                conv_type: ConversationType::Dm,
                title: "Alice".to_string(),
                is_pinned: false,
                is_muted: false,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: now_ms,
                is_hidden: false,
            })
            .await
            .expect("upsert dm conv");

        let alice_peer = peer_info(&alice);
        let eve_peer = peer_info(&eve);

        // 1. Incoming `MessageRecall` removes `burn_media/` file and clears deadline.
        let file_recall = write_burn_media_atomic(&bob_burn_dir, "m_burn_recall", "png", TINY_PNG)
            .expect("write recall burn png");
        let path_recall = bob_burn_dir.join(&file_recall);
        let extra_recall = BurnExtra::new_unrevealed_image(
            30,
            file_recall,
            "image/png".into(),
            TINY_PNG.len() as u64,
        )
        .to_extra_json()
        .expect("serialize extra");
        state_b
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m_burn_recall".into(),
                    conv_id: conv_with_alice.clone(),
                    sender_uid: id_to_hex(&alice.user_id()),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::Image,
                    content: BURN_IMAGE_PLACEHOLDER.into(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: now_ms,
                    sort_ts: now_ms,
                    extra_json: Some(extra_recall),
                },
                None,
            )
            .await
            .expect("insert recall msg");
        schedule_burn_deadline(&state_b, "m_burn_recall".into(), now_ms + 30_000);
        assert!(path_recall.exists());

        handle_incoming_recall(
            &state_b,
            &alice_peer,
            MessageRecall {
                msg_id: "m_burn_recall".into(),
                conv_id: conv_with_alice.clone(),
                sender_uid: alice.user_id(),
                recalled_at_ms: now_ms as u64,
            },
        )
        .await;
        assert!(
            !path_recall.exists(),
            "recall must physically delete burn_media file"
        );
        assert!(
            !state_b
                .burn_deadlines
                .lock()
                .unwrap()
                .contains_key("m_burn_recall"),
            "recall must clear burn_deadlines entry"
        );

        // 2. Stale unburned `SyncBatch` must NOT resurrect burned/recalled/expired images on disk.
        let stale_img_env = serde_json::to_string(&BurnImageWireEnvelope {
            limes_kind: "burn_image".into(),
            ttl_secs: 30,
            mime_type: "image/png".into(),
            size_bytes: TINY_PNG.len() as u64,
            data_b64: encode_base64(TINY_PNG),
            revealed_at_ms: None,
            expires_at_ms: None,
            burned: false,
        })
        .expect("serialize env");

        // 2a. Already-recalled message
        state_b
            .apply_sync_batch(
                SyncBatch {
                    scope: SyncScope::SelfAccount,
                    messages: vec![ChatMessage {
                        msg_id: "m_burn_recall".into(),
                        conv_id: conv_with_alice.clone(),
                        group_id: None,
                        sender_uid: alice.user_id(),
                        sender_did: alice.device_id(),
                        msg_type: MessageKind::Image,
                        content: stale_img_env.clone(),
                        reply_to_id: None,
                        mentions: Vec::new(),
                        mention_all: false,
                        is_auto_reply: false,
                        created_at_ms: now_ms as u64,
                    }],
                    recalls: vec![],
                    read_receipts: vec![],
                    reactions: vec![],
                    card_actions: vec![],
                    raffle_actions: vec![],
                    next_since_ts_ms: now_ms as u64,
                    has_more: false,
                },
                "self",
                alice.device_id(),
            )
            .await
            .expect("apply stale sync for recalled");
        assert!(
            !path_recall.exists(),
            "stale SyncBatch must never rewrite recalled burn image"
        );

        // 2b. Already-burned message
        let burned_extra = BurnExtra {
            ttl_secs: 30,
            revealed_at_ms: Some(now_ms - 40_000),
            expires_at_ms: Some(now_ms - 10_000),
            burned: true,
            media_file: None,
            media_mime: None,
            media_size: None,
        }
        .to_extra_json()
        .expect("burned extra");
        state_b
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m_burn_done".into(),
                    conv_id: conv_with_alice.clone(),
                    sender_uid: id_to_hex(&alice.user_id()),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::Image,
                    content: String::new(),
                    reply_to_id: None,
                    status: MessageStatus::Read,
                    created_at: now_ms - 40_000,
                    sort_ts: now_ms - 40_000,
                    extra_json: Some(burned_extra),
                },
                None,
            )
            .await
            .expect("insert burned msg");
        state_b
            .apply_sync_batch(
                SyncBatch {
                    scope: SyncScope::SelfAccount,
                    messages: vec![ChatMessage {
                        msg_id: "m_burn_done".into(),
                        conv_id: conv_with_alice.clone(),
                        group_id: None,
                        sender_uid: alice.user_id(),
                        sender_did: alice.device_id(),
                        msg_type: MessageKind::Image,
                        content: stale_img_env,
                        reply_to_id: None,
                        mentions: Vec::new(),
                        mention_all: false,
                        is_auto_reply: false,
                        created_at_ms: (now_ms - 40_000) as u64,
                    }],
                    recalls: vec![],
                    read_receipts: vec![],
                    reactions: vec![],
                    card_actions: vec![],
                    raffle_actions: vec![],
                    next_since_ts_ms: now_ms as u64,
                    has_more: false,
                },
                "self",
                alice.device_id(),
            )
            .await
            .expect("apply stale sync for burned");
        assert!(
            !bob_burn_dir.join("m_burn_done.png").exists(),
            "stale SyncBatch must never resurrect burned image"
        );

        // 2c. Expired unburned envelope arriving for the first time
        let expired_env = serde_json::to_string(&BurnImageWireEnvelope {
            limes_kind: "burn_image".into(),
            ttl_secs: 10,
            mime_type: "image/png".into(),
            size_bytes: TINY_PNG.len() as u64,
            data_b64: encode_base64(TINY_PNG),
            revealed_at_ms: Some(now_ms - 20_000),
            expires_at_ms: Some(now_ms - 10_000),
            burned: false,
        })
        .expect("serialize expired env");
        let expired_rec = state_b
            .hydrate_incoming_chat_record(
                &ChatMessage {
                    msg_id: "m_burn_expired_env".into(),
                    conv_id: conv_with_alice.clone(),
                    group_id: None,
                    sender_uid: alice.user_id(),
                    sender_did: alice.device_id(),
                    msg_type: MessageKind::Image,
                    content: expired_env,
                    reply_to_id: None,
                    mentions: Vec::new(),
                    mention_all: false,
                    is_auto_reply: false,
                    created_at_ms: (now_ms - 20_000) as u64,
                },
                conv_with_alice.clone(),
                now_ms,
                now_ms - 20_000,
            )
            .await
            .expect("expired burn_image should produce tombstone record");
        assert!(
            !bob_burn_dir.join("m_burn_expired_env.png").exists(),
            "expired burn image envelope must never be written to disk"
        );
        assert!(
            BurnExtra::parse(expired_rec.extra_json.as_deref().expect("extra"))
                .expect("burn extra")
                .burned
        );

        // 2d. `apply_sync_batch` recalls loop removes `burn_media/` file and deadline.
        let file_sync_recall =
            write_burn_media_atomic(&bob_burn_dir, "m_burn_sync_recall", "png", TINY_PNG)
                .expect("write sync recall png");
        let path_sync_recall = bob_burn_dir.join(&file_sync_recall);
        let extra_sync_recall = BurnExtra::new_unrevealed_image(
            30,
            file_sync_recall,
            "image/png".into(),
            TINY_PNG.len() as u64,
        )
        .to_extra_json()
        .expect("extra");
        state_b
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m_burn_sync_recall".into(),
                    conv_id: conv_with_alice.clone(),
                    sender_uid: id_to_hex(&alice.user_id()),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::Image,
                    content: BURN_IMAGE_PLACEHOLDER.into(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: now_ms,
                    sort_ts: now_ms,
                    extra_json: Some(extra_sync_recall),
                },
                None,
            )
            .await
            .expect("insert sync recall msg");
        schedule_burn_deadline(&state_b, "m_burn_sync_recall".into(), now_ms + 30_000);
        state_b
            .apply_sync_batch(
                SyncBatch {
                    scope: SyncScope::SelfAccount,
                    messages: vec![],
                    recalls: vec![MessageRecall {
                        msg_id: "m_burn_sync_recall".into(),
                        conv_id: conv_with_alice.clone(),
                        sender_uid: alice.user_id(),
                        recalled_at_ms: now_ms as u64,
                    }],
                    read_receipts: vec![],
                    reactions: vec![],
                    card_actions: vec![],
                    raffle_actions: vec![],
                    next_since_ts_ms: now_ms as u64,
                    has_more: false,
                },
                "self",
                alice.device_id(),
            )
            .await
            .expect("apply sync recall");
        assert!(!path_sync_recall.exists());
        assert!(
            !state_b
                .burn_deadlines
                .lock()
                .unwrap()
                .contains_key("m_burn_sync_recall")
        );

        // 3. Multi-device reveal sync: sender (Alice) reconnecting to receiver's 2nd device (Bob)
        //    carrying `reader_uid = Bob` must advance countdown, while sender-spoof and Eve fail.
        let unrevealed_extra = BurnExtra::new_unrevealed(60)
            .to_extra_json()
            .expect("unrevealed extra");
        state_b
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m_burn_reveal_md".into(),
                    conv_id: conv_with_alice.clone(),
                    sender_uid: id_to_hex(&alice.user_id()),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::Text,
                    content: "top secret".into(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: now_ms,
                    sort_ts: now_ms,
                    extra_json: Some(unrevealed_extra),
                },
                None,
            )
            .await
            .expect("insert reveal msg");

        // Spoofed reader_uid == sender_uid (Alice) must be rejected.
        handle_incoming_burn_reveal_sync(
            &state_b,
            &alice_peer,
            BurnRevealSync {
                msg_id: "m_burn_reveal_md".into(),
                conv_id: dm_conv_id(&bob.user_id()),
                reader_uid: alice.user_id(),
                revealed_at_ms: now_ms,
                expires_at_ms: now_ms + 30_000,
            },
        )
        .await;
        // Non-participant Eve must be rejected.
        handle_incoming_burn_reveal_sync(
            &state_b,
            &eve_peer,
            BurnRevealSync {
                msg_id: "m_burn_reveal_md".into(),
                conv_id: conv_with_alice.clone(),
                reader_uid: bob.user_id(),
                revealed_at_ms: now_ms,
                expires_at_ms: now_ms + 30_000,
            },
        )
        .await;
        let still_locked = state_b
            .storage
            .get_message("m_burn_reveal_md".into())
            .await
            .expect("get msg")
            .expect("msg exists");
        assert!(
            BurnExtra::parse(still_locked.extra_json.as_deref().unwrap())
                .unwrap()
                .revealed_at_ms
                .is_none(),
            "spoofed or non-participant BurnRevealSync must be rejected"
        );

        // Legitimate catch-up from sender (Alice) to Bob's second device with reader_uid = Bob.
        handle_incoming_burn_reveal_sync(
            &state_b,
            &alice_peer,
            BurnRevealSync {
                msg_id: "m_burn_reveal_md".into(),
                conv_id: dm_conv_id(&bob.user_id()),
                reader_uid: bob.user_id(),
                revealed_at_ms: now_ms,
                expires_at_ms: now_ms + 30_000,
            },
        )
        .await;
        let revealed = state_b
            .storage
            .get_message("m_burn_reveal_md".into())
            .await
            .expect("get msg after sync")
            .expect("msg exists");
        let parsed = BurnExtra::parse(revealed.extra_json.as_deref().unwrap()).unwrap();
        assert_eq!(parsed.revealed_at_ms, Some(now_ms));
        assert_eq!(parsed.expires_at_ms, Some(now_ms + 30_000));
        assert!(
            state_b
                .burn_deadlines
                .lock()
                .unwrap()
                .contains_key("m_burn_reveal_md")
        );
    }

    #[tokio::test]
    async fn session12_malformed_burn_envelopes_clock_skew_expired_events_and_reactions() {
        use crate::burn::{
            BurnExtra, BurnImageWireEnvelope, BurnTextWireEnvelope, merge_burn_extra_states,
        };
        use crate::state::encode_base64;
        use lm_proto::{BurnRevealSync, MessageReaction};

        let dir_alice = TestDir::new("s12-h-alice");
        let dir_bob = TestDir::new("s12-h-bob");
        let (_state_a, alice) = make_state(&dir_alice.0, "Alice");
        let (state_b, bob) = make_state(&dir_bob.0, "Bob");
        let mut bob_rx = state_b.events_tx.subscribe();

        let now_ms = now_unix_ms() as i64;
        let conv_dm = dm_conv_id(&alice.user_id());
        let conv_grp = "grp:g_noburn".to_string();
        for (cid, ctype, title) in [
            (conv_dm.clone(), ConversationType::Dm, "Alice"),
            (conv_grp.clone(), ConversationType::Group, "NoBurnGroup"),
            ("self".to_string(), ConversationType::SelfChat, "Self"),
        ] {
            state_b
                .storage
                .upsert_conversation(ConversationRecord {
                    conv_id: cid,
                    conv_type: ctype,
                    title: title.to_string(),
                    is_pinned: false,
                    is_muted: false,
                    unread_count: 0,
                    last_msg_id: None,
                    last_msg_at: now_ms,
                    is_hidden: false,
                })
                .await
                .unwrap();
        }
        let alice_peer = peer_info(&alice);
        let bob_peer = peer_info(&bob);

        // 1. Non-DM, invalid TTL, corrupt JSON, and mismatched msg_type must be dropped (never plain fallback).
        let valid_text_json = serde_json::to_string(&BurnTextWireEnvelope {
            limes_kind: "burn_text".into(),
            ttl_secs: 30,
            text: "SECRET_NEVER_STORE".into(),
            revealed_at_ms: None,
            expires_at_ms: None,
            burned: false,
        })
        .unwrap();
        let bad_ttl_json = serde_json::json!({
            "limes_kind": "burn_text",
            "ttl_secs": 2,
            "text": "BAD_TTL_SECRET"
        })
        .to_string();
        let corrupt_burn_json = serde_json::json!({
            "limes_kind": "burn_image",
            "ttl_secs": "not-a-number",
            "data_b64": "AAAA"
        })
        .to_string();

        for (mid, cid, kind, content) in [
            (
                "m_grp_burn",
                conv_grp.as_str(),
                MessageKind::Text,
                valid_text_json.as_str(),
            ),
            (
                "m_self_burn",
                "self",
                MessageKind::Text,
                valid_text_json.as_str(),
            ),
            (
                "m_bad_ttl",
                conv_dm.as_str(),
                MessageKind::Text,
                bad_ttl_json.as_str(),
            ),
            (
                "m_corrupt",
                conv_dm.as_str(),
                MessageKind::Image,
                corrupt_burn_json.as_str(),
            ),
            (
                "m_wrong_kind",
                conv_dm.as_str(),
                MessageKind::Image,
                valid_text_json.as_str(),
            ),
        ] {
            let is_self_conv = cid == "self";
            let (peer_ref, sender_uid, sender_did) = if is_self_conv {
                (&bob_peer, bob.user_id(), bob.device_id())
            } else {
                (&alice_peer, alice.user_id(), alice.device_id())
            };
            let wire = ChatMessage {
                msg_id: mid.to_string(),
                conv_id: cid.to_string(),
                group_id: cid.strip_prefix("grp:").map(ToString::to_string),
                sender_uid,
                sender_did,
                msg_type: kind,
                content: content.to_string(),
                reply_to_id: None,
                mentions: Vec::new(),
                mention_all: false,
                is_auto_reply: false,
                created_at_ms: now_ms as u64,
            };
            assert!(
                state_b
                    .hydrate_incoming_chat_record(&wire, cid.to_string(), now_ms, now_ms)
                    .await
                    .is_none(),
                "invalid burn frame {mid} must return None"
            );
            assert!(
                handle_incoming_chat(&state_b, peer_ref, wire)
                    .await
                    .is_none()
            );
            assert!(
                state_b
                    .storage
                    .get_message(mid.to_string())
                    .await
                    .unwrap()
                    .is_none(),
                "invalid burn frame {mid} must never be persisted"
            );
        }

        // 2. Empty / bad-magic BurnImageWireEnvelope in eligible DM -> burned tombstone, never raw JSON.
        for (mid, b64) in [
            ("m_img_empty", String::new()),
            ("m_img_bad_magic", encode_base64(b"NOT_AN_IMAGE_PAYLOAD")),
        ] {
            let env = serde_json::to_string(&BurnImageWireEnvelope {
                limes_kind: "burn_image".into(),
                ttl_secs: 30,
                mime_type: "image/png".into(),
                size_bytes: 16,
                data_b64: b64,
                revealed_at_ms: None,
                expires_at_ms: None,
                burned: false,
            })
            .unwrap();
            let rec = state_b
                .hydrate_incoming_chat_record(
                    &ChatMessage {
                        msg_id: mid.to_string(),
                        conv_id: conv_dm.clone(),
                        group_id: None,
                        sender_uid: alice.user_id(),
                        sender_did: alice.device_id(),
                        msg_type: MessageKind::Image,
                        content: env,
                        reply_to_id: None,
                        mentions: Vec::new(),
                        mention_all: false,
                        is_auto_reply: false,
                        created_at_ms: now_ms as u64,
                    },
                    conv_dm.clone(),
                    now_ms,
                    now_ms,
                )
                .await
                .expect("should produce tombstone");
            assert_eq!(rec.content, "");
            let burn = BurnExtra::parse(rec.extra_json.as_deref().unwrap()).unwrap();
            assert!(burn.burned);
            assert!(burn.media_file.is_none());
        }

        // 3. Expired incoming burn_text -> tombstone in SQLite, zero unread increment, no MessageReceived!
        while bob_rx.try_recv().is_ok() {}
        let expired_text_env = serde_json::to_string(&BurnTextWireEnvelope {
            limes_kind: "burn_text".into(),
            ttl_secs: 10,
            text: "EXPIRED_PLAINTEXT_MUST_DROP".into(),
            revealed_at_ms: Some(now_ms - 30_000),
            expires_at_ms: Some(now_ms - 20_000),
            burned: false,
        })
        .unwrap();
        let _ack = handle_incoming_chat(
            &state_b,
            &alice_peer,
            ChatMessage {
                msg_id: "m_expired_text_drop".into(),
                conv_id: conv_dm.clone(),
                group_id: None,
                sender_uid: alice.user_id(),
                sender_did: alice.device_id(),
                msg_type: MessageKind::Text,
                content: expired_text_env,
                reply_to_id: None,
                mentions: Vec::new(),
                mention_all: false,
                is_auto_reply: false,
                created_at_ms: (now_ms - 30_000) as u64,
            },
        )
        .await;
        let stored_exp = state_b
            .storage
            .get_message("m_expired_text_drop".into())
            .await
            .unwrap()
            .expect("tombstone persisted");
        assert_eq!(stored_exp.content, "");
        assert!(
            BurnExtra::parse(stored_exp.extra_json.as_deref().unwrap())
                .unwrap()
                .burned
        );
        let conv_after_exp = state_b
            .storage
            .get_conversation(conv_dm.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(conv_after_exp.unread_count, 0);
        let mut saw_msg_received = false;
        while let Ok(ev) = bob_rx.try_recv() {
            if matches!(ev, CoreEvent::MessageReceived { .. }) {
                saw_msg_received = true;
            }
        }
        assert!(
            !saw_msg_received,
            "expired burn message must not emit CoreEvent::MessageReceived"
        );

        // 4. Clock skew: remote BurnRevealSync 10 min ahead is clamped to <= local_now + ttl_secs.
        state_b
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m_skew_burn".into(),
                    conv_id: conv_dm.clone(),
                    sender_uid: id_to_hex(&alice.user_id()),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::Text,
                    content: "secret".into(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: now_ms,
                    sort_ts: now_ms,
                    extra_json: Some(BurnExtra::new_unrevealed(20).to_extra_json().unwrap()),
                },
                None,
            )
            .await
            .unwrap();
        let before_sync = now_unix_ms() as i64;
        handle_incoming_burn_reveal_sync(
            &state_b,
            &alice_peer,
            BurnRevealSync {
                msg_id: "m_skew_burn".into(),
                conv_id: dm_conv_id(&bob.user_id()),
                reader_uid: bob.user_id(),
                revealed_at_ms: before_sync + 600_000,
                expires_at_ms: before_sync + 620_000,
            },
        )
        .await;
        let after_sync = now_unix_ms() as i64;
        let skewed_rec = state_b
            .storage
            .get_message("m_skew_burn".into())
            .await
            .unwrap()
            .unwrap();
        let skewed_burn = BurnExtra::parse(skewed_rec.extra_json.as_deref().unwrap()).unwrap();
        assert!(
            skewed_burn.expires_at_ms.unwrap() <= after_sync + 20_000,
            "clamped expiry must not exceed local_now + ttl_secs"
        );
        assert!(skewed_burn.revealed_at_ms.unwrap() <= skewed_burn.expires_at_ms.unwrap());

        // 5. Incoming reaction on burn message is ignored.
        handle_incoming_reaction(
            &state_b,
            &alice_peer,
            MessageReaction {
                msg_id: "m_skew_burn".into(),
                conv_id: conv_dm.clone(),
                user_id: alice.user_id(),
                emoji: "👍".into(),
                removed: false,
                updated_at_ms: after_sync as u64,
            },
        )
        .await;
        assert!(
            state_b
                .storage
                .list_reactions_for_messages(vec!["m_skew_burn".into()])
                .await
                .unwrap()
                .is_empty()
        );

        // 6. apply_sync_batch remote burned=true preserves revealed_at_ms & expires_at_ms on local burned row.
        state_b
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m_relay_burned".into(),
                    conv_id: conv_dm.clone(),
                    sender_uid: id_to_hex(&alice.user_id()),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::Text,
                    content: "relay secret".into(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: now_ms - 60_000,
                    sort_ts: now_ms - 60_000,
                    extra_json: Some(BurnExtra::new_unrevealed(10).to_extra_json().unwrap()),
                },
                None,
            )
            .await
            .unwrap();
        let remote_rev = now_ms - 50_000;
        let remote_exp = now_ms - 40_000;
        let remote_burned_json = BurnExtra {
            ttl_secs: 10,
            revealed_at_ms: Some(remote_rev),
            expires_at_ms: Some(remote_exp),
            burned: true,
            media_file: None,
            media_mime: None,
            media_size: None,
        }
        .to_extra_json()
        .unwrap();
        assert!(
            merge_burn_extra_states(
                &BurnExtra::new_unrevealed(10).to_extra_json().unwrap(),
                &remote_burned_json,
                now_ms,
            )
            .is_some()
        );
        let remote_env = serde_json::to_string(&BurnTextWireEnvelope {
            limes_kind: "burn_text".into(),
            ttl_secs: 10,
            text: String::new(),
            revealed_at_ms: Some(remote_rev),
            expires_at_ms: Some(remote_exp),
            burned: true,
        })
        .unwrap();
        state_b
            .apply_sync_batch(
                SyncBatch {
                    scope: SyncScope::SelfAccount,
                    messages: vec![ChatMessage {
                        msg_id: "m_relay_burned".into(),
                        conv_id: conv_dm,
                        group_id: None,
                        sender_uid: alice.user_id(),
                        sender_did: alice.device_id(),
                        msg_type: MessageKind::Text,
                        content: remote_env,
                        reply_to_id: None,
                        mentions: Vec::new(),
                        mention_all: false,
                        is_auto_reply: false,
                        created_at_ms: (now_ms - 60_000) as u64,
                    }],
                    recalls: vec![],
                    read_receipts: vec![],
                    reactions: vec![],
                    card_actions: vec![],
                    raffle_actions: vec![],
                    next_since_ts_ms: now_ms as u64,
                    has_more: false,
                },
                "self",
                alice.device_id(),
            )
            .await
            .unwrap();
        let relay_after = state_b
            .storage
            .get_message("m_relay_burned".into())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(relay_after.content, "");
        let relay_burn = BurnExtra::parse(relay_after.extra_json.as_deref().unwrap()).unwrap();
        assert!(relay_burn.burned);
        assert_eq!(relay_burn.revealed_at_ms, Some(remote_rev));
        assert_eq!(relay_burn.expires_at_ms, Some(remote_exp));
    }

    #[tokio::test]
    async fn session12_sync_self_account_gates_burn_messages_by_capability() {
        use crate::burn::BurnExtra;
        use lm_proto::{CAP_BURN_MESSAGE, CAP_DEFAULT_ANDROID, CAP_DEFAULT_DESKTOP, SyncRequest};

        let dir_host = TestDir::new("s12-sync-burn-host");
        let (state, host) = make_state(&dir_host.0, "Host");
        let peer_uid_hex = "aa".repeat(32);
        let conv_id = format!("dm:{peer_uid_hex}");
        let now_ms = now_unix_ms() as i64;

        state
            .storage
            .upsert_conversation(ConversationRecord {
                conv_id: conv_id.clone(),
                conv_type: ConversationType::Dm,
                title: "Peer".into(),
                is_pinned: false,
                is_muted: false,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: now_ms,
                is_hidden: false,
            })
            .await
            .unwrap();

        let burn_extra = BurnExtra::new_unrevealed(30).to_extra_json().unwrap();
        for (mid, status, content, extra, ts) in [
            (
                "m_sync_normal",
                MessageStatus::Delivered,
                "normal hello",
                None,
                now_ms - 3,
            ),
            (
                "m_sync_burn_live",
                MessageStatus::Delivered,
                "burn secret",
                Some(burn_extra.clone()),
                now_ms - 2,
            ),
            (
                "m_sync_burn_recalled",
                MessageStatus::Recalled,
                "",
                Some(burn_extra),
                now_ms - 1,
            ),
        ] {
            state
                .storage
                .insert_message(
                    MessageRecord {
                        msg_id: mid.into(),
                        conv_id: conv_id.clone(),
                        sender_uid: id_to_hex(&host.user_id()),
                        sender_did: id_to_hex(&host.device_id()),
                        msg_type: MessageType::Text,
                        content: content.into(),
                        reply_to_id: None,
                        status,
                        created_at: ts,
                        sort_ts: ts,
                        extra_json: extra,
                    },
                    None,
                )
                .await
                .unwrap();
        }

        let mut incapable_peer = peer_info(&host);
        incapable_peer.peer_device_id = [0x91; 32];
        incapable_peer.capability_flags = CAP_DEFAULT_ANDROID & !CAP_BURN_MESSAGE;

        let mut android_capable_peer = peer_info(&host);
        android_capable_peer.peer_device_id = [0x93; 32];
        android_capable_peer.capability_flags = CAP_DEFAULT_ANDROID;

        let mut capable_peer = peer_info(&host);
        capable_peer.peer_device_id = [0x92; 32];
        capable_peer.capability_flags = CAP_DEFAULT_DESKTOP;

        let req = SyncRequest {
            scope: SyncScope::SelfAccount,
            since_ts_ms: 0,
            limit: 50,
        };

        let batch_incapable = handle_incoming_sync_request(&state, &incapable_peer, req.clone())
            .await
            .expect("incapable sync batch");
        assert_eq!(batch_incapable.messages.len(), 1);
        assert_eq!(batch_incapable.messages[0].msg_id, "m_sync_normal");
        assert!(
            batch_incapable.recalls.is_empty(),
            "recall for skipped burn message must not be pushed to incapable peer"
        );

        let batch_android =
            handle_incoming_sync_request(&state, &android_capable_peer, req.clone())
                .await
                .expect("android capable sync batch");
        assert_eq!(
            batch_android.messages.len(),
            3,
            "Android with CAP_BURN_MESSAGE must receive synced burn messages"
        );
        assert_eq!(batch_android.recalls.len(), 1);

        let batch_desktop = handle_incoming_sync_request(&state, &capable_peer, req)
            .await
            .expect("desktop sync batch");
        let desktop_ids: HashSet<&str> = batch_desktop
            .messages
            .iter()
            .map(|m| m.msg_id.as_str())
            .collect();
        assert!(desktop_ids.contains("m_sync_normal"));
        assert!(desktop_ids.contains("m_sync_burn_live"));
        assert!(desktop_ids.contains("m_sync_burn_recalled"));
        assert_eq!(batch_desktop.recalls.len(), 1);
        assert_eq!(batch_desktop.recalls[0].msg_id, "m_sync_burn_recalled");
    }
}
