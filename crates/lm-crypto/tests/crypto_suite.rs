//! Comprehensive cryptographic tests for `lm-crypto`:
//! - Dual-tier identity, `DeviceCert` chain, forged signature interception
//! - Beacon / Gossip / Revocation / GroupMeta signature verification
//! - 1-RTT X25519 + HKDF-SHA256 + ChaCha20-Poly1305 E2EE handshake, consistency & attack defense
//! - One-time QR Pairing handshake
//! - Argon2id App Lock password, 24-character recovery code, encrypted backup KDF
//! - 10 MiB streaming chunked BLAKE3 hashing and corruption detection

use std::io::Cursor;

use lm_crypto::{
    AEAD_TAG_LEN, CryptoError, DeviceKeypair, E2eeInitiator, E2eeResponder, PairingClientHandshake,
    PairingServerHandshake, RECOVERY_CODE_CHARS, UserKeypair, blake3_hash, decrypt_backup_blob,
    derive_device_id, derive_network_hash, derive_user_id, encrypt_backup_blob,
    generate_pairing_secret, generate_recovery_code, hash_reader_chunked, hash_reader_whole,
    hash_recovery_code, hash_secret_argon2id, normalize_recovery_code, verify_bridge_gossip,
    verify_chunk, verify_device_cert, verify_device_cert_for_user, verify_device_revocation,
    verify_discovery_beacon, verify_group_meta_sync, verify_recovery_code, verify_same_account,
    verify_secret_argon2id,
};
use lm_proto::{
    BridgeGossip, CAP_DEFAULT_DESKTOP, DEFAULT_CHUNK_SIZE, DEFAULT_QUIC_PORT, DeviceCert,
    DeviceType, DiscoveryBeacon, E2eeHello, E2eeHelloAck, GOSSIP_TTL, GroupMetaSync,
    MAX_E2EE_CIPHERTEXT_FRAME_BYTES, PROTO_VERSION, PairingRequest, PairingResponse,
    PresenceStatus, RemotePeerSummary, decode_postcard, encode_postcard,
};

fn issue_pair(
    user: &UserKeypair,
    name: &str,
    device_type: DeviceType,
) -> (DeviceKeypair, DeviceCert) {
    let dev = DeviceKeypair::generate();
    let cert = user
        .issue_device_cert(
            dev.public_key(),
            dev.dh_public_key(),
            name.to_string(),
            device_type,
            1_765_000_000_000,
        )
        .unwrap();
    (dev, cert)
}

