//! Comprehensive wire-format codec and validation tests for `lm-proto`.

use lm_proto::{
    BridgeGossip, CAP_ALLOW_RELAY, CAP_CLIPBOARD, CAP_COLLAB_CARDS, CAP_DEFAULT_ANDROID,
    CAP_DEFAULT_DESKTOP, CAP_FOLDER_STREAM, CAP_INTERACTIVE_RAFFLE, CAP_NUDGE,
    CAP_ON_DEMAND_FILE_PULL, CAP_REACTIONS, CardAction, CardActionKind, ChatMessage,
    ClipboardPayload, ClipboardSync, ControlFrame, ControlHello, ControlHelloAck,
    DEFAULT_CHUNK_SIZE, DEFAULT_DISCOVERY_PORT, DEFAULT_QUIC_PORT, DeliveryAck, DeviceCert,
    DeviceRevocation, DeviceType, DiscoveryBeacon, E2eeHello, E2eeHelloAck, EphemeralFrame,
    FileAccept, FileChunk, FileComplete, FileOffer, FilePullRequest, FilePullResponse, FileReject,
    FileRejectReason, FileTransferFrame, GOSSIP_TTL, GroupAnnouncement, GroupMetaSync,
    HandshakeRejectReason, MAX_CONTROL_FRAME_BYTES, MAX_RAFFLE_ITEM_CHARS, MAX_RAFFLE_POOL_ITEMS,
    MAX_UDP_DATAGRAM_BYTES, MessageKind, MessageReaction, MessageRecall, NudgeAck, NudgeAckStatus,
    NudgeFrame, PROTO_VERSION, PairingClientHello, PairingFrame, PairingQrPayload, PairingReject,
    PairingRequest, PairingResponse, PairingServerHello, PresenceStatus, ProfileRequest,
    ProfileSync, ProtoError, RaffleAction, RaffleActionKind, ReadReceipt, RelayAck, RelayHeader,
    RelayRejectReason, RemotePeerSummary, StreamTag, SyncBatch, SyncRequest, SyncScope,
    TypingIndicator, UDP_MAGIC, UdpDatagram, UdpPacketType, bitmap_all_received, bitmap_byte_len,
    bitmap_has_chunk, bitmap_set_chunk, chunk_count, decode_length_prefixed, decode_postcard,
    decode_udp_datagram, encode_length_prefixed, encode_postcard, encode_udp_datagram,
    has_capability,
};

fn sample_cert() -> DeviceCert {
    DeviceCert {
        user_pk: [0x11; 32],
        dev_pk: [0x22; 32],
        dev_dh_pk: [0x33; 32],
        device_name: "Office-PC-01".to_string(),
        device_type: DeviceType::Desktop,
        issued_at: 1_765_000_000_000,
        signature: [0xAA; 64],
    }
}

fn sample_beacon() -> DiscoveryBeacon {
    DiscoveryBeacon {
        proto_version: PROTO_VERSION,
        app_version: "0.1.0".to_string(),
        network_hash: [0x44; 32],
        boot_id: 987_654_321,
        seq: 42,
        user_id: [0x55; 32],
        device_id: [0x66; 32],
        dev_pk: [0x77; 32],
        display_name: "张三".to_string(),
        department: "规划设计一所".to_string(),
        device_name: "Win11-Workstation".to_string(),
        device_type: DeviceType::Desktop,
        presence: PresenceStatus::Busy,
        status_text: "控规评审会中，急事请发震动呼唤".to_string(),
        profile_version: 7,
        quic_port: DEFAULT_QUIC_PORT,
        is_bridge: true,
        bridge_load: 15,
        capability_flags: CAP_DEFAULT_DESKTOP,
        timestamp_ms: 1_765_000_123_456,
        signature: [0xBB; 64],
    }
}

fn sample_gossip(peer_count: usize) -> BridgeGossip {
    let peers = (0..peer_count)
        .map(|i| RemotePeerSummary {
            user_id: [i as u8; 32],
            device_id: [(i + 1) as u8; 32],
            dev_pk: [(i + 2) as u8; 32],
            display_name: format!("同事{i}"),
            device_name: format!("Phone-{i}"),
            device_type: DeviceType::Android,
            presence: PresenceStatus::Online,
            rtt_ms: 3 + i as u16,
        })
        .collect();

    BridgeGossip {
        proto_version: PROTO_VERSION,
        network_hash: [0x44; 32],
        boot_id: 111_222_333,
        epoch: 9,
        chunk_index: 0,
        chunk_total: 1,
        bridge_device_id: [0x88; 32],
        bridge_dev_pk: [0x99; 32],
        bridge_quic_port: DEFAULT_QUIC_PORT,
        bridge_load: 25,
        ttl: GOSSIP_TTL,
        timestamp_ms: 1_765_000_999_000,
        peers,
        signature: [0xCC; 64],
    }
}

#[test]
fn protocol_constants_and_tags_match_frozen_spec() {
    assert_eq!(PROTO_VERSION, 1);
    assert_eq!(&UDP_MAGIC, b"LM01");
    assert_eq!(DEFAULT_DISCOVERY_PORT, 47681);
    assert_eq!(DEFAULT_QUIC_PORT, 47682);
    assert_eq!(MAX_UDP_DATAGRAM_BYTES, 1200);
    assert_eq!(GOSSIP_TTL, 1);

    assert!(has_capability(CAP_DEFAULT_DESKTOP, CAP_ALLOW_RELAY));
    assert!(has_capability(CAP_DEFAULT_DESKTOP, CAP_FOLDER_STREAM));
    assert!(has_capability(CAP_DEFAULT_DESKTOP, CAP_CLIPBOARD));
    assert!(has_capability(CAP_DEFAULT_DESKTOP, CAP_NUDGE));
    assert!(has_capability(CAP_DEFAULT_DESKTOP, CAP_REACTIONS));
    assert!(has_capability(CAP_DEFAULT_DESKTOP, CAP_COLLAB_CARDS));
    assert!(has_capability(CAP_DEFAULT_DESKTOP, CAP_INTERACTIVE_RAFFLE));
    assert!(!has_capability(CAP_DEFAULT_ANDROID, CAP_ALLOW_RELAY));
    assert!(has_capability(CAP_DEFAULT_ANDROID, CAP_NUDGE));
    assert!(has_capability(CAP_DEFAULT_ANDROID, CAP_REACTIONS));
    assert!(has_capability(CAP_DEFAULT_ANDROID, CAP_COLLAB_CARDS));
    assert!(has_capability(CAP_DEFAULT_ANDROID, CAP_INTERACTIVE_RAFFLE));

    for (byte, tag) in [
        (0x01, StreamTag::ControlChat),
        (0x02, StreamTag::FileTransfer),
        (0x03, StreamTag::RelayTunnel),
        (0x04, StreamTag::Ephemeral),
        (0x05, StreamTag::Pairing),
    ] {
        assert_eq!(StreamTag::try_from(byte).unwrap(), tag);
        assert_eq!(tag.to_byte(), byte);
    }
    assert!(matches!(
        StreamTag::try_from(0xFF),
        Err(ProtoError::UnknownStreamTag(0xFF))
    ));

    assert_eq!(
        UdpPacketType::try_from(0x01).unwrap(),
        UdpPacketType::DiscoveryBeacon
    );
    assert_eq!(
        UdpPacketType::try_from(0x02).unwrap(),
        UdpPacketType::BridgeGossip
    );
    assert!(matches!(
        UdpPacketType::try_from(0x03),
        Err(ProtoError::UnknownUdpPacketType(0x03))
    ));
}

