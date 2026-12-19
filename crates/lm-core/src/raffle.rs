//! Verifiable live interactive group raffle / draw cards (Fix-5B).
//!
//! Two real-time interactive modes are supported without changing the SQLite schema
//! (reusing `messages.extra_json` with `kind: "raffle"`):
//! 1. **Signup Joint Draw (`RaffleCardMode::Signup`)**: Group members join live and contribute
//!    a fresh 32-byte random nonce each. When full or triggered by the host, every node
//!    deterministically computes `BLAKE3(msg_id || sorted(user_id || nonce))` and runs an
//!    unbiased Fisher-Yates shuffle (draw N / random order / balanced groups).
//! 2. **Blind Box (`RaffleCardMode::BlindBox`)**: Host defines a lot pool and publishes
//!    `seed_commit = BLAKE3(host_seed)`. Members draw unique slots without replacement
//!    (either `Immediate` reveal or `AfterAllDrawn`). Once all slots are drawn (or host
//!    reveals early), `host_seed` is published so every member can cryptographically verify
//!    `BLAKE3(host_seed) == seed_commit` and every assigned lot.

use std::collections::{BTreeMap, HashSet};

use lm_proto::{
    HashBytes, MAX_RAFFLE_ITEM_CHARS, MAX_RAFFLE_PARTICIPANTS, MAX_RAFFLE_POOL_ITEMS, RaffleAction,
    RaffleActionKind,
};
use lm_storage::MessageRecord;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::identity::{hex_to_id, id_to_hex};

const DOMAIN_RAFFLE_SHUFFLE_V1: &[u8] = b"limes-raffle-shuffle-v1";
const DOMAIN_BLINDBOX_DECK_V1: &[u8] = b"limes-blindbox-deck-v1";

/// Interactive raffle card top-level mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RaffleCardMode {
    /// Mode 1: Live signup where every participant contributes a 32-byte random nonce.
    Signup,
    /// Mode 2: Committed blind-box lot cylinder where members draw unique slots without replacement.
    BlindBox,
}

/// Result interpretation sub-mode for `RaffleCardMode::Signup`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RaffleSubMode {
    /// Pick `draw_count` winners from the shuffled participant list.
    Draw,
    /// Produce a full randomized ordering of all participants.
    Order,
    /// Partition participants evenly into `group_count` balanced teams (size diff <= 1).
    Group,
}

/// Lot reveal policy for `RaffleCardMode::BlindBox`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlindBoxRevealMode {
    /// Show the drawn lot immediately when a member draws.
    Immediate,
    /// Hide individual lot contents until all slots are drawn (or host reveals early).
    AfterAllDrawn,
}

/// Per-user signup entry in `RaffleCardMode::Signup` (immutable once recorded to prevent grinding).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RaffleSignupParticipant {
    /// Lowercase 64-char hex of the 32-byte random nonce contributed by this participant.
    pub nonce_hex: String,
    pub joined_at: i64,
}

/// Per-user slot assignment in `RaffleCardMode::BlindBox`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlindBoxDrawEntry {
    pub drawer_uid: String,
    pub slot_index: u16,
    /// `Some(...)` immediately in `Immediate` mode, or populated once `revealed_seed` arrives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lot_text: Option<String>,
    pub drawn_at: i64,
}

