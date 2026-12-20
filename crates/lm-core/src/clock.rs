//! Four-timestamp SNTP-style clock sampling, stratum authority hierarchy,
//! and anti-drift consensus arbitration (pure, panic-free logic).

use lm_proto::{ClockSourceKind, DeviceType};
use serde::{Deserialize, Serialize};

/// Samples with RTT above this threshold are dropped as congested/outlier readings.
pub const MAX_ACCEPTABLE_RTT_MS: u64 = 50;

/// Maximum spread within the highest trusted stratum before aborting with `Conflict`.
pub const CONFLICT_SPREAD_THRESHOLD_MS: i64 = 5_000;

/// Deadzone within which clock drift is considered synchronized (`|offset_ms| < 2_000`).
pub const SYNCED_DEADZONE_MS: i64 = 2_000;

/// Offsets strictly larger than 10 minutes require explicit secondary confirmation.
pub const EXTRA_CONFIRM_OFFSET_MS: i64 = 600_000;

/// Cooldown window after a calibration during which `in_cooldown` is reported (1 hour).
pub const CALIBRATION_COOLDOWN_MS: u64 = 3_600_000;

/// Duration for which a LAN-calibrated desktop retains `LanCalibrated` L3 status (24 hours).
pub const LAN_CALIBRATED_TTL_MS: u64 = 86_400_000;

/// Number of back-to-back probes sent to each online peer per scan.
pub const CLOCK_PROBE_SAMPLES: usize = 3;

/// Per-probe timeout for a single `ClockProbeRequest` round-trip.
pub const CLOCK_PROBE_TIMEOUT_MS: u64 = 1_500;

/// Authoritative stratum levels (lower number = higher trust).
pub const STRATUM_MANUAL_REFERENCE: u8 = 1;
pub const STRATUM_MOBILE_NETWORK: u8 = 2;
pub const STRATUM_EXTERNAL_NTP: u8 = 2;
pub const STRATUM_LAN_CALIBRATED: u8 = 3;
pub const STRATUM_LOCAL_CMOS: u8 = 4;

/// Maps a [`ClockSourceKind`] to its canonical stratum level (1 = highest, 4 = lowest).
pub const fn stratum_for_source(kind: ClockSourceKind) -> u8 {
    match kind {
        ClockSourceKind::ManualReference => STRATUM_MANUAL_REFERENCE,
        ClockSourceKind::MobileNetwork => STRATUM_MOBILE_NETWORK,
        ClockSourceKind::ExternalNtp => STRATUM_EXTERNAL_NTP,
        ClockSourceKind::LanCalibrated => STRATUM_LAN_CALIBRATED,
        ClockSourceKind::LocalCmos => STRATUM_LOCAL_CMOS,
    }
}

/// Local node's clock authority state and inputs driving effective stratum resolution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalClockAuthority {
    pub stratum: u8,
    pub source_kind: ClockSourceKind,
    pub manual_reference: bool,
    pub os_source_kind: ClockSourceKind,
    pub is_domain_joined: bool,
    pub last_calibrated_at_ms: Option<u64>,
}

impl LocalClockAuthority {
    /// Initializes clock authority according to platform type:
    /// - `DeviceType::Android` -> `MobileNetwork` (L2)
    /// - `DeviceType::Desktop` -> `LocalCmos` (L4) until OS NTP status or calibration is applied
    pub fn new_for_device(device_type: DeviceType) -> Self {
        let os_source_kind = match device_type {
            DeviceType::Android => ClockSourceKind::MobileNetwork,
            DeviceType::Desktop => ClockSourceKind::LocalCmos,
        };
        let mut auth = Self {
            stratum: stratum_for_source(os_source_kind),
            source_kind: os_source_kind,
            manual_reference: false,
            os_source_kind,
            is_domain_joined: false,
            last_calibrated_at_ms: None,
        };
        auth.recompute(0);
        auth
    }