#[test]
fn udp_beacon_and_gossip_roundtrip_and_mtu_enforcement() {
    let beacon = sample_beacon();
    let encoded_beacon =
        encode_udp_datagram(&UdpDatagram::DiscoveryBeacon(beacon.clone())).unwrap();
    assert_eq!(&encoded_beacon[..4], b"LM01");
    assert_eq!(encoded_beacon[4], 0x01);
    assert!(encoded_beacon.len() <= MAX_UDP_DATAGRAM_BYTES);

    let decoded_beacon = decode_udp_datagram(&encoded_beacon).unwrap();
    assert_eq!(decoded_beacon, UdpDatagram::DiscoveryBeacon(beacon));

    let gossip = sample_gossip(5);
    let encoded_gossip = encode_udp_datagram(&UdpDatagram::BridgeGossip(gossip.clone())).unwrap();
    assert_eq!(&encoded_gossip[..4], b"LM01");
    assert_eq!(encoded_gossip[4], 0x02);
    assert!(encoded_gossip.len() <= MAX_UDP_DATAGRAM_BYTES);

    let decoded_gossip = decode_udp_datagram(&encoded_gossip).unwrap();
    assert_eq!(decoded_gossip, UdpDatagram::BridgeGossip(gossip));

    // Too many peers in a single BridgeGossip must be rejected by the 1200-byte MTU cap.
    let oversized_gossip = sample_gossip(15);
    assert!(matches!(
        encode_udp_datagram(&UdpDatagram::BridgeGossip(oversized_gossip)),
        Err(ProtoError::DatagramTooLarge { .. })
    ));
}

#[test]
fn udp_datagram_rejects_malformed_inputs() {
    assert!(matches!(
        decode_udp_datagram(b"LM0"),
        Err(ProtoError::TruncatedDatagram { .. })
    ));
    assert!(matches!(
        decode_udp_datagram(&[0u8; MAX_UDP_DATAGRAM_BYTES + 1]),
        Err(ProtoError::DatagramTooLarge { .. })
    ));
    assert!(matches!(
        decode_udp_datagram(b"BAD!\x01\x00"),
        Err(ProtoError::InvalidUdpMagic)
    ));
    assert!(matches!(
        decode_udp_datagram(b"LM01\x99\x00"),
        Err(ProtoError::UnknownUdpPacketType(0x99))
    ));

    // TTL != 1 must be rejected.
    let mut bad_ttl = sample_gossip(1);
    bad_ttl.ttl = 2;
    assert!(matches!(
        encode_udp_datagram(&UdpDatagram::BridgeGossip(bad_ttl)),
        Err(ProtoError::InvalidGossipTtl(2))
    ));

    // Invalid chunk header must be rejected.
    let mut bad_chunk = sample_gossip(1);
    bad_chunk.chunk_index = 2;
    bad_chunk.chunk_total = 2;
    assert!(matches!(
        bad_chunk.validate(),
        Err(ProtoError::InvalidChunkHeader { index: 2, total: 2 })
    ));

    // Oversized app_version and bridge_load > 100 must be rejected.
    let mut bad_beacon = sample_beacon();
    bad_beacon.app_version = "0.1.0-very-long-version-string".to_string();
    assert!(matches!(
        bad_beacon.validate(),
        Err(ProtoError::FieldTooLong {
            field: "app_version",
            ..
        })
    ));

    let mut bad_load = sample_beacon();
    bad_load.bridge_load = 101;
    assert!(matches!(
        bad_load.validate(),
        Err(ProtoError::InvalidField {
            field: "bridge_load",
            ..
        })
    ));
}