/// Structured JSON metadata persisted in `messages.extra_json` for interactive raffle cards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RaffleCardExtra {
    pub kind: String,
    pub mode: RaffleCardMode,
    pub title: String,
    #[serde(default)]
    pub description: String,

    // --- Mode 1: Signup Joint Draw ---
    #[serde(default)]
    pub sub_mode: Option<RaffleSubMode>,
    #[serde(default)]
    pub draw_count: u16,
    #[serde(default)]
    pub group_count: u16,
    #[serde(default)]
    pub max_participants: Option<u16>,
    #[serde(default)]
    pub participants: BTreeMap<String, RaffleSignupParticipant>,
    #[serde(default)]
    pub finalized_participants: Vec<String>,

    // --- Mode 2: Blind Box ---
    #[serde(default)]
    pub reveal_mode: Option<BlindBoxRevealMode>,
    #[serde(default)]
    pub pool: Vec<String>,
    #[serde(default)]
    pub seed_commit: String,
    /// Secret 32-byte `host_seed` hex kept strictly on the host's local DB before reveal.
    /// NEVER transmitted over the wire in `CardWireEnvelope::Raffle`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_seed_local: Option<String>,
    /// Publicly disclosed 32-byte `host_seed` hex once all lots are drawn or host reveals early.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revealed_seed: Option<String>,
    #[serde(default)]
    pub draws: BTreeMap<String, BlindBoxDrawEntry>,

    // --- Shared Lifecycle ---
    #[serde(default)]
    pub finalized: bool,
    #[serde(default)]
    pub finalized_at: i64,
}

impl RaffleCardExtra {
    pub fn parse(raw: &str) -> Option<Self> {
        let parsed: Self = serde_json::from_str(raw).ok()?;
        if parsed.kind == "raffle" && !parsed.title.trim().is_empty() {
            Some(parsed)
        } else {
            None
        }
    }

    /// Returns a copy safe for wire serialization (`host_seed_local` always stripped).
    pub fn sanitized_for_wire(&self) -> Self {
        let mut copy = self.clone();
        copy.host_seed_local = None;
        copy
    }
}

/// Deterministic, independently re-computable outcome for `RaffleCardMode::Signup`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignupRaffleOutcome {
    pub combined_seed_hex: String,
    pub shuffled_uids: Vec<String>,
    pub winners: Vec<String>,
    pub groups: Vec<Vec<String>>,
    pub verified: bool,
}

/// Cryptographic verification result for `RaffleCardMode::BlindBox`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlindBoxVerification {
    pub seed_revealed: bool,
    pub commit_matched: bool,
    pub slots_valid: bool,
    pub all_lots_matched: bool,
    pub verified: bool,
    pub unclaimed_lots: Vec<(u16, String)>,
}

/// Computes `BLAKE3(msg_id || sorted(user_id || nonce))` over raw 32-byte IDs and nonces.
pub fn compute_signup_seed(msg_id: &str, participants: &[([u8; 32], [u8; 32])]) -> HashBytes {
    let mut sorted = participants.to_vec();
    sorted.sort_by_key(|(uid, _)| *uid);

    let mut hasher = blake3::Hasher::new();
    hasher.update(msg_id.as_bytes());
    for (uid, nonce) in &sorted {
        hasher.update(uid);
        hasher.update(nonce);
    }
    *hasher.finalize().as_bytes()
}

/// Draws an unbiased uniform integer in `[0, bound)` from a deterministic BLAKE3 XOF stream
/// using rejection sampling (eliminating modulo bias).
fn next_uniform_index(reader: &mut blake3::OutputReader, bound: usize) -> usize {
    if bound <= 1 {
        return 0;
    }
    let bound_u64 = bound as u64;
    let range: u64 = 1u64 << 32;
    let limit = range - (range % bound_u64);
    loop {
        let mut buf = [0u8; 4];
        reader.fill(&mut buf);
        let value = u32::from_le_bytes(buf) as u64;
        if value < limit {
            return (value % bound_u64) as usize;
        }
    }
}

/// Produces a deterministic, unbiased Fisher-Yates permutation of `0..len` derived from `(seed, domain)`.
pub fn deterministic_shuffle_indices(seed: &HashBytes, domain: &[u8], len: usize) -> Vec<usize> {
    let mut indices: Vec<usize> = (0..len).collect();
    if len <= 1 {
        return indices;
    }
    let mut hasher = blake3::Hasher::new_keyed(seed);
    hasher.update(domain);
    let mut reader = hasher.finalize_xof();

    for i in (1..len).rev() {
        let j = next_uniform_index(&mut reader, i + 1);
        indices.swap(i, j);
    }
    indices
}

/// Computes `seed_commit = BLAKE3(host_seed)` as a lowercase 64-char hex string.
pub fn compute_blind_box_commit(host_seed: &HashBytes) -> String {
    id_to_hex(blake3::hash(host_seed).as_bytes())
}