#[test]
fn dual_tier_identity_cert_verification_and_forged_signature_interception() {
    let alice_user = UserKeypair::generate();
    let bob_user = UserKeypair::generate();

    // Secret key roundtrip stability.
    let restored_user = UserKeypair::from_secret_bytes(*alice_user.secret_bytes());
    assert_eq!(restored_user.public_key(), alice_user.public_key());
    assert_eq!(
        restored_user.user_id(),
        derive_user_id(&alice_user.public_key())
    );

    let (alice_pc, alice_pc_cert) = issue_pair(&alice_user, "Alice-PC", DeviceType::Desktop);
    let (alice_phone, alice_phone_cert) =
        issue_pair(&alice_user, "Alice-Android", DeviceType::Android);
    let (_bob_pc, bob_pc_cert) = issue_pair(&bob_user, "Bob-PC", DeviceType::Desktop);

    let restored_dev = DeviceKeypair::from_secret_bytes(
        *alice_pc.sign_secret_bytes(),
        *alice_pc.dh_secret_bytes(),
    );
    assert_eq!(restored_dev.device_id(), alice_pc.device_id());
    assert_eq!(restored_dev.dh_public_key(), alice_pc.dh_public_key());

    // Valid certificate verification.
    let (uid, did) = verify_device_cert(&alice_pc_cert).unwrap();
    assert_eq!(uid, alice_user.user_id());
    assert_eq!(did, alice_pc.device_id());
    assert_eq!(
        verify_device_cert_for_user(&alice_phone_cert, &alice_user.user_id()).unwrap(),
        alice_phone.device_id()
    );

    // Same-account trust check succeeds for Alice's two devices and fails across accounts.
    assert_eq!(
        verify_same_account(&alice_pc_cert, &alice_phone_cert).unwrap(),
        alice_user.user_id()
    );
    assert!(matches!(
        verify_same_account(&alice_pc_cert, &bob_pc_cert),
        Err(CryptoError::IdentityMismatch { field: "user_pk" })
    ));

    // Forged / tampered DeviceCert cases must all be rejected.
    let mut tampered_name = alice_pc_cert.clone();
    tampered_name.device_name = "Spoofed-PC".to_string();
    assert!(matches!(
        verify_device_cert(&tampered_name),
        Err(CryptoError::InvalidSignature)
    ));

    let mut tampered_dh = alice_pc_cert.clone();
    tampered_dh.dev_dh_pk[0] ^= 0xFF;
    assert!(matches!(
        verify_device_cert(&tampered_dh),
        Err(CryptoError::InvalidSignature)
    ));

    let mut tampered_sig = alice_pc_cert.clone();
    tampered_sig.signature[0] ^= 0x01;
    assert!(matches!(
        verify_device_cert(&tampered_sig),
        Err(CryptoError::InvalidSignature)
    ));

    // Bob trying to impersonate Alice's user_pk with Bob's own signature.
    let mut impersonated = alice_pc_cert.clone();
    impersonated.signature = bob_user.sign(&impersonated.signing_bytes().unwrap());
    assert!(matches!(
        verify_device_cert(&impersonated),
        Err(CryptoError::InvalidSignature)
    ));

    // Device revocation & group metadata signature checks.
    let rev = alice_user
        .sign_device_revocation(alice_phone.device_id(), 1_765_000_555_000)
        .unwrap();
    assert_eq!(
        verify_device_revocation(&rev).unwrap(),
        alice_user.user_id()
    );

    let mut tampered_rev = rev.clone();
    tampered_rev.revoked_device_id[0] ^= 0x55;
    assert!(matches!(
        verify_device_revocation(&tampered_rev),
        Err(CryptoError::InvalidSignature)
    ));

    let mut group_meta = GroupMetaSync {
        group_id: "01JFGRP01".to_string(),
        group_name: "市政规划组".to_string(),
        owner_uid: alice_user.user_id(),
        member_version: 2,
        members: vec![alice_user.user_id(), bob_user.user_id()],
        announcement: "欢迎加入".to_string(),
        announcement_at_ms: 1_765_000_100_000,
        updated_at_ms: 1_765_000_100_000,
        owner_signature: [0u8; 64],
    };
    alice_user.sign_group_meta(&mut group_meta).unwrap();
    verify_group_meta_sync(&group_meta, &alice_user.public_key()).unwrap();

    let mut forged_group = group_meta.clone();
    forged_group.members.push([0xEE; 32]);
    assert!(matches!(
        verify_group_meta_sync(&forged_group, &alice_user.public_key()),
        Err(CryptoError::InvalidSignature)
    ));
}