    /// Recomputes effective `(stratum, source_kind)` for `now_ms`.
    pub fn recompute(&mut self, now_ms: u64) {
        let effective_kind = if self.manual_reference {
            ClockSourceKind::ManualReference
        } else if matches!(
            self.os_source_kind,
            ClockSourceKind::MobileNetwork | ClockSourceKind::ExternalNtp
        ) {
            self.os_source_kind
        } else if self.last_calibrated_at_ms.is_some_and(|ts| {
            now_ms
                .checked_sub(ts)
                .is_some_and(|d| d < LAN_CALIBRATED_TTL_MS)
        }) {
            ClockSourceKind::LanCalibrated
        } else {
            ClockSourceKind::LocalCmos
        };
        self.source_kind = effective_kind;
        self.stratum = stratum_for_source(effective_kind);
    }

    /// Returns a snapshot whose effective `(stratum, source_kind)` are evaluated at `now_ms`.
    pub fn effective_at(&self, now_ms: u64) -> Self {
        let mut copy = self.clone();
        copy.recompute(now_ms);
        copy
    }

    /// Updates OS-reported clock provenance (`ExternalNtp` or `LocalCmos`) and optional
    /// manual reference override without losing calibration history.
    pub fn update_authority(
        &mut self,
        os_source_kind: ClockSourceKind,
        is_domain_joined: bool,
        manual_reference: Option<bool>,
        now_ms: u64,
    ) {
        self.os_source_kind = match os_source_kind {
            ClockSourceKind::MobileNetwork | ClockSourceKind::ExternalNtp => os_source_kind,
            ClockSourceKind::ManualReference
            | ClockSourceKind::LanCalibrated
            | ClockSourceKind::LocalCmos => ClockSourceKind::LocalCmos,
        };
        self.is_domain_joined = is_domain_joined;
        if let Some(manual) = manual_reference {
            self.manual_reference = manual;
        }
        self.recompute(now_ms);
    }

    /// Records a successful user-confirmed local clock calibration at `calibrated_at_ms`.
    pub fn mark_calibrated(&mut self, calibrated_at_ms: u64) {
        self.last_calibrated_at_ms = Some(calibrated_at_ms);
        self.recompute(calibrated_at_ms);
    }
}

/// Single SNTP-style four-timestamp sample (`offset_ms = peer_time - local_time`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockSample {
    pub offset_ms: i64,
    pub rtt_ms: u64,
}

/// Computes SNTP/NTP four-timestamp offset and round-trip time using `i128` arithmetic
/// to prevent signed overflow on large epoch timestamps.
///
/// - `rtt_ms = (t4 - t1) - (t3 - t2)`
/// - `offset_ms = ((t2 - t1) + (t3 - t4)) / 2` (positive means peer clock is ahead of local)
///
/// Returns `None` if timestamps are causally inconsistent or exceed `i64`/`u64` bounds.
pub fn compute_ntp_sample(t1: u64, t2: u64, t3: u64, t4: u64) -> Option<ClockSample> {
    let t1 = i128::from(t1);
    let t2 = i128::from(t2);
    let t3 = i128::from(t3);
    let t4 = i128::from(t4);

    let server_proc = t3 - t2;
    let total_elapsed = t4 - t1;
    if server_proc < 0 || total_elapsed < 0 {
        return None;
    }

    let rtt = total_elapsed - server_proc;
    if rtt < 0 {
        return None;
    }

    let offset = ((t2 - t1) + (t3 - t4)) / 2;
    Some(ClockSample {
        offset_ms: i64::try_from(offset).ok()?,
        rtt_ms: u64::try_from(rtt).ok()?,
    })
}

fn median_i64(values: &mut [i64]) -> Option<i64> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        Some(values[mid])
    } else {
        let avg = (i128::from(values[mid - 1]) + i128::from(values[mid])) / 2;
        i64::try_from(avg).ok()
    }
}