#[test]
fn control_frames_length_prefixed_roundtrip() {
    let frames = vec![
        ControlFrame::Hello(ControlHello {
            proto_version: PROTO_VERSION,
            app_version: "0.1.0".to_string(),
            network_hash: [0x10; 32],
            device_cert: sample_cert(),
            capability_flags: CAP_DEFAULT_DESKTOP,
            presence: PresenceStatus::Online,
            profile_version: 3,
        }),
        ControlFrame::HelloAck(ControlHelloAck {
            accepted: false,
            reject_reason: Some(HandshakeRejectReason::NetworkMismatch),
            proto_version: PROTO_VERSION,
            app_version: "0.1.0".to_string(),
            device_cert: None,
            capability_flags: 0,
            presence: PresenceStatus::DoNotDisturb,
            profile_version: 0,
        }),
        ControlFrame::ProfileRequest(ProfileRequest { need_avatar: true }),
        ControlFrame::ProfileSync(ProfileSync {
            user_id: [0x01; 32],
            profile_version: 12,
            display_name: "李工".to_string(),
            department: "市政交通院".to_string(),
            avatar_hash: Some([0x22; 32]),
            avatar_bytes: Some(vec![1, 2, 3, 4]),
            presence: PresenceStatus::Away,
            status_text: "外出踏勘".to_string(),
            offline_notice: "出差至周五，急事电联 13800000000".to_string(),
            updated_at_ms: 1_765_001_000_000,
        }),
        ControlFrame::ChatMessage(ChatMessage {
            msg_id: "01JF1234567890ABCDEFGHJKMN".to_string(),
            conv_id: "dm:abcd".to_string(),
            group_id: None,
            sender_uid: [0x01; 32],
            sender_did: [0x02; 32],
            msg_type: MessageKind::Text,
            content: "暂时离开工位，稍后回复您。".to_string(),
            reply_to_id: Some("01JF0000000000ABCDEFGHJKMN".to_string()),
            mentions: vec![[0x03; 32]],
            mention_all: false,
            is_auto_reply: true,
            created_at_ms: 1_765_002_000_000,
        }),
        ControlFrame::DeliveryAck(DeliveryAck {
            msg_id: "01JF1234567890ABCDEFGHJKMN".to_string(),
            receiver_uid: [0x03; 32],
            receiver_did: [0x04; 32],
            delivered_at_ms: 1_765_002_000_120,
        }),
        ControlFrame::ReadReceipt(ReadReceipt {
            conv_id: "grp:01JFGROUP".to_string(),
            msg_ids: vec!["m1".to_string(), "m2".to_string()],
            reader_uid: [0x05; 32],
            read_at_ms: 1_765_002_005_000,
        }),
        ControlFrame::MessageRecall(MessageRecall {
            msg_id: "m1".to_string(),
            conv_id: "dm:abcd".to_string(),
            sender_uid: [0x01; 32],
            recalled_at_ms: 1_765_002_010_000,
        }),
        ControlFrame::Nudge(NudgeFrame {
            nudge_id: "01JFNUDGE01".to_string(),
            conv_id: "dm:abcd".to_string(),
            sender_uid: [0x01; 32],
            sender_did: [0x02; 32],
            message: "王工，控规图纸审批急需签字请看下电脑".to_string(),
            sent_at_ms: 1_765_002_020_000,
        }),
        ControlFrame::NudgeAck(NudgeAck {
            nudge_id: "01JFNUDGE01".to_string(),
            status: NudgeAckStatus::RateLimited,
            retry_after_secs: 12,
            acked_at_ms: 1_765_002_020_050,
        }),
        ControlFrame::GroupAnnouncement(GroupAnnouncement {
            group_id: "01JFGROUP".to_string(),
            msg_id: "01JFANN01".to_string(),
            publisher_uid: [0x01; 32],
            announcement: "周五下午 3 点三楼会议室召开总图评审会，请提前上传最新 DWG。".to_string(),
            announcement_at_ms: 1_765_002_030_000,
        }),
        ControlFrame::GroupMetaSync(GroupMetaSync {
            group_id: "01JFGROUP".to_string(),
            group_name: "核心片区控规专班".to_string(),
            owner_uid: [0x01; 32],
            member_version: 4,
            members: vec![[0x01; 32], [0x02; 32], [0x03; 32]],
            announcement: "置顶公告".to_string(),
            announcement_at_ms: 1_765_002_030_000,
            updated_at_ms: 1_765_002_031_000,
            owner_signature: [0xDD; 64],
        }),
        ControlFrame::SyncRequest(SyncRequest {
            scope: SyncScope::Group {
                group_id: "01JFGROUP".to_string(),
            },
            since_ts_ms: 1_764_999_000_000,
            limit: 200,
        }),
        ControlFrame::SyncBatch(SyncBatch {
            scope: SyncScope::SelfAccount,
            messages: vec![],
            read_receipts: vec![],
            recalls: vec![],
            has_more: false,
            next_since_ts_ms: 1_765_002_031_000,
            reactions: vec![MessageReaction {
                msg_id: "01JF1234567890ABCDEFGHJKMN".to_string(),
                conv_id: "dm:abcd".to_string(),
                user_id: [0x01; 32],
                emoji: "👍".to_string(),
                removed: false,
                updated_at_ms: 1_765_002_032_000,
            }],
            card_actions: vec![CardAction {
                msg_id: "01JF1234567890ABCDEFGHJKMN".to_string(),
                conv_id: "grp:01JFGROUP".to_string(),
                user_id: [0x02; 32],
                action: CardActionKind::AckConfirm,
                updated_at_ms: 1_765_002_033_000,
            }],
            raffle_actions: vec![RaffleAction {
                msg_id: "01JFRAFFLE0001".to_string(),
                conv_id: "grp:01JFGROUP".to_string(),
                user_id: [0x03; 32],
                action: RaffleActionKind::SignupJoin { nonce: [0x77; 32] },
                updated_at_ms: 1_765_002_034_000,
            }],
        }),
        ControlFrame::DeviceRevocation(DeviceRevocation {
            user_pk: [0x11; 32],
            revoked_device_id: [0xEE; 32],
            revoked_at_ms: 1_765_003_000_000,
            signature: [0xFE; 64],
        }),
        ControlFrame::MessageReaction(MessageReaction {
            msg_id: "01JF1234567890ABCDEFGHJKMN".to_string(),
            conv_id: "dm:abcd".to_string(),
            user_id: [0x01; 32],
            emoji: "❤️".to_string(),
            removed: false,
            updated_at_ms: 1_765_003_001_000,
        }),
        ControlFrame::CardAction(CardAction {
            msg_id: "01JF1234567890ABCDEFGHJKMN".to_string(),
            conv_id: "grp:01JFGROUP".to_string(),
            user_id: [0x01; 32],
            action: CardActionKind::PollVote {
                option_ids: vec!["opt_1".to_string(), "opt_2".to_string()],
            },
            updated_at_ms: 1_765_003_002_000,
        }),
        ControlFrame::RaffleAction(RaffleAction {
            msg_id: "01JFRAFFLE0001".to_string(),
            conv_id: "grp:01JFGROUP".to_string(),
            user_id: [0x01; 32],
            action: RaffleActionKind::SignupFinalize {
                participants: vec![([0x01; 32], [0xAA; 32]), ([0x02; 32], [0xBB; 32])],
            },
            updated_at_ms: 1_765_003_003_000,
        }),
        ControlFrame::RaffleAction(RaffleAction {
            msg_id: "01JFRAFFLE0002".to_string(),
            conv_id: "grp:01JFGROUP".to_string(),
            user_id: [0x01; 32],
            action: RaffleActionKind::BlindBoxDrawAssign {
                drawer_uid: [0x02; 32],
                slot_index: 1,
                lot_text: Some("一等奖".to_string()),
                drawn_at_ms: 1_765_003_004_000,
            },
            updated_at_ms: 1_765_003_004_000,
        }),
        ControlFrame::RaffleAction(RaffleAction {
            msg_id: "01JFRAFFLE0002".to_string(),
            conv_id: "grp:01JFGROUP".to_string(),
            user_id: [0x01; 32],
            action: RaffleActionKind::BlindBoxReveal {
                host_seed: [0x5A; 32],
            },
            updated_at_ms: 1_765_003_005_000,
        }),
    ];

    for frame in frames {
        let wire = encode_length_prefixed(&frame, MAX_CONTROL_FRAME_BYTES).unwrap();
        let (decoded, consumed): (ControlFrame, usize) =
            decode_length_prefixed(&wire, MAX_CONTROL_FRAME_BYTES).unwrap();
        assert_eq!(consumed, wire.len());
        assert_eq!(decoded, frame);
    }

    // Nudge 200-char Unicode boundary check.
    let valid_nudge = NudgeFrame {
        nudge_id: "n1".to_string(),
        conv_id: "dm:1".to_string(),
        sender_uid: [1; 32],
        sender_did: [2; 32],
        message: "急".repeat(200),
        sent_at_ms: 1,
    };
    assert!(valid_nudge.validate().is_ok());

    let too_long_nudge = NudgeFrame {
        message: "急".repeat(201),
        ..valid_nudge
    };
    assert!(matches!(
        too_long_nudge.validate(),
        Err(ProtoError::FieldTooLong {
            field: "message",
            actual: 201,
            max: 200
        })
    ));

    // RaffleAction validation bounds (duplicate participants, out-of-range slot, oversized lot_text).
    let dup_finalize = RaffleAction {
        msg_id: "r1".to_string(),
        conv_id: "grp:1".to_string(),
        user_id: [0x01; 32],
        action: RaffleActionKind::SignupFinalize {
            participants: vec![([0x02; 32], [0xAA; 32]), ([0x02; 32], [0xBB; 32])],
        },
        updated_at_ms: 100,
    };
    assert!(matches!(
        dup_finalize.validate(),
        Err(ProtoError::InvalidField {
            field: "participants",
            ..
        })
    ));

    let bad_slot = RaffleAction {
        msg_id: "r2".to_string(),
        conv_id: "grp:1".to_string(),
        user_id: [0x01; 32],
        action: RaffleActionKind::BlindBoxDrawAssign {
            drawer_uid: [0x02; 32],
            slot_index: MAX_RAFFLE_POOL_ITEMS as u16,
            lot_text: None,
            drawn_at_ms: 100,
        },
        updated_at_ms: 100,
    };
    assert!(matches!(
        bad_slot.validate(),
        Err(ProtoError::InvalidField {
            field: "slot_index",
            ..
        })
    ));

    let bad_lot_text = RaffleAction {
        msg_id: "r2".to_string(),
        conv_id: "grp:1".to_string(),
        user_id: [0x01; 32],
        action: RaffleActionKind::BlindBoxDrawAssign {
            drawer_uid: [0x02; 32],
            slot_index: 0,
            lot_text: Some("签".repeat(MAX_RAFFLE_ITEM_CHARS + 1)),
            drawn_at_ms: 100,
        },
        updated_at_ms: 100,
    };
    assert!(matches!(
        bad_lot_text.validate(),
        Err(ProtoError::FieldTooLong {
            field: "lot_text",
            ..
        })
    ));
}