#[test]
fn beacon_gossip_signatures_and_network_hash_isolation() {
    let default_net = derive_network_hash("");
    let default_net_again = derive_network_hash("");
    let team_a = derive_network_hash("urban-planning-2026");
    let team_b = derive_network_hash("structural-design-2026");
    assert_eq!(default_net, default_net_again);
    assert_ne!(default_net, team_a);
    assert_ne!(team_a, team_b);

    let user = UserKeypair::generate();
    let bridge_dev = DeviceKeypair::generate();
    let peer_dev = DeviceKeypair::generate();

    let mut beacon = DiscoveryBeacon {
        proto_version: PROTO_VERSION,
        app_version: "0.1.0".to_string(),
        network_hash: team_a,
        boot_id: 1001,
        seq: 1,
        user_id: user.user_id(),
        device_id: bridge_dev.device_id(),
        dev_pk: bridge_dev.public_key(),
        display_name: "王工".to_string(),
        department: "总师办".to_string(),
        device_name: "DualNIC-Host".to_string(),
        device_type: DeviceType::Desktop,
        presence: PresenceStatus::Online,
        status_text: "在线".to_string(),
        profile_version: 1,
        quic_port: DEFAULT_QUIC_PORT,
        is_bridge: true,
        bridge_load: 10,
        capability_flags: CAP_DEFAULT_DESKTOP,
        timestamp_ms: 1_765_000_000_000,
        signature: [0u8; 64],
    };
    bridge_dev.sign_beacon(&mut beacon).unwrap();
    verify_discovery_beacon(&beacon).unwrap();

    // Tampered beacon field rejected.
    let mut bad_beacon = beacon.clone();
    bad_beacon.quic_port = 47683;
    assert!(matches!(
        verify_discovery_beacon(&bad_beacon),
        Err(CryptoError::InvalidSignature)
    ));

    // Spoofed device_id != BLAKE3(dev_pk) rejected before signature check.
    let mut bad_id_beacon = beacon.clone();
    bad_id_beacon.device_id[0] ^= 0xFF;
    assert!(matches!(
        verify_discovery_beacon(&bad_id_beacon),
        Err(CryptoError::IdentityMismatch { field: "device_id" })
    ));

    // BridgeGossip signing & verification.
    let mut gossip = BridgeGossip {
        proto_version: PROTO_VERSION,
        network_hash: team_a,
        boot_id: 1001,
        epoch: 7,
        chunk_index: 0,
        chunk_total: 1,
        bridge_device_id: bridge_dev.device_id(),
        bridge_dev_pk: bridge_dev.public_key(),
        bridge_quic_port: DEFAULT_QUIC_PORT,
        bridge_load: 10,
        ttl: GOSSIP_TTL,
        timestamp_ms: 1_765_000_010_000,
        peers: vec![RemotePeerSummary {
            user_id: user.user_id(),
            device_id: peer_dev.device_id(),
            dev_pk: peer_dev.public_key(),
            display_name: "李工".to_string(),
            device_name: "Android-WiFi".to_string(),
            device_type: DeviceType::Android,
            presence: PresenceStatus::Online,
            rtt_ms: 4,
        }],
        signature: [0u8; 64],
    };
    bridge_dev.sign_gossip(&mut gossip).unwrap();
    verify_bridge_gossip(&gossip).unwrap();

    // Forged peer summary or forged gossip signature rejected.
    let mut bad_gossip_sig = gossip.clone();
    bad_gossip_sig.peers[0].rtt_ms = 999;
    assert!(matches!(
        verify_bridge_gossip(&bad_gossip_sig),
        Err(CryptoError::InvalidSignature)
    ));

    let mut bad_peer_id = gossip.clone();
    bad_peer_id.peers[0].device_id = derive_device_id(&[0x99; 32]);
    assert!(matches!(
        verify_bridge_gossip(&bad_peer_id),
        Err(CryptoError::IdentityMismatch {
            field: "peer.device_id"
        })
    ));
}