/// Deterministically shuffles `pool` using `(msg_id, host_seed)` to define the committed lot order.
pub fn compute_blind_box_deck(msg_id: &str, host_seed: &HashBytes, pool: &[String]) -> Vec<String> {
    let mut hasher = blake3::Hasher::new();
    hasher.update(DOMAIN_BLINDBOX_DECK_V1);
    hasher.update(msg_id.as_bytes());
    hasher.update(host_seed);
    let deck_seed: HashBytes = *hasher.finalize().as_bytes();

    let perm = deterministic_shuffle_indices(&deck_seed, DOMAIN_RAFFLE_SHUFFLE_V1, pool.len());
    perm.into_iter().map(|idx| pool[idx].clone()).collect()
}

/// Deterministically derives the winners / order / balanced groups for a finalized `Signup` raffle.
pub fn compute_signup_outcome(
    msg_id: &str,
    extra: &RaffleCardExtra,
) -> Option<SignupRaffleOutcome> {
    if extra.mode != RaffleCardMode::Signup || !extra.finalized {
        return None;
    }

    let uid_list: Vec<String> = if extra.finalized_participants.is_empty() {
        extra.participants.keys().cloned().collect()
    } else {
        extra.finalized_participants.clone()
    };
    if uid_list.is_empty() {
        return None;
    }

    let mut pairs: Vec<([u8; 32], [u8; 32], String)> = Vec::with_capacity(uid_list.len());
    let mut verified = true;
    for uid_hex in &uid_list {
        let Some(p) = extra.participants.get(uid_hex) else {
            verified = false;
            continue;
        };
        let (Ok(uid_bytes), Ok(nonce_bytes)) = (hex_to_id(uid_hex), hex_to_id(&p.nonce_hex)) else {
            verified = false;
            continue;
        };
        pairs.push((uid_bytes, nonce_bytes, uid_hex.clone()));
    }
    if pairs.is_empty() {
        return None;
    }

    // Sort canonically by 32-byte `user_id` ascending.
    pairs.sort_by_key(|(uid, _, _)| *uid);
    let raw_pairs: Vec<([u8; 32], [u8; 32])> = pairs.iter().map(|(u, n, _)| (*u, *n)).collect();
    let combined_seed = compute_signup_seed(msg_id, &raw_pairs);
    let perm = deterministic_shuffle_indices(&combined_seed, DOMAIN_RAFFLE_SHUFFLE_V1, pairs.len());
    let shuffled_uids: Vec<String> = perm.into_iter().map(|idx| pairs[idx].2.clone()).collect();

    let sub_mode = extra.sub_mode.unwrap_or(RaffleSubMode::Draw);
    let (winners, groups) = match sub_mode {
        RaffleSubMode::Draw => {
            let count = usize::from(extra.draw_count.max(1)).min(shuffled_uids.len());
            (shuffled_uids[..count].to_vec(), Vec::new())
        }
        RaffleSubMode::Order => (shuffled_uids.clone(), Vec::new()),
        RaffleSubMode::Group => {
            let k = if shuffled_uids.len() < 2 {
                1
            } else {
                usize::from(extra.group_count.max(2)).min(shuffled_uids.len())
            };
            let mut teams: Vec<Vec<String>> = vec![Vec::new(); k];
            for (idx, uid) in shuffled_uids.iter().enumerate() {
                teams[idx % k].push(uid.clone());
            }
            (Vec::new(), teams)
        }
    };

    Some(SignupRaffleOutcome {
        combined_seed_hex: id_to_hex(&combined_seed),
        shuffled_uids,
        winners,
        groups,
        verified,
    })
}