#[test]
fn file_transfer_ephemeral_pairing_and_relay_frames_roundtrip() {
    let file_frames = vec![
        FileTransferFrame::Offer(FileOffer {
            transfer_id: "tr-1".to_string(),
            msg_id: "msg-1".to_string(),
            file_id: "file-1".to_string(),
            file_name: "控规总图_v3.dwg".to_string(),
            rel_path: "2026总图/控规总图_v3.dwg".to_string(),
            size: 10 * 1024 * 1024,
            blake3_file_hash: [0xAB; 32],
            chunk_size: DEFAULT_CHUNK_SIZE,
            is_cas_media: false,
            mime_type: "application/acad".to_string(),
        }),
        FileTransferFrame::Accept(FileAccept {
            file_id: "file-1".to_string(),
            chunk_bitmap: vec![0b0000_1111],
            instant_matched: false,
        }),
        FileTransferFrame::Reject(FileReject {
            file_id: "file-1".to_string(),
            reason: FileRejectReason::DiskFull,
            detail: "free 200 MiB < required 522 MiB".to_string(),
        }),
        FileTransferFrame::Chunk(FileChunk {
            file_id: "file-1".to_string(),
            chunk_index: 3,
            blake3_chunk: [0xCD; 32],
            data: vec![0x42; 1024],
        }),
        FileTransferFrame::Complete(FileComplete {
            file_id: "file-1".to_string(),
            blake3_file_hash: [0xAB; 32],
            verified_size: 10 * 1024 * 1024,
        }),
        FileTransferFrame::Cancel {
            file_id: "file-1".to_string(),
        },
    ];

    for frame in file_frames {
        let encoded = encode_postcard(&frame).unwrap();
        let decoded: FileTransferFrame = decode_postcard(&encoded).unwrap();
        assert_eq!(decoded, frame);
    }

    // Chunk bitmap utilities.
    assert_eq!(chunk_count(10 * 1024 * 1024, DEFAULT_CHUNK_SIZE), 10);
    assert_eq!(chunk_count(10 * 1024 * 1024 + 1, DEFAULT_CHUNK_SIZE), 11);
    assert_eq!(chunk_count(0, DEFAULT_CHUNK_SIZE), 0);
    assert_eq!(bitmap_byte_len(10), 2);

    let mut bitmap = Vec::new();
    for idx in 0..10 {
        assert!(!bitmap_has_chunk(&bitmap, idx));
        bitmap_set_chunk(&mut bitmap, idx);
        assert!(bitmap_has_chunk(&bitmap, idx));
    }
    assert!(bitmap_all_received(&bitmap, 10));
    assert!(!bitmap_all_received(&bitmap, 11));

    // Ephemeral frames.
    let eph = EphemeralFrame::ClipboardSync(ClipboardSync {
        sender_uid: [0x11; 32],
        sender_did: [0x22; 32],
        payload: ClipboardPayload::Text("LAN clipboard text".to_string()),
        sent_at_ms: 1234,
    });
    assert_eq!(
        decode_postcard::<EphemeralFrame>(&encode_postcard(&eph).unwrap()).unwrap(),
        eph
    );
    let typing = EphemeralFrame::Typing(TypingIndicator {
        conv_id: "dm:1".to_string(),
        sender_uid: [0x11; 32],
        is_typing: true,
    });
    assert_eq!(
        decode_postcard::<EphemeralFrame>(&encode_postcard(&typing).unwrap()).unwrap(),
        typing
    );

    // Pairing frames & QR payload.
    let qr = PairingQrPayload {
        proto_version: PROTO_VERSION,
        user_id: [0x01; 32],
        device_id: [0x02; 32],
        dev_pk: [0x03; 32],
        direct_addrs: vec!["192.168.1.50:47682".to_string()],
        bridge_addrs: vec!["10.10.0.12:47682".to_string()],
        pairing_secret: [0x99; 32],
        expires_at_ms: 1_765_009_999_000,
    };
    assert_eq!(
        decode_postcard::<PairingQrPayload>(&encode_postcard(&qr).unwrap()).unwrap(),
        qr
    );
    let pairing_frames = vec![
        PairingFrame::ClientHello(PairingClientHello {
            eph_pk: [0x12; 32],
            auth_mac: [0x34; 32],
        }),
        PairingFrame::ServerHello(PairingServerHello {
            eph_pk: [0x56; 32],
            auth_mac: [0x78; 32],
        }),
        PairingFrame::EncryptedPayload(vec![9, 8, 7]),
        PairingFrame::Reject(PairingReject {
            reason: "expired".to_string(),
        }),
    ];
    for frame in pairing_frames {
        assert_eq!(
            decode_postcard::<PairingFrame>(&encode_postcard(&frame).unwrap()).unwrap(),
            frame
        );
    }
    let req = PairingRequest {
        dev_pk: [0x01; 32],
        dev_dh_pk: [0x02; 32],
        device_name: "Pixel-9".to_string(),
        device_type: DeviceType::Android,
    };
    assert!(req.validate().is_ok());
    let resp = PairingResponse {
        device_cert: sample_cert(),
        user_pk: [0x11; 32],
        display_name: "张三".to_string(),
        department: "设计院".to_string(),
        avatar_hash: None,
    };
    assert_eq!(
        decode_postcard::<PairingResponse>(&encode_postcard(&resp).unwrap()).unwrap(),
        resp
    );

    // Relay & E2EE handshake frames.
    let relay_hdr = RelayHeader {
        target_device_id: [0xAA; 32],
        src_device_id: [0xBB; 32],
    };
    assert_eq!(
        decode_postcard::<RelayHeader>(&encode_postcard(&relay_hdr).unwrap()).unwrap(),
        relay_hdr
    );
    let relay_ack = RelayAck::Rejected(RelayRejectReason::StreamLimitReached);
    assert_eq!(
        decode_postcard::<RelayAck>(&encode_postcard(&relay_ack).unwrap()).unwrap(),
        relay_ack
    );
    let hello = E2eeHello {
        eph_pk_a: [0x01; 32],
        dev_pk_a: [0x02; 32],
        device_cert_a: sample_cert(),
        sig_a: [0x03; 64],
    };
    assert_eq!(
        decode_postcard::<E2eeHello>(&encode_postcard(&hello).unwrap()).unwrap(),
        hello
    );
    let ack = E2eeHelloAck {
        eph_pk_c: [0x04; 32],
        dev_pk_c: [0x05; 32],
        device_cert_c: sample_cert(),
        sig_c: [0x06; 64],
    };
    assert_eq!(
        decode_postcard::<E2eeHelloAck>(&encode_postcard(&ack).unwrap()).unwrap(),
        ack
    );
}