#[test]
fn e2ee_1rtt_handshake_consistency_and_mitm_defense() {
    let user_a = UserKeypair::generate();
    let user_c = UserKeypair::generate();
    let user_d = UserKeypair::generate();

    let (dev_a, cert_a) = issue_pair(&user_a, "Wired-Desktop-A", DeviceType::Desktop);
    let (dev_c, cert_c) = issue_pair(&user_c, "WiFi-Phone-C", DeviceType::Android);
    let (dev_d, cert_d) = issue_pair(&user_d, "Wrong-Target-D", DeviceType::Desktop);

    // 1. Complete 1-RTT handshake over wire serialization.
    let (initiator, hello) =
        E2eeInitiator::start(&dev_a, cert_a.clone(), dev_c.device_id()).unwrap();
    let hello_wire = encode_postcard(&hello).unwrap();
    let hello_decoded: E2eeHello = decode_postcard(&hello_wire).unwrap();

    let (ack, mut session_c, peer_seen_by_c) = E2eeResponder::accept(
        &dev_c,
        cert_c.clone(),
        Some(dev_a.device_id()),
        &hello_decoded,
    )
    .unwrap();
    assert_eq!(peer_seen_by_c.user_id, user_a.user_id());
    assert_eq!(peer_seen_by_c.device_id, dev_a.device_id());

    let ack_wire = encode_postcard(&ack).unwrap();
    let ack_decoded: E2eeHelloAck = decode_postcard(&ack_wire).unwrap();

    let (mut session_a, peer_seen_by_a) = initiator.finish(&ack_decoded).unwrap();
    assert_eq!(peer_seen_by_a.user_id, user_c.user_id());
    assert_eq!(peer_seen_by_a.device_id, dev_c.device_id());

    // 2. Bidirectional frame encryption / decryption consistency (empty, UTF-8, 1 MiB chunk).
    let messages_a2c: Vec<Vec<u8>> = vec![
        b"".to_vec(),
        "你好，这是经过双网卡中继的端到端加密消息！"
            .as_bytes()
            .to_vec(),
        vec![0x5A; DEFAULT_CHUNK_SIZE as usize],
    ];
    for (idx, plain) in messages_a2c.iter().enumerate() {
        let frame = session_a.encrypt_frame(plain).unwrap();
        assert_eq!(session_a.send_seq(), (idx + 1) as u64);
        // Ensure ciphertext does not leak plaintext for non-empty payloads.
        if !plain.is_empty() {
            assert_ne!(&frame[4..4 + plain.len()], plain.as_slice());
        }
        let decrypted = session_c.decrypt_frame(&frame).unwrap();
        assert_eq!(decrypted, *plain);
        assert_eq!(session_c.recv_seq(), (idx + 1) as u64);
    }

    // Reverse direction C -> A uses independent directional key.
    let c2a_frame = session_c.encrypt_frame(b"ACK from C").unwrap();
    // Cross-direction reflection back into C must fail.
    assert!(matches!(
        session_c.decrypt_frame(&c2a_frame),
        Err(CryptoError::AeadDecryptionFailed)
    ));
    assert_eq!(session_a.decrypt_frame(&c2a_frame).unwrap(), b"ACK from C");

    // 3. Ciphertext tampering & replay & out-of-order rejection.
    let frame1 = session_a.encrypt_frame(b"frame-1").unwrap();
    let frame2 = session_a.encrypt_frame(b"frame-2").unwrap();

    // Tamper 1 bit in frame1 -> must fail without advancing recv_seq.
    let mut tampered = frame1.clone();
    tampered[6] ^= 0x01;
    assert!(matches!(
        session_c.decrypt_frame(&tampered),
        Err(CryptoError::AeadDecryptionFailed)
    ));

    // Out-of-order frame2 before frame1 -> must fail due to monotonic nonce mismatch.
    assert!(matches!(
        session_c.decrypt_frame(&frame2),
        Err(CryptoError::AeadDecryptionFailed)
    ));

    // In-order frame1 then frame2 succeeds.
    assert_eq!(session_c.decrypt_frame(&frame1).unwrap(), b"frame-1");
    assert_eq!(session_c.decrypt_frame(&frame2).unwrap(), b"frame-2");

    // Replaying frame2 fails.
    assert!(matches!(
        session_c.decrypt_frame(&frame2),
        Err(CryptoError::AeadDecryptionFailed)
    ));

    // Oversized frame (> 2 MiB ciphertext) rejected.
    let too_big = vec![0u8; MAX_E2EE_CIPHERTEXT_FRAME_BYTES - AEAD_TAG_LEN + 1];
    assert!(matches!(
        session_a.encrypt_frame(&too_big),
        Err(CryptoError::CiphertextTooLarge { .. })
    ));

    // Split halves still work identically.
    let (mut tx_a, mut rx_a) = session_a.split();
    let (mut tx_c, mut rx_c) = session_c.split();
    let f = tx_a.encrypt_payload(b"split-a2c").unwrap();
    assert_eq!(rx_c.decrypt_payload(&f).unwrap(), b"split-a2c");
    let r = tx_c.encrypt_payload(b"split-c2a").unwrap();
    assert_eq!(rx_a.decrypt_payload(&r).unwrap(), b"split-c2a");

    // 4. Bridge MITM attacks during handshake must all fail.
    let (init_mitm, mut hello_mitm) =
        E2eeInitiator::start(&dev_a, cert_a.clone(), dev_c.device_id()).unwrap();
    // Bridge swaps ephemeral pubkey -> signature check fails at C.
    hello_mitm.eph_pk_a[0] ^= 0x80;
    assert!(matches!(
        E2eeResponder::accept(&dev_c, cert_c.clone(), Some(dev_a.device_id()), &hello_mitm),
        Err(CryptoError::InvalidSignature)
    ));
    drop(init_mitm);

    // Bridge routes A's hello (meant for C) to wrong target D -> transcript target_device_id mismatch!
    let (_init_redirect, hello_for_c) =
        E2eeInitiator::start(&dev_a, cert_a.clone(), dev_c.device_id()).unwrap();
    assert!(matches!(
        E2eeResponder::accept(&dev_d, cert_d, Some(dev_a.device_id()), &hello_for_c),
        Err(CryptoError::InvalidSignature)
    ));

    // Bridge tampers with RelayHeader src_device_id -> rejected by responder.
    assert!(matches!(
        E2eeResponder::accept(
            &dev_c,
            cert_c.clone(),
            Some(dev_d.device_id()),
            &hello_for_c
        ),
        Err(CryptoError::IdentityMismatch {
            field: "src_device_id"
        })
    ));

    // Bridge tampers with C's ack ephemeral key -> rejected by initiator.
    let (init_ack_tamper, hello_ok) =
        E2eeInitiator::start(&dev_a, cert_a, dev_c.device_id()).unwrap();
    let (mut ack_tampered, _, _) =
        E2eeResponder::accept(&dev_c, cert_c, Some(dev_a.device_id()), &hello_ok).unwrap();
    ack_tampered.eph_pk_c[3] ^= 0x01;
    assert!(matches!(
        init_ack_tamper.finish(&ack_tampered),
        Err(CryptoError::InvalidSignature)
    ));
}