/// Verifies a `BlindBox` raffle's commitment (`BLAKE3(host_seed) == seed_commit`), slot uniqueness,
/// and exact lot correspondence once `revealed_seed` is published.
pub fn verify_blind_box(msg_id: &str, extra: &RaffleCardExtra) -> BlindBoxVerification {
    let mut seen_slots = HashSet::new();
    let mut slots_valid = true;
    for entry in extra.draws.values() {
        if (entry.slot_index as usize) >= extra.pool.len() || !seen_slots.insert(entry.slot_index) {
            slots_valid = false;
        }
    }

    let Some(seed_hex) = extra.revealed_seed.as_deref() else {
        return BlindBoxVerification {
            seed_revealed: false,
            commit_matched: false,
            slots_valid,
            all_lots_matched: false,
            verified: false,
            unclaimed_lots: Vec::new(),
        };
    };

    let Ok(seed_bytes) = hex_to_id(seed_hex) else {
        return BlindBoxVerification {
            seed_revealed: true,
            commit_matched: false,
            slots_valid,
            all_lots_matched: false,
            verified: false,
            unclaimed_lots: Vec::new(),
        };
    };

    let commit_matched = compute_blind_box_commit(&seed_bytes) == extra.seed_commit;
    if !commit_matched {
        return BlindBoxVerification {
            seed_revealed: true,
            commit_matched: false,
            slots_valid,
            all_lots_matched: false,
            verified: false,
            unclaimed_lots: Vec::new(),
        };
    }

    let deck = compute_blind_box_deck(msg_id, &seed_bytes, &extra.pool);
    let mut all_lots_matched = true;
    for entry in extra.draws.values() {
        let idx = entry.slot_index as usize;
        let Some(expected) = deck.get(idx) else {
            all_lots_matched = false;
            continue;
        };
        if let Some(actual) = entry.lot_text.as_deref()
            && actual != expected
        {
            all_lots_matched = false;
        }
    }

    let mut unclaimed_lots = Vec::new();
    for (idx, label) in deck.iter().enumerate() {
        let slot = idx as u16;
        if !seen_slots.contains(&slot) {
            unclaimed_lots.push((slot, label.clone()));
        }
    }

    BlindBoxVerification {
        seed_revealed: true,
        commit_matched,
        slots_valid,
        all_lots_matched,
        verified: commit_matched && slots_valid && all_lots_matched,
        unclaimed_lots,
    }
}

/// Returns the lowest unclaimed `slot_index` in `0..pool.len()` for a `BlindBox` card.
pub fn next_unclaimed_blind_box_slot(extra: &RaffleCardExtra) -> Option<u16> {
    let taken: HashSet<u16> = extra.draws.values().map(|d| d.slot_index).collect();
    (0..extra.pool.len())
        .map(|i| i as u16)
        .find(|slot| !taken.contains(slot))
}