#[test]
fn length_prefixed_codec_enforces_bounds_and_truncation() {
    let payload = ProfileRequest { need_avatar: false };
    assert!(matches!(
        encode_length_prefixed(&payload, 0),
        Err(ProtoError::FrameTooLarge { .. })
    ));

    let valid = encode_length_prefixed(&payload, 64).unwrap();
    assert!(matches!(
        decode_length_prefixed::<ProfileRequest>(&valid[..2], 64),
        Err(ProtoError::TruncatedFrame { .. })
    ));
    assert!(matches!(
        decode_length_prefixed::<ProfileRequest>(&valid[..valid.len() - 1], 64),
        Err(ProtoError::TruncatedFrame { .. })
    ));

    let mut fake_huge = vec![0u8; 8];
    fake_huge[..4].copy_from_slice(&(10_000_000u32).to_le_bytes());
    assert!(matches!(
        decode_length_prefixed::<ProfileRequest>(&fake_huge, 1024),
        Err(ProtoError::FrameTooLarge {
            size: 10_000_000,
            max: 1024
        })
    ));
}

#[test]
fn signed_update_manifest_frames_semver_and_validation() {
    use lm_proto::{
        CAP_SIGNED_UPDATE, CAP_UPDATE_SEEDER, ReleaseManifest, ReleaseManifestJson, UpdateAnnounce,
        UpdatePackageRequest, UpdateQuery, compare_versions, is_version_compatible,
        is_version_newer, parse_semver, platform_matches,
    };

    assert!(has_capability(CAP_DEFAULT_DESKTOP, CAP_SIGNED_UPDATE));
    assert!(has_capability(CAP_DEFAULT_ANDROID, CAP_SIGNED_UPDATE));
    assert!(!has_capability(CAP_DEFAULT_DESKTOP, CAP_UPDATE_SEEDER));

    // SemVer parsing and ordering.
    assert!(parse_semver("0.2.0").is_ok());
    assert!(parse_semver("v1.2.3-rc.1").is_ok());
    assert!(parse_semver("not-a-ver").is_err());
    assert_eq!(
        compare_versions("0.2.0", "0.1.0").unwrap(),
        std::cmp::Ordering::Greater
    );
    assert_eq!(
        compare_versions("0.10.0", "0.2.0").unwrap(),
        std::cmp::Ordering::Greater
    );
    assert_eq!(
        compare_versions("1.0.0", "1.0.0-rc.1").unwrap(),
        std::cmp::Ordering::Greater
    );
    assert!(is_version_newer("0.2.0", "0.1.0").unwrap());
    assert!(!is_version_newer("0.1.0", "0.2.0").unwrap());
    assert!(!is_version_newer("0.2.0", "0.2.0").unwrap());
    assert!(is_version_compatible("0.1.5", "0.1.0").unwrap());
    assert!(!is_version_compatible("0.0.9", "0.1.0").unwrap());
    assert!(platform_matches("windows-x86_64", "windows-x86_64"));
    assert!(platform_matches("any", "windows-x86_64"));
    assert!(!platform_matches("linux-x86_64", "windows-x86_64"));

    let manifest = ReleaseManifest {
        version: "0.2.0".to_string(),
        min_compatible_version: "0.1.0".to_string(),
        target_platform: "windows-x86_64".to_string(),
        file_name: "Limes_0.2.0_x64-setup.exe".to_string(),
        file_size: 48_000_000,
        blake3_hash: [0x3C; 32],
        changelog: "1. 支持局域网自动更新\n2. 优化多端资料同步".to_string(),
        published_at_ms: 1_766_000_000_000,
        publisher_pk: [0x1A; 32],
        signature: [0x9F; 64],
    };
    manifest.validate().unwrap();

    // JSON model round-trip.
    let json_model: ReleaseManifestJson = manifest.to_json_model();
    let restored = ReleaseManifest::from_json_model(json_model).unwrap();
    assert_eq!(restored, manifest);

    // ControlFrame trailing update variants wire round-trip.
    let update_frames = vec![
        ControlFrame::UpdateAnnounce(UpdateAnnounce {
            manifest: Some(manifest.clone()),
        }),
        ControlFrame::UpdateAnnounce(UpdateAnnounce { manifest: None }),
        ControlFrame::UpdateQuery(UpdateQuery {
            current_version: "0.1.0".to_string(),
            target_platform: "windows-x86_64".to_string(),
        }),
        ControlFrame::UpdatePackageRequest(UpdatePackageRequest {
            version: "0.2.0".to_string(),
            blake3_hash: [0x3C; 32],
            transfer_id: "__limes_update__:01JFUPD01".to_string(),
        }),
    ];
    for frame in update_frames {
        let wire = encode_length_prefixed(&frame, MAX_CONTROL_FRAME_BYTES).unwrap();
        let (decoded, consumed): (ControlFrame, usize) =
            decode_length_prefixed(&wire, MAX_CONTROL_FRAME_BYTES).unwrap();
        assert_eq!(consumed, wire.len());
        assert_eq!(decoded, frame);
    }

    // Reject path traversal & invalid file names.
    for bad_name in [
        "../evil.exe",
        "dir/installer.exe",
        "dir\\installer.exe",
        "",
        "..",
    ] {
        let mut bad = manifest.clone();
        bad.file_name = bad_name.to_string();
        assert!(bad.validate().is_err(), "expected error for '{bad_name}'");
    }

    // Reject zero file_size and non-semver version.
    let mut zero_size = manifest.clone();
    zero_size.file_size = 0;
    assert!(zero_size.validate().is_err());

    let mut bad_ver = manifest.clone();
    bad_ver.version = "latest".to_string();
    assert!(bad_ver.validate().is_err());
}