#[test]
fn qr_pairing_channel_establishes_encrypted_least_privilege_exchange() {
    let desktop_user = UserKeypair::generate();
    let android_dev = DeviceKeypair::generate();
    let secret = generate_pairing_secret();

    // Android scans QR and starts pairing.
    let (client_hs, client_hello) = PairingClientHandshake::start(*secret);

    // Wrong pairing secret must be rejected immediately.
    let wrong_secret = generate_pairing_secret();
    assert!(matches!(
        PairingServerHandshake::accept(&wrong_secret, &client_hello),
        Err(CryptoError::InvalidAuthMac)
    ));

    // Desktop accepts with the real one-time secret.
    let (server_hello, mut desktop_chan) =
        PairingServerHandshake::accept(&secret, &client_hello).unwrap();
    let mut android_chan = client_hs.finish(&server_hello).unwrap();

    // Android sends encrypted PairingRequest.
    let req = PairingRequest {
        dev_pk: android_dev.public_key(),
        dev_dh_pk: android_dev.dh_public_key(),
        device_name: "Xiaomi-15".to_string(),
        device_type: DeviceType::Android,
    };
    let req_ct = android_chan
        .encrypt_frame(&encode_postcard(&req).unwrap())
        .unwrap();
    let req_plain = desktop_chan.decrypt_frame(&req_ct).unwrap();
    let decoded_req: PairingRequest = decode_postcard(&req_plain).unwrap();
    assert_eq!(decoded_req, req);

    // Desktop signs ONLY DeviceCert (no user_sk exported!) and returns PairingResponse.
    let cert = desktop_user
        .issue_device_cert(
            decoded_req.dev_pk,
            decoded_req.dev_dh_pk,
            decoded_req.device_name,
            decoded_req.device_type,
            1_765_000_000_000,
        )
        .unwrap();
    let resp = PairingResponse {
        device_cert: cert,
        user_pk: desktop_user.public_key(),
        display_name: "张三".to_string(),
        department: "总规室".to_string(),
        avatar_hash: None,
    };
    let resp_ct = desktop_chan
        .encrypt_frame(&encode_postcard(&resp).unwrap())
        .unwrap();
    let resp_plain = android_chan.decrypt_frame(&resp_ct).unwrap();
    let decoded_resp: PairingResponse = decode_postcard(&resp_plain).unwrap();

    let (uid, did) = verify_device_cert(&decoded_resp.device_cert).unwrap();
    assert_eq!(uid, desktop_user.user_id());
    assert_eq!(did, android_dev.device_id());
}