fn median_u64(values: &mut [u64]) -> Option<u64> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        Some(values[mid])
    } else {
        let avg = (u128::from(values[mid - 1]) + u128::from(values[mid])) / 2;
        u64::try_from(avg).ok()
    }
}

/// Filters out samples whose `rtt_ms > MAX_ACCEPTABLE_RTT_MS` (50 ms) and returns the median
/// offset and median RTT across the surviving readings.
pub fn aggregate_peer_samples(samples: &[ClockSample]) -> Option<ClockSample> {
    let mut offsets: Vec<i64> = Vec::with_capacity(samples.len());
    let mut rtts: Vec<u64> = Vec::with_capacity(samples.len());

    for s in samples {
        if s.rtt_ms <= MAX_ACCEPTABLE_RTT_MS {
            offsets.push(s.offset_ms);
            rtts.push(s.rtt_ms);
        }
    }

    Some(ClockSample {
        offset_ms: median_i64(&mut offsets)?,
        rtt_ms: median_u64(&mut rtts)?,
    })
}

/// Consensus status returned by [`evaluate_clock_consensus`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClockConsensusStatus {
    Synced,
    DriftDetected,
    Conflict,
    NoHigherTrustedSource,
}

/// Compact peer measurement fed into the pure [`evaluate_clock_consensus`] arbiter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClockPeerInput {
    pub device_id: String,
    pub stratum: u8,
    pub source_kind: ClockSourceKind,
    pub offset_ms: i64,
    pub rtt_ms: u64,
    pub is_own_device: bool,
    pub is_explicitly_trusted: bool,
}

/// Consensus arbitration output describing whether a safe calibration offset can be recommended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockConsensusReport {
    pub status: ClockConsensusStatus,
    pub recommended_offset_ms: Option<i64>,
    pub measured_offset_ms: Option<i64>,
    pub reference_stratum: Option<u8>,
    pub reference_device_ids: Vec<String>,
    pub source_count: usize,
    pub spread_ms: Option<i64>,
    pub requires_extra_confirm: bool,
    pub in_cooldown: bool,
}

fn is_in_cooldown(last_calibrated_at_ms: Option<u64>, now_ms: u64) -> bool {
    last_calibrated_at_ms.is_some_and(|ts| {
        now_ms
            .checked_sub(ts)
            .is_some_and(|d| d < CALIBRATION_COOLDOWN_MS)
    })
}