#[test]
fn share_cabinet_frames_roundtrip_and_path_validation() {
    use lm_proto::{
        CAP_SHARE_ACTIVE, CAP_SHARE_CABINET, ShareCabinetSummary, ShareEntry, ShareErrorCode,
        ShareListRequest, ShareListResponse, ShareMetaRequest, ShareMetaResponse, SharePullRequest,
        SharePullResponse, ShareSearchRequest, ShareSearchResponse, validate_share_rel_path,
    };

    assert!(has_capability(CAP_DEFAULT_DESKTOP, CAP_SHARE_CABINET));
    assert!(has_capability(CAP_DEFAULT_ANDROID, CAP_SHARE_CABINET));
    assert!(!has_capability(CAP_DEFAULT_DESKTOP, CAP_SHARE_ACTIVE));

    let frames = vec![
        ControlFrame::ShareMetaRequest(ShareMetaRequest { share_id: None }),
        ControlFrame::ShareMetaRequest(ShareMetaRequest {
            share_id: Some("01JSHARE00001".to_string()),
        }),
        ControlFrame::ShareMetaResponse(ShareMetaResponse {
            cabinets: vec![ShareCabinetSummary {
                share_id: "01JSHARE00001".to_string(),
                name: "控规图纸共享".to_string(),
                requires_passcode: true,
                file_count: 42,
                total_bytes: 128_000_000,
                updated_at_ms: 1_766_000_000_000,
            }],
        }),
        ControlFrame::ShareListRequest(ShareListRequest {
            share_id: "01JSHARE00001".to_string(),
            rel_path: "图纸/2026".to_string(),
            passcode: Some("123456".to_string()),
        }),
        ControlFrame::ShareListResponse(ShareListResponse {
            share_id: "01JSHARE00001".to_string(),
            rel_path: "图纸/2026".to_string(),
            entries: vec![
                ShareEntry {
                    name: "总平面".to_string(),
                    rel_path: "图纸/2026/总平面".to_string(),
                    is_dir: true,
                    size: 0,
                    modified_at_ms: 1_766_000_000_000,
                },
                ShareEntry {
                    name: "控规总图_v3.dwg".to_string(),
                    rel_path: "图纸/2026/控规总图_v3.dwg".to_string(),
                    is_dir: false,
                    size: 4_500_000,
                    modified_at_ms: 1_766_000_001_000,
                },
            ],
            truncated: false,
            error: None,
        }),
        ControlFrame::ShareSearchRequest(ShareSearchRequest {
            share_id: "01JSHARE00001".to_string(),
            query: "总图".to_string(),
            base_rel_path: String::new(),
            passcode: None,
            limit: 50,
        }),
        ControlFrame::ShareSearchResponse(ShareSearchResponse {
            share_id: "01JSHARE00001".to_string(),
            query: "总图".to_string(),
            entries: Vec::new(),
            truncated: false,
            error: Some(ShareErrorCode::RateLimited {
                retry_after_secs: 60,
            }),
        }),
        ControlFrame::SharePullRequest(SharePullRequest {
            share_id: "01JSHARE00001".to_string(),
            rel_path: "图纸/2026/控规总图_v3.dwg".to_string(),
            transfer_id: "01JTR00001".to_string(),
            passcode: Some("123456".to_string()),
        }),
        ControlFrame::SharePullResponse(SharePullResponse {
            share_id: "01JSHARE00001".to_string(),
            rel_path: "图纸/2026/控规总图_v3.dwg".to_string(),
            transfer_id: "01JTR00001".to_string(),
            accepted: true,
            file_name: "控规总图_v3.dwg".to_string(),
            file_size: 4_500_000,
            error: None,
        }),
    ];

    for frame in frames {
        let wire = encode_length_prefixed(&frame, MAX_CONTROL_FRAME_BYTES).unwrap();
        let (decoded, consumed): (ControlFrame, usize) =
            decode_length_prefixed(&wire, MAX_CONTROL_FRAME_BYTES).unwrap();
        assert_eq!(consumed, wire.len());
        assert_eq!(decoded, frame);
    }

    // Strict wire path rejection checks.
    for bad in [
        "../secret.txt",
        "a/../../b",
        "/etc/passwd",
        "\\Windows\\win.ini",
        "C:\\Windows\\win.ini",
        "file.txt:ads",
        "bad\0file",
        "bad*glob.txt",
    ] {
        assert!(
            validate_share_rel_path(bad, true).is_err(),
            "expected error for '{bad}'"
        );
    }
    assert!(validate_share_rel_path("", true).is_ok());
    assert!(validate_share_rel_path("", false).is_err());
    assert!(validate_share_rel_path("图纸/2026/总图.dwg", false).is_ok());
}

#[test]
fn file_pull_control_frames_append_at_end_with_capability_bit() {
    use lm_proto::SharePullResponse;
    assert!(has_capability(CAP_DEFAULT_DESKTOP, CAP_ON_DEMAND_FILE_PULL));
    assert!(has_capability(CAP_DEFAULT_ANDROID, CAP_ON_DEMAND_FILE_PULL));
    assert_eq!(CAP_ON_DEMAND_FILE_PULL, 1 << 11);

    // Confirm existing preceding variant discriminant remains stable (SharePullResponse = 28).
    let prev = ControlFrame::SharePullResponse(SharePullResponse {
        share_id: "s1".to_string(),
        rel_path: "a.bin".to_string(),
        transfer_id: "t1".to_string(),
        accepted: false,
        file_name: String::new(),
        file_size: 0,
        error: None,
    });
    let prev_bytes = encode_postcard(&prev).unwrap();
    assert_eq!(prev_bytes[0], 28);

    let req = ControlFrame::FilePullRequest(FilePullRequest {
        transfer_id: "01JPULL0001".to_string(),
    });
    let req_bytes = encode_postcard(&req).unwrap();
    assert_eq!(req_bytes[0], 29);

    let accepted = ControlFrame::FilePullResponse(FilePullResponse::Accepted {
        transfer_id: "01JPULL0001".to_string(),
        file_name: "施工图.pdf".to_string(),
        total_size: 32 * 1024 * 1024,
    });
    let accepted_bytes = encode_postcard(&accepted).unwrap();
    assert_eq!(accepted_bytes[0], 30);

    let rejected = ControlFrame::FilePullResponse(FilePullResponse::Rejected {
        transfer_id: "01JPULL0001".to_string(),
        reason: "发送端原文件已移动或删除".to_string(),
    });
    let rejected_bytes = encode_postcard(&rejected).unwrap();
    assert_eq!(rejected_bytes[0], 30);

    for frame in [req, accepted, rejected] {
        let wire = encode_length_prefixed(&frame, MAX_CONTROL_FRAME_BYTES).unwrap();
        let (decoded, consumed): (ControlFrame, usize) =
            decode_length_prefixed(&wire, MAX_CONTROL_FRAME_BYTES).unwrap();
        assert_eq!(consumed, wire.len());
        assert_eq!(decoded, frame);
    }

    assert!(
        FilePullRequest {
            transfer_id: "  ".to_string()
        }
        .validate()
        .is_err()
    );
    assert!(
        FilePullRequest {
            transfer_id: "x".repeat(129)
        }
        .validate()
        .is_err()
    );
    assert!(
        FilePullRequest {
            transfer_id: "01JPULL0001".to_string()
        }
        .validate()
        .is_ok()
    );
}