#[test]
fn argon2id_app_lock_recovery_code_and_backup_encryption() {
    // 1. App Lock password / PIN hashing & verification.
    let h1 = hash_secret_argon2id("Limes#Office2026").unwrap();
    let h2 = hash_secret_argon2id("Limes#Office2026").unwrap();
    assert!(h1.starts_with("$argon2id$v=19$"));
    assert_ne!(h1, h2); // Distinct random 16-byte salts.
    assert!(verify_secret_argon2id("Limes#Office2026", &h1).unwrap());
    assert!(!verify_secret_argon2id("WrongPass!", &h1).unwrap());
    assert!(matches!(
        verify_secret_argon2id("anything", "not-a-valid-phc"),
        Err(CryptoError::InvalidPasswordHashFormat)
    ));

    // 2. 24-char one-time recovery code generation, normalization & verification.
    let code = generate_recovery_code();
    assert_eq!(code.len(), RECOVERY_CODE_CHARS + 5); // 6 groups of 4 joined by 5 hyphens
    assert_eq!(code.split('-').count(), 6);
    assert!(code.split('-').all(|group| group.len() == 4));

    let normalized = normalize_recovery_code(&code).unwrap();
    assert_eq!(normalized.len(), RECOVERY_CODE_CHARS);

    let code_hash = hash_recovery_code(&code).unwrap();
    assert!(verify_recovery_code(&code, &code_hash).unwrap());

    // Tolerant of lowercase, spaces, and omitted hyphens.
    let loose_input = format!("  {}  ", normalized.to_ascii_lowercase());
    assert!(verify_recovery_code(&loose_input, &code_hash).unwrap());

    // Wrong code and malformed length return Ok(false).
    let mut wrong_code = normalized.as_bytes().to_vec();
    wrong_code[0] = if wrong_code[0] == b'A' { b'B' } else { b'A' };
    let wrong_code_str = String::from_utf8(wrong_code).unwrap();
    assert!(!verify_recovery_code(&wrong_code_str, &code_hash).unwrap());
    assert!(!verify_recovery_code("SHORT-CODE", &code_hash).unwrap());

    // 3. Encrypted `.limes-backup` blob KDF + ChaCha20-Poly1305 AAD protection.
    let backup_plaintext = b"SQLite snapshot + identity.key payload for migration";
    let encrypted = encrypt_backup_blob("TempBackupPass#99", backup_plaintext).unwrap();
    let decrypted = decrypt_backup_blob("TempBackupPass#99", &encrypted).unwrap();
    assert_eq!(decrypted, backup_plaintext);

    // Wrong passphrase rejected.
    assert!(matches!(
        decrypt_backup_blob("WrongPass", &encrypted),
        Err(CryptoError::AeadDecryptionFailed)
    ));

    // Tampering with salt/nonce header (AAD) rejected.
    let mut tampered_aad = encrypted.clone();
    tampered_aad[10] ^= 0xFF;
    assert!(matches!(
        decrypt_backup_blob("TempBackupPass#99", &tampered_aad),
        Err(CryptoError::AeadDecryptionFailed)
    ));

    // Tampering with magic header rejected as format error.
    let mut bad_magic = encrypted.clone();
    bad_magic[0] = b'X';
    assert!(matches!(
        decrypt_backup_blob("TempBackupPass#99", &bad_magic),
        Err(CryptoError::BackupFormatInvalid(_))
    ));
}