/// Selects the first `limit` participants ordered deterministically by `(joined_at, user_id)`.
pub(crate) fn select_canonical_signup_participants(
    extra: &RaffleCardExtra,
    limit: Option<usize>,
) -> Vec<(String, String)> {
    let mut list: Vec<(i64, String, String)> = extra
        .participants
        .iter()
        .map(|(uid, p)| (p.joined_at, uid.clone(), p.nonce_hex.clone()))
        .collect();
    list.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    if let Some(max) = limit {
        list.truncate(max);
    }
    let mut out: Vec<(String, String)> = list.into_iter().map(|(_, u, n)| (u, n)).collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Applies a single `RaffleActionKind` onto a raffle message's `extra_json`.
///
/// Returns `Ok(Some(updated_json))` when state changed, `Ok(None)` for idempotent no-ops,
/// or `Err(...)` for unauthorized / invalid actions.
pub(crate) fn merge_raffle_action_into_extra(
    msg_id: &str,
    extra_json: &str,
    msg_sender_uid: &str,
    actor_uid_hex: &str,
    action: &RaffleActionKind,
    updated_at: i64,
) -> Result<Option<String>, CoreError> {
    let Some(mut extra) = RaffleCardExtra::parse(extra_json) else {
        return Err(CoreError::InvalidArgument(
            "目标消息不是互动抓阄卡片".to_string(),
        ));
    };

    match (extra.mode, action) {
        (RaffleCardMode::Signup, RaffleActionKind::SignupJoin { nonce }) => {
            if extra.finalized {
                return Err(CoreError::InvalidArgument("该抓阄已开奖结束".to_string()));
            }
            // First valid nonce per user is immutable (prevents nonce grinding).
            if extra.participants.contains_key(actor_uid_hex) {
                return Ok(None);
            }
            if let Some(max) = extra.max_participants
                && extra.participants.len() >= usize::from(max)
            {
                return Err(CoreError::InvalidArgument("报名人数已满".to_string()));
            }
            if extra.participants.len() >= MAX_RAFFLE_PARTICIPANTS {
                return Err(CoreError::InvalidArgument("参与人数已达上限".to_string()));
            }
            extra.participants.insert(
                actor_uid_hex.to_string(),
                RaffleSignupParticipant {
                    nonce_hex: id_to_hex(nonce),
                    joined_at: updated_at,
                },
            );
            // Auto-finalize deterministically as soon as `max_participants` is reached.
            if let Some(max) = extra.max_participants
                && extra.participants.len() >= usize::from(max)
            {
                let selected = select_canonical_signup_participants(&extra, Some(usize::from(max)));
                extra.finalized_participants = selected.into_iter().map(|(u, _)| u).collect();
                extra.finalized = true;
                extra.finalized_at = updated_at.max(extra.finalized_at);
            }
            let serialized = serde_json::to_string(&extra)
                .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
            Ok(Some(serialized))
        }

        (RaffleCardMode::Signup, RaffleActionKind::SignupFinalize { participants }) => {
            if actor_uid_hex != msg_sender_uid {
                return Err(CoreError::InvalidArgument(
                    "仅发起人可手动触发开奖".to_string(),
                ));
            }
            if participants.is_empty() || participants.len() > MAX_RAFFLE_PARTICIPANTS {
                return Err(CoreError::InvalidArgument("开奖参与人数不合法".to_string()));
            }
            if extra.sub_mode == Some(RaffleSubMode::Group) && participants.len() < 2 {
                return Err(CoreError::InvalidArgument(
                    "平均分组至少需要 2 人参与".to_string(),
                ));
            }

            let mut canonical_uids = Vec::with_capacity(participants.len());
            for (uid, nonce) in participants {
                let uid_hex = id_to_hex(uid);
                let nonce_hex = id_to_hex(nonce);
                // Anti-tampering check: host cannot alter any participant's already-observed nonce.
                if let Some(existing) = extra.participants.get(&uid_hex)
                    && existing.nonce_hex != nonce_hex
                {
                    return Err(CoreError::InvalidArgument(
                        "检测到参与者随机数不一致，已拒绝开奖帧".to_string(),
                    ));
                }
                extra
                    .participants
                    .entry(uid_hex.clone())
                    .or_insert(RaffleSignupParticipant {
                        nonce_hex,
                        joined_at: updated_at,
                    });
                canonical_uids.push(uid_hex);
            }
            canonical_uids.sort();
            canonical_uids.dedup();

            if extra.finalized && extra.finalized_participants == canonical_uids {
                return Ok(None);
            }
            extra.finalized_participants = canonical_uids;
            extra.finalized = true;
            extra.finalized_at = updated_at.max(extra.finalized_at);

            let serialized = serde_json::to_string(&extra)
                .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
            Ok(Some(serialized))
        }

        (
            RaffleCardMode::BlindBox,
            RaffleActionKind::BlindBoxDrawAssign {
                drawer_uid,
                slot_index,
                lot_text,
                drawn_at_ms,
            },
        ) => {
            if actor_uid_hex != msg_sender_uid {
                return Err(CoreError::InvalidArgument(
                    "仅盲盒发起人可分配签位".to_string(),
                ));
            }
            if (*slot_index as usize) >= extra.pool.len() {
                return Err(CoreError::InvalidArgument("签位索引越界".to_string()));
            }
            let drawer_hex = id_to_hex(drawer_uid);

            // Prevent double-assigning a slot to a different user (strict no-replacement).
            for (uid, existing) in &extra.draws {
                if existing.slot_index == *slot_index && uid != &drawer_hex {
                    return Err(CoreError::InvalidArgument(
                        "签位冲突：该签位已被其他成员领取".to_string(),
                    ));
                }
            }

            let mut resolved_lot = lot_text.as_deref().map(|s| {
                s.trim()
                    .chars()
                    .take(MAX_RAFFLE_ITEM_CHARS)
                    .collect::<String>()
            });

            // If seed was already revealed, independently derive & verify the exact lot text.
            if let Some(seed_hex) = extra.revealed_seed.as_deref()
                && let Ok(seed_bytes) = hex_to_id(seed_hex)
            {
                let deck = compute_blind_box_deck(msg_id, &seed_bytes, &extra.pool);
                if let Some(expected) = deck.get(*slot_index as usize) {
                    if let Some(actual) = resolved_lot.as_deref()
                        && actual != expected
                    {
                        return Err(CoreError::InvalidArgument(
                            "签位内容与承诺种子推导结果不一致".to_string(),
                        ));
                    }
                    resolved_lot = Some(expected.clone());
                }
            }

            if let Some(existing) = extra.draws.get_mut(&drawer_hex) {
                if existing.slot_index != *slot_index {
                    return Err(CoreError::InvalidArgument(
                        "该成员已领取其他签位".to_string(),
                    ));
                }
                if existing.lot_text.is_none() && resolved_lot.is_some() {
                    existing.lot_text = resolved_lot;
                    let serialized = serde_json::to_string(&extra)
                        .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
                    return Ok(Some(serialized));
                }
                return Ok(None);
            }

            extra.draws.insert(
                drawer_hex.clone(),
                BlindBoxDrawEntry {
                    drawer_uid: drawer_hex,
                    slot_index: *slot_index,
                    lot_text: resolved_lot,
                    drawn_at: (*drawn_at_ms).min(i64::MAX as u64) as i64,
                },
            );

            let serialized = serde_json::to_string(&extra)
                .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
            Ok(Some(serialized))
        }

        (RaffleCardMode::BlindBox, RaffleActionKind::BlindBoxReveal { host_seed }) => {
            if actor_uid_hex != msg_sender_uid {
                return Err(CoreError::InvalidArgument(
                    "仅盲盒发起人可公布种子揭晓".to_string(),
                ));
            }
            if compute_blind_box_commit(host_seed) != extra.seed_commit {
                return Err(CoreError::InvalidArgument(
                    "揭晓种子与初始承诺哈希不匹配".to_string(),
                ));
            }
            let deck = compute_blind_box_deck(msg_id, host_seed, &extra.pool);
            for entry in extra.draws.values_mut() {
                let Some(expected) = deck.get(entry.slot_index as usize) else {
                    return Err(CoreError::InvalidArgument("签位索引越界".to_string()));
                };
                if let Some(actual) = entry.lot_text.as_deref()
                    && actual != expected
                {
                    return Err(CoreError::InvalidArgument(
                        "已揭晓签面与种子校验结果不符".to_string(),
                    ));
                }
                entry.lot_text = Some(expected.clone());
            }

            let seed_hex = id_to_hex(host_seed);
            if extra.revealed_seed.as_deref() == Some(seed_hex.as_str()) && extra.finalized {
                return Ok(None);
            }
            extra.revealed_seed = Some(seed_hex);
            extra.finalized = true;
            extra.finalized_at = updated_at.max(extra.finalized_at);

            let serialized = serde_json::to_string(&extra)
                .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
            Ok(Some(serialized))
        }

        (RaffleCardMode::BlindBox, RaffleActionKind::BlindBoxDrawRequest { .. }) => {
            // Draw requests are handled directly by the host before broadcasting `BlindBoxDrawAssign`.
            Ok(None)
        }

        _ => Err(CoreError::InvalidArgument(
            "操作类型与当前抓阄卡片模式不匹配".to_string(),
        )),
    }
}

/// Merges two serialized `RaffleCardExtra` payloads (for `SyncBatch.messages` reconciliation),
/// always preserving the local device's secret `host_seed_local`.
pub(crate) fn merge_raffle_extra_states(
    msg_id: &str,
    local_extra: &str,
    remote_extra: &str,
) -> Option<String> {
    let mut local = RaffleCardExtra::parse(local_extra)?;
    let remote = RaffleCardExtra::parse(remote_extra)?;
    if local.mode != remote.mode {
        return None;
    }

    let mut changed = false;
    match local.mode {
        RaffleCardMode::Signup => {
            for (uid, p) in remote.participants {
                if !local.participants.contains_key(&uid)
                    && local.participants.len() < MAX_RAFFLE_PARTICIPANTS
                {
                    local.participants.insert(uid, p);
                    changed = true;
                }
            }
            if remote.finalized && !local.finalized {
                // Only accept remote finalization if all finalized UIDs have nonces and don't contradict local nonces.
                let mut valid = !remote.finalized_participants.is_empty();
                for uid in &remote.finalized_participants {
                    if !local.participants.contains_key(uid) {
                        valid = false;
                        break;
                    }
                }
                if valid {
                    local.finalized = true;
                    local.finalized_at = remote.finalized_at.max(local.finalized_at);
                    local.finalized_participants = remote.finalized_participants;
                    changed = true;
                }
            } else if !local.finalized
                && let Some(max) = local.max_participants
                && local.participants.len() >= usize::from(max)
            {
                let selected = select_canonical_signup_participants(&local, Some(usize::from(max)));
                local.finalized_participants = selected.into_iter().map(|(u, _)| u).collect();
                local.finalized = true;
                local.finalized_at = local
                    .participants
                    .values()
                    .map(|p| p.joined_at)
                    .max()
                    .unwrap_or(0);
                changed = true;
            }
        }
        RaffleCardMode::BlindBox => {
            if local.seed_commit != remote.seed_commit || local.pool != remote.pool {
                return None;
            }
            let mut taken_slots: HashSet<u16> =
                local.draws.values().map(|d| d.slot_index).collect();
            for (uid, entry) in remote.draws {
                if (entry.slot_index as usize) >= local.pool.len() {
                    continue;
                }
                if let Some(existing) = local.draws.get_mut(&uid) {
                    if existing.slot_index == entry.slot_index
                        && existing.lot_text.is_none()
                        && entry.lot_text.is_some()
                    {
                        existing.lot_text = entry.lot_text;
                        changed = true;
                    }
                } else if !taken_slots.contains(&entry.slot_index) {
                    taken_slots.insert(entry.slot_index);
                    local.draws.insert(uid, entry);
                    changed = true;
                }
            }
            if local.revealed_seed.is_none()
                && let Some(seed_hex) = remote.revealed_seed.as_deref()
                && let Ok(seed_bytes) = hex_to_id(seed_hex)
                && compute_blind_box_commit(&seed_bytes) == local.seed_commit
            {
                let deck = compute_blind_box_deck(msg_id, &seed_bytes, &local.pool);
                let mut ok = true;
                for entry in local.draws.values() {
                    let Some(expected) = deck.get(entry.slot_index as usize) else {
                        ok = false;
                        break;
                    };
                    if let Some(actual) = entry.lot_text.as_deref()
                        && actual != expected
                    {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    for entry in local.draws.values_mut() {
                        if let Some(expected) = deck.get(entry.slot_index as usize) {
                            entry.lot_text = Some(expected.clone());
                        }
                    }
                    local.revealed_seed = Some(seed_hex.to_string());
                    local.finalized = true;
                    local.finalized_at = remote.finalized_at.max(local.finalized_at);
                    changed = true;
                }
            }
        }
    }

    if changed {
        serde_json::to_string(&local).ok()
    } else {
        None
    }
}

/// Extracts raffle actions updated at `>= since_ts` from a stored message for `SyncBatch.raffle_actions`.
pub(crate) fn extract_raffle_actions_since(
    msg: &MessageRecord,
    since_ts: i64,
) -> Vec<RaffleAction> {
    let Some(raw) = msg.extra_json.as_deref() else {
        return Vec::new();
    };
    let Some(raffle) = RaffleCardExtra::parse(raw) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    match raffle.mode {
        RaffleCardMode::Signup => {
            for (uid_hex, p) in &raffle.participants {
                if p.joined_at >= since_ts
                    && let (Ok(user_id), Ok(nonce)) = (hex_to_id(uid_hex), hex_to_id(&p.nonce_hex))
                {
                    out.push(RaffleAction {
                        msg_id: msg.msg_id.clone(),
                        conv_id: msg.conv_id.clone(),
                        user_id,
                        action: RaffleActionKind::SignupJoin { nonce },
                        updated_at_ms: p.joined_at.max(0) as u64,
                    });
                }
            }
            if raffle.finalized
                && raffle.finalized_at >= since_ts
                && let Ok(author_uid) = hex_to_id(&msg.sender_uid)
            {
                let mut pairs = Vec::new();
                let uid_list: Vec<&String> = if raffle.finalized_participants.is_empty() {
                    raffle.participants.keys().collect()
                } else {
                    raffle.finalized_participants.iter().collect()
                };
                for uid_hex in uid_list {
                    if let Some(p) = raffle.participants.get(uid_hex)
                        && let (Ok(uid), Ok(nonce)) = (hex_to_id(uid_hex), hex_to_id(&p.nonce_hex))
                    {
                        pairs.push((uid, nonce));
                    }
                }
                if !pairs.is_empty() {
                    out.push(RaffleAction {
                        msg_id: msg.msg_id.clone(),
                        conv_id: msg.conv_id.clone(),
                        user_id: author_uid,
                        action: RaffleActionKind::SignupFinalize {
                            participants: pairs,
                        },
                        updated_at_ms: raffle.finalized_at.max(0) as u64,
                    });
                }
            }
        }
        RaffleCardMode::BlindBox => {
            let Ok(author_uid) = hex_to_id(&msg.sender_uid) else {
                return out;
            };
            for entry in raffle.draws.values() {
                if entry.drawn_at >= since_ts
                    && let Ok(drawer_uid) = hex_to_id(&entry.drawer_uid)
                {
                    let disclosed_lot = if raffle.revealed_seed.is_some()
                        || raffle.reveal_mode == Some(BlindBoxRevealMode::Immediate)
                    {
                        entry.lot_text.clone()
                    } else {
                        None
                    };
                    out.push(RaffleAction {
                        msg_id: msg.msg_id.clone(),
                        conv_id: msg.conv_id.clone(),
                        user_id: author_uid,
                        action: RaffleActionKind::BlindBoxDrawAssign {
                            drawer_uid,
                            slot_index: entry.slot_index,
                            lot_text: disclosed_lot,
                            drawn_at_ms: entry.drawn_at.max(0) as u64,
                        },
                        updated_at_ms: entry.drawn_at.max(0) as u64,
                    });
                }
            }
            if let Some(seed_hex) = raffle.revealed_seed.as_deref()
                && raffle.finalized_at >= since_ts
                && let Ok(host_seed) = hex_to_id(seed_hex)
            {
                out.push(RaffleAction {
                    msg_id: msg.msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    user_id: author_uid,
                    action: RaffleActionKind::BlindBoxReveal { host_seed },
                    updated_at_ms: raffle.finalized_at.max(0) as u64,
                });
            }
        }
    }
    out
}

/// Validates and cleans a Blind Box lot pool (`2..=MAX_RAFFLE_POOL_ITEMS` non-empty trimmed items).
pub fn sanitize_blind_box_pool(pool: Vec<String>) -> Result<Vec<String>, CoreError> {
    let cleaned: Vec<String> = pool
        .into_iter()
        .map(|s| {
            s.trim()
                .chars()
                .take(MAX_RAFFLE_ITEM_CHARS)
                .collect::<String>()
        })
        .filter(|s| !s.is_empty())
        .take(MAX_RAFFLE_POOL_ITEMS)
        .collect();
    if cleaned.len() < 2 {
        return Err(CoreError::InvalidArgument(
            "盲盒签池至少需要 2 个有效签项".to_string(),
        ));
    }
    Ok(cleaned)
}