/// Evaluates anti-drift LAN clock consensus strictly one-way (`peer.stratum < local.stratum`)
/// over trusted peers only (`is_own_device || is_explicitly_trusted`).
pub fn evaluate_clock_consensus(
    local_authority: &LocalClockAuthority,
    peers: &[ClockPeerInput],
    now_ms: u64,
) -> ClockConsensusReport {
    let local = local_authority.effective_at(now_ms);
    let in_cooldown = is_in_cooldown(local.last_calibrated_at_ms, now_ms);

    let candidates: Vec<&ClockPeerInput> = peers
        .iter()
        .filter(|p| {
            p.stratum > 0
                && p.stratum < local.stratum
                && (p.is_own_device || p.is_explicitly_trusted)
        })
        .collect();

    let Some(best_stratum) = candidates.iter().map(|p| p.stratum).min() else {
        return ClockConsensusReport {
            status: ClockConsensusStatus::NoHigherTrustedSource,
            recommended_offset_ms: None,
            measured_offset_ms: None,
            reference_stratum: None,
            reference_device_ids: Vec::new(),
            source_count: 0,
            spread_ms: None,
            requires_extra_confirm: false,
            in_cooldown,
        };
    };

    let tier: Vec<&ClockPeerInput> = candidates
        .into_iter()
        .filter(|p| p.stratum == best_stratum)
        .collect();
    let reference_device_ids: Vec<String> = tier.iter().map(|p| p.device_id.clone()).collect();
    let mut offsets: Vec<i64> = tier.iter().map(|p| p.offset_ms).collect();

    let (Some(&min_offset), Some(&max_offset)) = (offsets.iter().min(), offsets.iter().max())
    else {
        return ClockConsensusReport {
            status: ClockConsensusStatus::NoHigherTrustedSource,
            recommended_offset_ms: None,
            measured_offset_ms: None,
            reference_stratum: None,
            reference_device_ids: Vec::new(),
            source_count: 0,
            spread_ms: None,
            requires_extra_confirm: false,
            in_cooldown,
        };
    };

    let spread_i128 = i128::from(max_offset) - i128::from(min_offset);
    let spread_ms = i64::try_from(spread_i128).unwrap_or(i64::MAX);

    if spread_i128 > i128::from(CONFLICT_SPREAD_THRESHOLD_MS) {
        return ClockConsensusReport {
            status: ClockConsensusStatus::Conflict,
            recommended_offset_ms: None,
            measured_offset_ms: None,
            reference_stratum: Some(best_stratum),
            reference_device_ids,
            source_count: tier.len(),
            spread_ms: Some(spread_ms),
            requires_extra_confirm: false,
            in_cooldown,
        };
    }

    let Some(median_offset) = median_i64(&mut offsets) else {
        return ClockConsensusReport {
            status: ClockConsensusStatus::NoHigherTrustedSource,
            recommended_offset_ms: None,
            measured_offset_ms: None,
            reference_stratum: None,
            reference_device_ids: Vec::new(),
            source_count: 0,
            spread_ms: None,
            requires_extra_confirm: false,
            in_cooldown,
        };
    };

    let abs_offset = median_offset.unsigned_abs();
    let requires_extra_confirm = abs_offset > EXTRA_CONFIRM_OFFSET_MS as u64;

    if abs_offset < SYNCED_DEADZONE_MS as u64 {
        ClockConsensusReport {
            status: ClockConsensusStatus::Synced,
            recommended_offset_ms: None,
            measured_offset_ms: Some(median_offset),
            reference_stratum: Some(best_stratum),
            reference_device_ids,
            source_count: tier.len(),
            spread_ms: Some(spread_ms),
            requires_extra_confirm: false,
            in_cooldown,
        }
    } else {
        ClockConsensusReport {
            status: ClockConsensusStatus::DriftDetected,
            recommended_offset_ms: Some(median_offset),
            measured_offset_ms: Some(median_offset),
            reference_stratum: Some(best_stratum),
            reference_device_ids,
            source_count: tier.len(),
            spread_ms: Some(spread_ms),
            requires_extra_confirm,
            in_cooldown,
        }
    }
}

/// Per-peer probe measurement returned to UI clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerClockMeasurement {
    pub user_id: String,
    pub device_id: String,
    pub display_name: String,
    pub device_name: String,
    pub device_type: String,
    pub is_own_device: bool,
    pub is_trusted: bool,
    pub supported: bool,
    pub stratum: Option<u8>,
    pub source_kind: Option<ClockSourceKind>,
    pub offset_ms: Option<i64>,
    pub rtt_ms: Option<u64>,
    pub sample_count: usize,
    pub rejected_sample_count: usize,
    pub eligible_as_reference: bool,
}