#[test]
fn blake3_10mb_virtual_file_streaming_chunk_hashing() {
    // Construct a deterministic 10 MiB virtual file (10 * 1 MiB).
    const TEN_MIB: usize = 10 * 1024 * 1024;
    let mut data = vec![0u8; TEN_MIB];
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let (chunks, _) = data.as_chunks_mut::<8>();
    for chunk in chunks {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *chunk = state.to_le_bytes();
    }

    let chunked = hash_reader_chunked(Cursor::new(&data), DEFAULT_CHUNK_SIZE).unwrap();
    assert_eq!(chunked.total_size, TEN_MIB as u64);
    assert_eq!(chunked.chunk_size, DEFAULT_CHUNK_SIZE);
    assert_eq!(chunked.chunks.len(), 10);

    // Whole-file hash must match both one-shot blake3_hash and hash_reader_whole.
    assert_eq!(chunked.file_hash, blake3_hash(&data));
    let (whole_size, whole_hash) = hash_reader_whole(Cursor::new(&data)).unwrap();
    assert_eq!(whole_size, TEN_MIB as u64);
    assert_eq!(whole_hash, chunked.file_hash);

    // Verify every single 1 MiB chunk digest independently.
    let cs = DEFAULT_CHUNK_SIZE as usize;
    for info in &chunked.chunks {
        assert_eq!(info.size, DEFAULT_CHUNK_SIZE);
        let start = (info.chunk_index as usize) * cs;
        let slice = &data[start..start + cs];
        assert!(verify_chunk(slice, &info.hash));
    }

    // Flip 1 byte in chunk #7 and confirm chunk verification detects corruption.
    let mut corrupted_chunk = data[7 * cs..8 * cs].to_vec();
    corrupted_chunk[12345] ^= 0x01;
    assert!(!verify_chunk(&corrupted_chunk, &chunked.chunks[7].hash));

    // Non-aligned size: 2 MiB + 12345 bytes -> 3 chunks.
    let partial_len = 2 * cs + 12345;
    let partial =
        hash_reader_chunked(Cursor::new(&data[..partial_len]), DEFAULT_CHUNK_SIZE).unwrap();
    assert_eq!(partial.total_size, partial_len as u64);
    assert_eq!(partial.chunks.len(), 3);
    assert_eq!(partial.chunks[2].size, 12345);
    assert!(verify_chunk(
        &data[2 * cs..partial_len],
        &partial.chunks[2].hash
    ));
    assert_eq!(partial.file_hash, blake3_hash(&data[..partial_len]));

    // Empty file -> 0 chunks, empty BLAKE3 hash.
    let empty = hash_reader_chunked(Cursor::new(b""), DEFAULT_CHUNK_SIZE).unwrap();
    assert_eq!(empty.total_size, 0);
    assert!(empty.chunks.is_empty());
    assert_eq!(empty.file_hash, blake3_hash(b""));

    // Invalid chunk_size == 0 must return error instead of panicking.
    assert!(matches!(
        hash_reader_chunked(Cursor::new(b"abc"), 0),
        Err(CryptoError::InvalidChunkSize(0))
    ));
}