#[test]
fn file_transfer_meta_sync_roundtrip_validation_and_compat() {
    use lm_proto::{
        CAP_MULTI_DEVICE_FILE_PULL, FileTransferMetaItem, FileTransferMetaSync, MAX_CHUNK_SIZE,
        MAX_FILE_TRANSFER_META_ITEMS,
    };

    assert_eq!(CAP_MULTI_DEVICE_FILE_PULL, 1 << 12);
    assert!(has_capability(
        CAP_DEFAULT_DESKTOP,
        CAP_MULTI_DEVICE_FILE_PULL
    ));
    assert!(has_capability(
        CAP_DEFAULT_ANDROID,
        CAP_MULTI_DEVICE_FILE_PULL
    ));
    // Existing capability bits stay intact.
    assert!(has_capability(CAP_DEFAULT_DESKTOP, CAP_ON_DEMAND_FILE_PULL));
    assert!(has_capability(CAP_DEFAULT_ANDROID, CAP_ON_DEMAND_FILE_PULL));

    // Confirm preceding variant discriminants stay frozen (29 = FilePullRequest, 30 = FilePullResponse).
    assert_eq!(
        encode_postcard(&ControlFrame::FilePullRequest(FilePullRequest {
            transfer_id: "t1".to_string(),
        }))
        .unwrap()[0],
        29
    );
    assert_eq!(
        encode_postcard(&ControlFrame::FilePullResponse(
            FilePullResponse::Accepted {
                transfer_id: "t1".to_string(),
                file_name: "a.bin".to_string(),
                total_size: 1,
            }
        ))
        .unwrap()[0],
        30
    );

    let item = FileTransferMetaItem {
        transfer_id: "01JTR0001".to_string(),
        msg_id: "01JMSG0001".to_string(),
        conv_id: "dm:0123456789abcdef".to_string(),
        sender_uid: [0x11; 32],
        sender_did: [0x22; 32],
        origin_peer_did: [0x33; 32],
        file_name: "控规总图_v4.dwg".to_string(),
        rel_path: "2026总图/a..b/控规总图_v4.dwg".to_string(),
        total_size: 42 * 1024 * 1024,
        chunk_size: DEFAULT_CHUNK_SIZE,
        blake3_hash: Some([0xAB; 32]),
        created_at_ms: 1_766_000_123_456,
    };
    item.validate().unwrap();

    let sync_frame = ControlFrame::FileTransferMetaSync(FileTransferMetaSync {
        items: vec![item.clone()],
    });
    let encoded_raw = encode_postcard(&sync_frame).unwrap();
    assert_eq!(encoded_raw[0], 31);

    let wire = encode_length_prefixed(&sync_frame, MAX_CONTROL_FRAME_BYTES).unwrap();
    let (decoded, consumed): (ControlFrame, usize) =
        decode_length_prefixed(&wire, MAX_CONTROL_FRAME_BYTES).unwrap();
    assert_eq!(consumed, wire.len());
    assert_eq!(decoded, sync_frame);

    // Boundary rejections.
    let too_many = FileTransferMetaSync {
        items: vec![item.clone(); MAX_FILE_TRANSFER_META_ITEMS + 1],
    };
    assert!(matches!(
        too_many.validate(),
        Err(ProtoError::FieldTooLong {
            field: "items",
            max: 500,
            ..
        })
    ));

    let mut bad = item.clone();
    bad.transfer_id = "  ".to_string();
    assert!(bad.validate().is_err());

    let mut bad = item.clone();
    bad.transfer_id = "t".repeat(129);
    assert!(bad.validate().is_err());

    let mut bad = item.clone();
    bad.msg_id = String::new();
    assert!(bad.validate().is_err());

    let mut bad = item.clone();
    bad.msg_id = "m".repeat(129);
    assert!(bad.validate().is_err());

    let mut bad = item.clone();
    bad.conv_id = String::new();
    assert!(bad.validate().is_err());

    let mut bad = item.clone();
    bad.conv_id = "c".repeat(129);
    assert!(bad.validate().is_err());

    for bad_name in ["", "   ", "a/b.txt", "a\\b.txt", "a\0b.txt"] {
        let mut bad = item.clone();
        bad.file_name = bad_name.to_string();
        assert!(
            bad.validate().is_err(),
            "expected error for file_name={bad_name:?}"
        );
    }
    let mut bad = item.clone();
    bad.file_name = "f".repeat(256);
    assert!(bad.validate().is_err());

    let mut bad = item.clone();
    bad.chunk_size = 0;
    assert!(bad.validate().is_err());

    let mut bad = item.clone();
    bad.chunk_size = MAX_CHUNK_SIZE + 1;
    assert!(bad.validate().is_err());

    let mut bad = item.clone();
    bad.rel_path = "r".repeat(513);
    assert!(bad.validate().is_err());

    for bad_rel in [
        "../secret.txt",
        "dir/../secret.txt",
        "dir\\..\\secret.txt",
        "/etc/passwd",
        "\\Windows\\win.ini",
        "C:\\Windows\\win.ini",
        "d:/data/file.txt",
        "a\0b/file.txt",
    ] {
        let mut bad = item.clone();
        bad.rel_path = bad_rel.to_string();
        assert!(
            bad.validate().is_err(),
            "expected error for rel_path={bad_rel:?}"
        );
    }
}