/// Full LAN clock probe snapshot produced by `LimesCore::probe_lan_clocks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockProbeReport {
    pub checked_at_ms: u64,
    pub local_authority: LocalClockAuthority,
    pub consensus: ClockConsensusReport,
    pub peers: Vec<PeerClockMeasurement>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(
        id: &str,
        stratum: u8,
        source_kind: ClockSourceKind,
        offset_ms: i64,
        is_own_device: bool,
        is_explicitly_trusted: bool,
    ) -> ClockPeerInput {
        ClockPeerInput {
            device_id: id.to_string(),
            stratum,
            source_kind,
            offset_ms,
            rtt_ms: 4,
            is_own_device,
            is_explicitly_trusted,
        }
    }

    #[test]
    fn compute_ntp_sample_deducts_rtt_and_prevents_overflow() {
        // Local lags peer by exactly 100_000 ms; RTT = 10 ms, server processing = 4 ms.
        let t1 = 1_766_218_948_000u64;
        let t2 = t1 + 100_005;
        let t3 = t2 + 4;
        let t4 = t1 + 14;
        let sample = compute_ntp_sample(t1, t2, t3, t4).expect("valid sample");
        assert_eq!(sample.rtt_ms, 10);
        assert_eq!(sample.offset_ms, 100_000);

        // Local runs ahead of peer by 5_000 ms; RTT = 6 ms, server processing = 2 ms.
        let ahead_t1 = 1_766_218_948_000u64;
        let ahead_t2 = ahead_t1 - 5_000 + 3;
        let ahead_t3 = ahead_t2 + 2;
        let ahead_t4 = ahead_t1 + 8;
        let ahead = compute_ntp_sample(ahead_t1, ahead_t2, ahead_t3, ahead_t4).expect("ahead");
        assert_eq!(ahead.rtt_ms, 6);
        assert_eq!(ahead.offset_ms, -5_000);

        // Near u64::MAX must not overflow when using i128 intermediate math.
        let big = u64::MAX - 1_000;
        let huge = compute_ntp_sample(big, big - 500, big - 498, big + 10).expect("no overflow");
        assert_eq!(huge.rtt_ms, 8);
        assert_eq!(huge.offset_ms, -504);

        // Causally inconsistent readings are rejected.
        assert_eq!(compute_ntp_sample(100, 200, 199, 110), None); // server_proc < 0
        assert_eq!(compute_ntp_sample(100, 200, 205, 99), None); // total_elapsed < 0
        assert_eq!(compute_ntp_sample(100, 200, 220, 105), None); // rtt < 0
    }

    #[test]
    fn aggregate_peer_samples_drops_high_rtt_and_uses_median() {
        let samples = vec![
            ClockSample {
                offset_ms: 120,
                rtt_ms: 4,
            },
            ClockSample {
                offset_ms: 9_999,
                rtt_ms: 51, // outlier > 50 ms, must be dropped
            },
            ClockSample {
                offset_ms: 140,
                rtt_ms: 6,
            },
            ClockSample {
                offset_ms: 130,
                rtt_ms: 50, // boundary: 50 ms is retained
            },
        ];
        let agg = aggregate_peer_samples(&samples).expect("aggregated");
        assert_eq!(agg.offset_ms, 130);
        assert_eq!(agg.rtt_ms, 6);

        // Even number of surviving samples averages the two middle values.
        let even = vec![
            ClockSample {
                offset_ms: 100,
                rtt_ms: 2,
            },
            ClockSample {
                offset_ms: 200,
                rtt_ms: 8,
            },
        ];
        assert_eq!(
            aggregate_peer_samples(&even),
            Some(ClockSample {
                offset_ms: 150,
                rtt_ms: 5
            })
        );

        // All samples > 50 ms -> None.
        let all_slow = vec![ClockSample {
            offset_ms: 10,
            rtt_ms: 55,
        }];
        assert_eq!(aggregate_peer_samples(&all_slow), None);
    }

    #[test]
    fn consensus_enforces_one_way_stratum_and_trust_whitelist() {
        let now = 2_000_000_000_000u64;
        let local_l3 = LocalClockAuthority {
            stratum: STRATUM_LAN_CALIBRATED,
            source_kind: ClockSourceKind::LanCalibrated,
            manual_reference: false,
            os_source_kind: ClockSourceKind::LocalCmos,
            is_domain_joined: false,
            last_calibrated_at_ms: Some(now - 10_000),
        };

        // Same-stratum (L3), lower-stratum (L4), stratum 0, and untrusted L1/L2 must be ignored.
        let peers = vec![
            peer(
                "same-l3",
                3,
                ClockSourceKind::LanCalibrated,
                50_000,
                true,
                true,
            ),
            peer(
                "worse-l4",
                4,
                ClockSourceKind::LocalCmos,
                80_000,
                true,
                true,
            ),
            peer(
                "invalid-0",
                0,
                ClockSourceKind::ManualReference,
                90_000,
                true,
                true,
            ),
            peer(
                "untrusted-l1",
                1,
                ClockSourceKind::ManualReference,
                70_000,
                false,
                false,
            ),
            peer(
                "untrusted-l2",
                2,
                ClockSourceKind::MobileNetwork,
                60_000,
                false,
                false,
            ),
        ];
        let report = evaluate_clock_consensus(&local_l3, &peers, now);
        assert_eq!(report.status, ClockConsensusStatus::NoHigherTrustedSource);
        assert_eq!(report.recommended_offset_ms, None);
        assert!(report.in_cooldown);

        // Adding a trusted L1 and an own L2 selects ONLY the highest tier (L1).
        let mut with_trusted = peers;
        with_trusted.push(peer(
            "trusted-l1",
            1,
            ClockSourceKind::ManualReference,
            45_000,
            false,
            true,
        ));
        with_trusted.push(peer(
            "own-l2",
            2,
            ClockSourceKind::MobileNetwork,
            15_000,
            true,
            false,
        ));
        let report2 = evaluate_clock_consensus(&local_l3, &with_trusted, now);
        assert_eq!(report2.status, ClockConsensusStatus::DriftDetected);
        assert_eq!(report2.reference_stratum, Some(1));
        assert_eq!(report2.recommended_offset_ms, Some(45_000));
        assert_eq!(report2.reference_device_ids, vec!["trusted-l1".to_string()]);
    }

    #[test]
    fn consensus_triggers_conflict_circuit_breaker_over_5s() {
        let now = 2_000_000_000_000u64;
        let local_l4 = LocalClockAuthority::new_for_device(DeviceType::Desktop);

        // Spread == 5_000 ms is allowed (boundary).
        let ok_peers = vec![
            peer("a", 2, ClockSourceKind::MobileNetwork, 10_000, true, false),
            peer("b", 2, ClockSourceKind::ExternalNtp, 15_000, false, true),
        ];
        let ok_report = evaluate_clock_consensus(&local_l4, &ok_peers, now);
        assert_eq!(ok_report.status, ClockConsensusStatus::DriftDetected);
        assert_eq!(ok_report.spread_ms, Some(5_000));
        assert_eq!(ok_report.recommended_offset_ms, Some(12_500));

        // Spread == 5_001 ms trips the Conflict circuit breaker and refuses recommendation.
        let bad_peers = vec![
            peer("a", 2, ClockSourceKind::MobileNetwork, 10_000, true, false),
            peer("b", 2, ClockSourceKind::ExternalNtp, 15_001, false, true),
        ];
        let bad_report = evaluate_clock_consensus(&local_l4, &bad_peers, now);
        assert_eq!(bad_report.status, ClockConsensusStatus::Conflict);
        assert_eq!(bad_report.spread_ms, Some(5_001));
        assert_eq!(bad_report.recommended_offset_ms, None);
    }

    #[test]
    fn consensus_deadzone_large_jump_and_cooldown_boundaries() {
        let now = 2_000_000_000_000u64;
        let local = LocalClockAuthority::new_for_device(DeviceType::Desktop);

        // Within ±2s deadzone -> Synced, no recommended offset.
        for dead in [-1_999i64, 0, 1_999] {
            let r = evaluate_clock_consensus(
                &local,
                &[peer(
                    "p",
                    2,
                    ClockSourceKind::MobileNetwork,
                    dead,
                    true,
                    false,
                )],
                now,
            );
            assert_eq!(r.status, ClockConsensusStatus::Synced);
            assert_eq!(r.recommended_offset_ms, None);
            assert_eq!(r.measured_offset_ms, Some(dead));
            assert!(!r.requires_extra_confirm);
        }

        // Exactly ±2_000 ms enters DriftDetected.
        for drift in [-2_000i64, 2_000] {
            let r = evaluate_clock_consensus(
                &local,
                &[peer(
                    "p",
                    2,
                    ClockSourceKind::MobileNetwork,
                    drift,
                    true,
                    false,
                )],
                now,
            );
            assert_eq!(r.status, ClockConsensusStatus::DriftDetected);
            assert_eq!(r.recommended_offset_ms, Some(drift));
        }

        // 10-minute extra confirm threshold (> 600_000 ms).
        let at_limit = evaluate_clock_consensus(
            &local,
            &[peer(
                "p",
                2,
                ClockSourceKind::MobileNetwork,
                600_000,
                true,
                false,
            )],
            now,
        );
        assert!(!at_limit.requires_extra_confirm);

        let over_pos = evaluate_clock_consensus(
            &local,
            &[peer(
                "p",
                2,
                ClockSourceKind::MobileNetwork,
                600_001,
                true,
                false,
            )],
            now,
        );
        assert!(over_pos.requires_extra_confirm);

        let over_neg = evaluate_clock_consensus(
            &local,
            &[peer(
                "p",
                2,
                ClockSourceKind::MobileNetwork,
                -600_001,
                true,
                false,
            )],
            now,
        );
        assert!(over_neg.requires_extra_confirm);

        // Cooldown boundary (1 hour).
        let mut cooling = local.clone();
        cooling.mark_calibrated(now - (CALIBRATION_COOLDOWN_MS - 1));
        assert!(
            evaluate_clock_consensus(
                &cooling,
                &[peer(
                    "p",
                    2,
                    ClockSourceKind::MobileNetwork,
                    10_000,
                    true,
                    false
                )],
                now,
            )
            .in_cooldown
        );

        let mut cooled = local;
        cooled.mark_calibrated(now - CALIBRATION_COOLDOWN_MS);
        assert!(
            !evaluate_clock_consensus(
                &cooled,
                &[peer(
                    "p",
                    2,
                    ClockSourceKind::MobileNetwork,
                    10_000,
                    true,
                    false
                )],
                now,
            )
            .in_cooldown
        );
    }

    #[test]
    fn local_clock_authority_transitions_and_24h_ttl() {
        let base = 2_000_000_000_000u64;

        let android = LocalClockAuthority::new_for_device(DeviceType::Android);
        assert_eq!(android.stratum, 2);
        assert_eq!(android.source_kind, ClockSourceKind::MobileNetwork);

        let mut desktop = LocalClockAuthority::new_for_device(DeviceType::Desktop);
        assert_eq!(desktop.stratum, 4);
        assert_eq!(desktop.source_kind, ClockSourceKind::LocalCmos);

        // Calibration upgrades L4 -> L3 for 24h.
        desktop.mark_calibrated(base);
        assert_eq!(desktop.effective_at(base + 1_000).stratum, 3);
        assert_eq!(
            desktop
                .effective_at(base + LAN_CALIBRATED_TTL_MS - 1)
                .source_kind,
            ClockSourceKind::LanCalibrated
        );
        assert_eq!(
            desktop.effective_at(base + LAN_CALIBRATED_TTL_MS).stratum,
            4
        );
        assert_eq!(
            desktop
                .effective_at(base + LAN_CALIBRATED_TTL_MS)
                .source_kind,
            ClockSourceKind::LocalCmos
        );

        // ExternalNtp upgrades to L2; manual reference overrides to L1 and restores L2 when disabled.
        desktop.update_authority(ClockSourceKind::ExternalNtp, true, Some(true), base);
        assert_eq!(desktop.stratum, 1);
        assert_eq!(desktop.source_kind, ClockSourceKind::ManualReference);
        assert!(desktop.is_domain_joined);

        desktop.update_authority(ClockSourceKind::ExternalNtp, true, Some(false), base);
        assert_eq!(desktop.stratum, 2);
        assert_eq!(desktop.source_kind, ClockSourceKind::ExternalNtp);
    }
}