#[test]
fn signed_release_manifest_verification_tamper_and_forged_key_rejection() {
    use lm_crypto::{
        OFFICIAL_RELEASE_PUBLISHER_PK, ReleasePublisherKeypair, effective_trusted_publisher_pks,
        verify_release_manifest, verify_release_package_file,
    };

    // Built-in official publisher PK is a valid Ed25519 verifying key.
    let default_trusted = effective_trusted_publisher_pks(&[]);
    assert_eq!(default_trusted.len(), 1);
    assert_eq!(default_trusted[0], OFFICIAL_RELEASE_PUBLISHER_PK);

    let publisher = ReleasePublisherKeypair::generate();
    let restored = ReleasePublisherKeypair::from_secret_hex(&publisher.secret_hex()).unwrap();
    assert_eq!(restored.public_key(), publisher.public_key());

    let forged_publisher = ReleasePublisherKeypair::generate();
    let trusted = vec![publisher.public_key()];

    let tmp_dir = if std::path::Path::new("D:\\").exists() {
        std::path::PathBuf::from("D:\\Cache\\limes\\test-tmp")
    } else {
        std::env::temp_dir().join("limes-crypto-tests")
    };
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let pkg_path = tmp_dir.join(format!("Limes_0.2.0_test_{}.exe", std::process::id()));
    let payload: Vec<u8> = (0..131_072u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&pkg_path, &payload).unwrap();

    // 1. Valid signature + unmodified installer passes full verification.
    let manifest = publisher
        .sign_release_file(
            &pkg_path,
            "0.2.0".to_string(),
            "0.1.0".to_string(),
            "windows-x86_64".to_string(),
            "修复若干问题并优化局域网传输".to_string(),
            1_766_000_000_000,
        )
        .unwrap();
    verify_release_manifest(&manifest, &trusted).unwrap();
    verify_release_package_file(&manifest, &pkg_path, &trusted).unwrap();

    // 2. Tampering with any signed manifest field fails signature verification.
    let mut tampered_manifest = manifest.clone();
    tampered_manifest.changelog.push_str(" [injected]");
    assert!(matches!(
        verify_release_manifest(&tampered_manifest, &trusted),
        Err(CryptoError::InvalidSignature)
    ));

    // 3. Forged publisher key (not in trusted allowlist) is rejected as UntrustedPublisher.
    let forged_manifest = forged_publisher
        .sign_release_file(
            &pkg_path,
            "0.2.0".to_string(),
            "0.1.0".to_string(),
            "windows-x86_64".to_string(),
            "forged".to_string(),
            1_766_000_000_000,
        )
        .unwrap();
    assert!(matches!(
        verify_release_manifest(&forged_manifest, &trusted),
        Err(CryptoError::UntrustedPublisher)
    ));
    assert!(matches!(
        verify_release_package_file(&forged_manifest, &pkg_path, &trusted),
        Err(CryptoError::UntrustedPublisher)
    ));

    // 4. Tampering 1 byte of the installer package fails BLAKE3 integrity verification.
    let mut tampered_bytes = payload.clone();
    tampered_bytes[4096] ^= 0xFF;
    let tampered_pkg_path =
        tmp_dir.join(format!("Limes_0.2.0_tampered_{}.exe", std::process::id()));
    std::fs::write(&tampered_pkg_path, &tampered_bytes).unwrap();
    assert!(matches!(
        verify_release_package_file(&manifest, &tampered_pkg_path, &trusted),
        Err(CryptoError::ReleaseIntegrityMismatch { .. })
    ));

    // 5. Truncated installer package fails size check.
    let truncated_pkg_path = tmp_dir.join(format!("Limes_0.2.0_trunc_{}.exe", std::process::id()));
    std::fs::write(&truncated_pkg_path, &payload[..1024]).unwrap();
    assert!(matches!(
        verify_release_package_file(&manifest, &truncated_pkg_path, &trusted),
        Err(CryptoError::ReleaseIntegrityMismatch { .. })
    ));

    let _ = std::fs::remove_file(&pkg_path);
    let _ = std::fs::remove_file(&tampered_pkg_path);
    let _ = std::fs::remove_file(&truncated_pkg_path);
}