#[test]
fn multi_device_file_policy_and_claim_frames_roundtrip_validation_and_compat() {
    use lm_proto::{
        CAP_MULTI_DEVICE_FILE_POLICY, CAP_MULTI_DEVICE_FILE_PULL, CAP_PRIMARY_DEVICE,
        FileTransferClaimSync, FileTransferMetaItem, FileTransferMetaSync,
        MAX_MULTI_DEVICE_POLICY_ENTRIES, MultiDeviceFileMode, MultiDeviceFilePolicySync,
    };

    assert_eq!(CAP_PRIMARY_DEVICE, 1 << 13);
    assert_eq!(CAP_MULTI_DEVICE_FILE_POLICY, 1 << 14);
    assert!(!has_capability(CAP_DEFAULT_DESKTOP, CAP_PRIMARY_DEVICE));
    assert!(!has_capability(CAP_DEFAULT_ANDROID, CAP_PRIMARY_DEVICE));
    assert!(has_capability(
        CAP_DEFAULT_DESKTOP,
        CAP_MULTI_DEVICE_FILE_POLICY
    ));
    assert!(has_capability(
        CAP_DEFAULT_ANDROID,
        CAP_MULTI_DEVICE_FILE_POLICY
    ));
    assert!(has_capability(
        CAP_DEFAULT_DESKTOP,
        CAP_MULTI_DEVICE_FILE_PULL
    ));
    assert!(has_capability(
        CAP_DEFAULT_ANDROID,
        CAP_MULTI_DEVICE_FILE_PULL
    ));

    // Preceding variant discriminant stays frozen (31 = FileTransferMetaSync).
    let prev = ControlFrame::FileTransferMetaSync(FileTransferMetaSync {
        items: vec![FileTransferMetaItem {
            transfer_id: "t1".to_string(),
            msg_id: "m1".to_string(),
            conv_id: "dm:1".to_string(),
            sender_uid: [1; 32],
            sender_did: [2; 32],
            origin_peer_did: [3; 32],
            file_name: "a.bin".to_string(),
            rel_path: String::new(),
            total_size: 1,
            chunk_size: DEFAULT_CHUNK_SIZE,
            blake3_hash: None,
            created_at_ms: 1,
        }],
    });
    assert_eq!(encode_postcard(&prev).unwrap()[0], 31);

    let policy_primary = MultiDeviceFilePolicySync {
        mode: MultiDeviceFileMode::PrimaryDevice,
        primary_device_id: Some([0x11; 32]),
        per_device_auto_receive: vec![([0x22; 32], true), ([0x33; 32], false)],
        updated_at_ms: 1_766_100_000_001,
    };
    policy_primary.validate().unwrap();

    let policy_ask_all = MultiDeviceFilePolicySync {
        mode: MultiDeviceFileMode::AskAll,
        primary_device_id: None,
        per_device_auto_receive: Vec::new(),
        updated_at_ms: 1_766_100_000_002,
    };
    policy_ask_all.validate().unwrap();

    let claim_started = FileTransferClaimSync {
        transfer_id: "01JCLAIM0001".to_string(),
        claimed_by_device_id: [0x22; 32],
        completed: false,
        blake3_hash: None,
        updated_at_ms: 1_766_100_000_003,
    };
    claim_started.validate().unwrap();

    let claim_completed = FileTransferClaimSync {
        transfer_id: "t".repeat(128),
        claimed_by_device_id: [0x11; 32],
        completed: true,
        blake3_hash: Some([0xAB; 32]),
        updated_at_ms: 1_766_100_000_004,
    };
    claim_completed.validate().unwrap();

    let policy_frame = ControlFrame::MultiDeviceFilePolicySync(policy_primary.clone());
    assert_eq!(encode_postcard(&policy_frame).unwrap()[0], 32);

    let claim_frame = ControlFrame::FileTransferClaimSync(claim_completed.clone());
    assert_eq!(encode_postcard(&claim_frame).unwrap()[0], 33);

    for frame in [
        policy_frame,
        ControlFrame::MultiDeviceFilePolicySync(policy_ask_all),
        ControlFrame::FileTransferClaimSync(claim_started),
        claim_frame,
    ] {
        let wire = encode_length_prefixed(&frame, MAX_CONTROL_FRAME_BYTES).unwrap();
        let (decoded, consumed): (ControlFrame, usize) =
            decode_length_prefixed(&wire, MAX_CONTROL_FRAME_BYTES).unwrap();
        assert_eq!(consumed, wire.len());
        assert_eq!(decoded, frame);
    }

    // Exact max entry count (64) passes; 65 fails; duplicate device_id fails.
    let exact_max_entries: Vec<([u8; 32], bool)> = (0..MAX_MULTI_DEVICE_POLICY_ENTRIES)
        .map(|i| ([i as u8; 32], i % 2 == 0))
        .collect();
    let max_ok = MultiDeviceFilePolicySync {
        mode: MultiDeviceFileMode::PrimaryDevice,
        primary_device_id: None,
        per_device_auto_receive: exact_max_entries.clone(),
        updated_at_ms: 1,
    };
    assert!(max_ok.validate().is_ok());

    let mut over_max = max_ok.clone();
    over_max.per_device_auto_receive.push(([0xFF; 32], true));
    assert!(matches!(
        over_max.validate(),
        Err(ProtoError::FieldTooLong {
            field: "per_device_auto_receive",
            actual: 65,
            max: 64
        })
    ));

    let dup = MultiDeviceFilePolicySync {
        mode: MultiDeviceFileMode::PrimaryDevice,
        primary_device_id: None,
        per_device_auto_receive: vec![([0x44; 32], true), ([0x44; 32], false)],
        updated_at_ms: 1,
    };
    assert!(matches!(
        dup.validate(),
        Err(ProtoError::InvalidField {
            field: "per_device_auto_receive",
            ..
        })
    ));

    // FileTransferClaimSync transfer_id bounds & trimmed enforcement.
    for bad_tid in [
        "".to_string(),
        "   ".to_string(),
        " leading".to_string(),
        "trailing ".to_string(),
        "bad\0id".to_string(),
        "x".repeat(129),
    ] {
        let bad = FileTransferClaimSync {
            transfer_id: bad_tid.clone(),
            claimed_by_device_id: [0x11; 32],
            completed: false,
            blake3_hash: None,
            updated_at_ms: 1,
        };
        assert!(
            matches!(
                bad.validate(),
                Err(ProtoError::InvalidField {
                    field: "transfer_id",
                    ..
                })
            ),
            "expected InvalidField for transfer_id={bad_tid:?}"
        );
    }
}

#[test]
fn burn_reveal_sync_roundtrip_validation_and_capability_bit() {
    use lm_proto::{BurnRevealSync, CAP_BURN_MESSAGE};

    assert_eq!(CAP_BURN_MESSAGE, 1 << 15);
    assert!(has_capability(CAP_DEFAULT_DESKTOP, CAP_BURN_MESSAGE));
    assert!(!has_capability(CAP_DEFAULT_ANDROID, CAP_BURN_MESSAGE));

    let sync = BurnRevealSync {
        msg_id: "01JBURNMSG0000000000000001".to_string(),
        conv_id: format!("dm:{}", "aa".repeat(32)),
        reader_uid: [0x22; 32],
        revealed_at_ms: 1_766_000_000_000,
        expires_at_ms: 1_766_000_030_000,
    };
    assert!(sync.validate().is_ok());

    let frame = ControlFrame::BurnRevealSync(sync.clone());
    assert_eq!(encode_postcard(&frame).unwrap()[0], 34);
    let encoded = encode_length_prefixed(&frame, MAX_CONTROL_FRAME_BYTES).unwrap();
    let (decoded, consumed): (ControlFrame, usize) =
        decode_length_prefixed(&encoded, MAX_CONTROL_FRAME_BYTES).unwrap();
    assert_eq!(consumed, encoded.len());
    assert_eq!(decoded, frame);

    // Reject invalid timestamps and blank identifiers.
    let bad_ts = BurnRevealSync {
        msg_id: "m1".to_string(),
        conv_id: "dm:aa".to_string(),
        reader_uid: [0x22; 32],
        revealed_at_ms: 1000,
        expires_at_ms: 999,
    };
    assert!(bad_ts.validate().is_err());

    let bad_id = BurnRevealSync {
        msg_id: " bad ".to_string(),
        conv_id: "dm:aa".to_string(),
        reader_uid: [0x22; 32],
        revealed_at_ms: 1000,
        expires_at_ms: 2000,
    };
    assert!(bad_id.validate().is_err());
}
