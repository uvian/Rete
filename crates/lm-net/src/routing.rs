//! Smart `RouteTable` implementing direct-first routing, load/RTT-aware bridge selection,
//! and seamless bridge failover (`docs/02-protocol-and-relay-spec.md` Section 3.B).
//!
//! Routing invariants:
//! 1. **Direct-first**: Whenever a peer has an active same-subnet `DiscoveryBeacon`, `Route::Direct`
//!    is ALWAYS selected regardless of how many bridges advertise that peer.
//! 2. **Smart bridge selection**: When a peer is only reachable via `BridgeGossip` (TTL=1), choose
//!    the active bridge with the lowest `bridge_load`, breaking ties by lowest `rtt_ms` (and then
//!    deterministically by `bridge_id`).
//! 3. **Seamless failover**: If the active bridge goes offline or rejects/fails a relay attempt,
//!    immediately promote the next best backup bridge without dropping peer reachability.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use lm_proto::{DeviceId, DeviceType, PresenceStatus, PublicKeyBytes, RemotePeerSummary, UserId};

use crate::discovery::DiscoveredPeer;

/// Selected next-hop transport path to reach a remote `DeviceID`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// Peer is directly reachable on a local physical subnet (always preferred).
    Direct(SocketAddr),
    /// Peer is reachable via a dual-homed TTL=1 bridge node using Stream `0x03` + E2EE.
    Relayed {
        bridge_id: DeviceId,
        bridge_dev_pk: PublicKeyBytes,
        bridge_addr: SocketAddr,
        bridge_load: u8,
        rtt_ms: u16,
    },
}

impl Route {
    pub const fn is_direct(&self) -> bool {
        matches!(self, Self::Direct(_))
    }

    pub const fn is_relayed(&self) -> bool {
        matches!(self, Self::Relayed { .. })
    }
}

/// Candidate dual-homed bridge advertising reachability to a remote peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeCandidate {
    pub bridge_id: DeviceId,
    pub bridge_dev_pk: PublicKeyBytes,
    pub bridge_addr: SocketAddr,
    pub bridge_load: u8,
    pub rtt_ms: u16,
    pub last_seen: Instant,
}

impl BridgeCandidate {
    fn sort_key(&self) -> (u8, u16, DeviceId) {
        (self.bridge_load, self.rtt_ms, self.bridge_id)
    }

    pub fn to_route(&self) -> Route {
        Route::Relayed {
            bridge_id: self.bridge_id,
            bridge_dev_pk: self.bridge_dev_pk,
            bridge_addr: self.bridge_addr,
            bridge_load: self.bridge_load,
            rtt_ms: self.rtt_ms,
        }
    }
}

/// Unified routing entry for a reachable peer (either direct or relayed via bridge).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerRoute {
    pub user_id: UserId,
    pub device_id: DeviceId,
    pub dev_pk: PublicKeyBytes,
    pub display_name: String,
    pub device_name: String,
    pub device_type: DeviceType,
    pub presence: PresenceStatus,
    pub route: Route,
    /// Ranked list of backup bridges (excluding the currently active bridge when relayed).
    pub backup_bridges: Vec<BridgeCandidate>,
}

/// State-change events emitted by [`RouteTable`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteEvent {
    /// A previously unreachable peer became reachable via `Route::Direct` or `Route::Relayed`.
    PeerAvailable(PeerRoute),
    /// An already reachable peer switched routes (e.g., Direct <-> Relayed, bridge failover,
    /// or updated bridge load/RTT/presence metadata).
    RouteUpdated(PeerRoute),
    /// A peer lost all direct and relayed routes and is now unreachable.
    PeerLost {
        device_id: DeviceId,
        user_id: UserId,
        display_name: String,
    },
}

#[derive(Debug, Clone)]
struct RelayedPeerEntry {
    summary: RemotePeerSummary,
    candidate: BridgeCandidate,
}

#[derive(Debug, Clone)]
struct PeerSlot {
    direct: Option<DiscoveredPeer>,
    bridges: HashMap<DeviceId, RelayedPeerEntry>,
    active: Option<PeerRoute>,
}

impl PeerSlot {
    fn new() -> Self {
        Self {
            direct: None,
            bridges: HashMap::new(),
            active: None,
        }
    }

    fn is_empty(&self) -> bool {
        self.direct.is_none() && self.bridges.is_empty()
    }

    fn compute_best_route(&self) -> Option<PeerRoute> {
        let mut sorted_bridges: Vec<(&DeviceId, &RelayedPeerEntry)> = self.bridges.iter().collect();
        sorted_bridges.sort_by_key(|(_, entry)| entry.candidate.sort_key());

        if let Some(direct) = &self.direct {
            let backup_bridges = sorted_bridges
                .into_iter()
                .map(|(_, entry)| entry.candidate.clone())
                .collect();
            return Some(PeerRoute {
                user_id: direct.user_id,
                device_id: direct.device_id,
                dev_pk: direct.dev_pk,
                display_name: direct.display_name.clone(),
                device_name: direct.device_name.clone(),
                device_type: direct.device_type,
                presence: direct.presence,
                route: Route::Direct(direct.quic_addr),
                backup_bridges,
            });
        }

        let (_, best) = sorted_bridges.first()?;
        let backup_bridges = sorted_bridges
            .iter()
            .skip(1)
            .map(|(_, entry)| entry.candidate.clone())
            .collect();

        Some(PeerRoute {
            user_id: best.summary.user_id,
            device_id: best.summary.device_id,
            dev_pk: best.summary.dev_pk,
            display_name: best.summary.display_name.clone(),
            device_name: best.summary.device_name.clone(),
            device_type: best.summary.device_type,
            presence: best.summary.presence,
            route: best.candidate.to_route(),
            backup_bridges,
        })
    }

    fn reconcile(&mut self) -> Option<RouteEvent> {
        let next = self.compute_best_route();
        let prev = self.active.take();

        match (prev, next) {
            (None, None) => None,
            (None, Some(route)) => {
                self.active = Some(route.clone());
                Some(RouteEvent::PeerAvailable(route))
            }
            (Some(old), None) => Some(RouteEvent::PeerLost {
                device_id: old.device_id,
                user_id: old.user_id,
                display_name: old.display_name,
            }),
            (Some(old), Some(new)) => {
                let changed = route_meaningfully_changed(&old, &new);
                self.active = Some(new.clone());
                if changed {
                    Some(RouteEvent::RouteUpdated(new))
                } else {
                    None
                }
            }
        }
    }
}

fn route_meaningfully_changed(a: &PeerRoute, b: &PeerRoute) -> bool {
    a.route != b.route
        || a.display_name != b.display_name
        || a.device_name != b.device_name
        || a.device_type != b.device_type
        || a.presence != b.presence
        || a.backup_bridges.len() != b.backup_bridges.len()
}

/// Pure, clock-injectable routing table combining direct neighbors and TTL=1 bridge gossip.
#[derive(Debug, Default)]
pub struct RouteTable {
    slots: HashMap<DeviceId, PeerSlot>,
}

impl RouteTable {
    pub fn new() -> Self {
        Self {
            slots: HashMap::new(),
        }
    }

    /// Inserts or updates a direct peer discovered via same-subnet `DiscoveryBeacon`.
    pub fn upsert_direct(&mut self, peer: DiscoveredPeer) -> Option<RouteEvent> {
        let slot = self
            .slots
            .entry(peer.device_id)
            .or_insert_with(PeerSlot::new);
        slot.direct = Some(peer);
        slot.reconcile()
    }

    /// Removes a direct peer (e.g., when its direct heartbeat timed out).
    ///
    /// If one or more bridges still advertise this peer, it seamlessly transitions from
    /// `Route::Direct` to the best `Route::Relayed`; otherwise emits `RouteEvent::PeerLost`.
    pub fn remove_direct(&mut self, device_id: &DeviceId) -> Option<RouteEvent> {
        let slot = self.slots.get_mut(device_id)?;
        slot.direct = None;
        let ev = slot.reconcile();
        if slot.is_empty() {
            self.slots.remove(device_id);
        }
        ev
    }

    /// Completely removes a peer (both direct and relayed routes) from the routing table.
    pub fn remove_peer(&mut self, device_id: &DeviceId) -> Option<RouteEvent> {
        let slot = self.slots.remove(device_id)?;
        slot.active.map(|prev| RouteEvent::PeerLost {
            device_id: prev.device_id,
            user_id: prev.user_id,
            display_name: prev.display_name,
        })
    }

    /// Records a single relayed peer advertised by `bridge_id` in a verified `BridgeGossip` chunk.
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_relayed(
        &mut self,
        bridge_id: DeviceId,
        bridge_dev_pk: PublicKeyBytes,
        bridge_addr: SocketAddr,
        bridge_load: u8,
        summary: RemotePeerSummary,
        now: Instant,
    ) -> Option<RouteEvent> {
        let target_id = summary.device_id;
        let rtt_ms = summary.rtt_ms;
        let slot = self.slots.entry(target_id).or_insert_with(PeerSlot::new);
        slot.bridges.insert(
            bridge_id,
            RelayedPeerEntry {
                summary,
                candidate: BridgeCandidate {
                    bridge_id,
                    bridge_dev_pk,
                    bridge_addr,
                    bridge_load,
                    rtt_ms,
                    last_seen: now,
                },
            },
        );
        slot.reconcile()
    }

    /// Reconciles a complete `BridgeGossip` epoch from `bridge_id`: any previously advertised
    /// target NOT present in `epoch_peer_ids` is removed from `bridge_id`'s candidate entries.
    pub fn retain_bridge_epoch_peers(
        &mut self,
        bridge_id: &DeviceId,
        epoch_peer_ids: &HashSet<DeviceId>,
    ) -> Vec<RouteEvent> {
        let mut events = Vec::new();
        let mut empty_targets = Vec::new();

        for (&target_id, slot) in &mut self.slots {
            if slot.bridges.contains_key(bridge_id) && !epoch_peer_ids.contains(&target_id) {
                slot.bridges.remove(bridge_id);
                if let Some(ev) = slot.reconcile() {
                    events.push(ev);
                }
                if slot.is_empty() {
                    empty_targets.push(target_id);
                }
            }
        }
        for id in empty_targets {
            self.slots.remove(&id);
        }
        events
    }

    /// Updates `bridge_load` across all relayed entries served by `bridge_id` (e.g. from a fresh
    /// `DiscoveryBeacon` emitted by that bridge), re-evaluating optimal bridge selection.
    pub fn update_bridge_load(&mut self, bridge_id: &DeviceId, bridge_load: u8) -> Vec<RouteEvent> {
        let mut events = Vec::new();
        for slot in self.slots.values_mut() {
            if let Some(entry) = slot.bridges.get_mut(bridge_id)
                && entry.candidate.bridge_load != bridge_load
            {
                entry.candidate.bridge_load = bridge_load;
                if let Some(ev) = slot.reconcile() {
                    events.push(ev);
                }
            }
        }
        events
    }

    /// Removes `bridge_id` from ALL relayed routes (e.g. when that bridge goes offline or fails
    /// QUIC connection), triggering immediate failover to the next lowest-load/RTT backup bridge.
    pub fn invalidate_bridge(&mut self, bridge_id: &DeviceId) -> Vec<RouteEvent> {
        let mut events = Vec::new();
        let mut empty_targets = Vec::new();

        for (&target_id, slot) in &mut self.slots {
            if slot.bridges.remove(bridge_id).is_some() {
                if let Some(ev) = slot.reconcile() {
                    events.push(ev);
                }
                if slot.is_empty() {
                    empty_targets.push(target_id);
                }
            }
        }
        for id in empty_targets {
            self.slots.remove(&id);
        }
        events
    }

    /// Removes `bridge_id` as a candidate for `target_device_id` specifically (e.g. when the
    /// bridge replied `RelayRejectReason::TargetUnreachable`).
    pub fn invalidate_bridge_for_peer(
        &mut self,
        bridge_id: &DeviceId,
        target_device_id: &DeviceId,
    ) -> Option<RouteEvent> {
        let slot = self.slots.get_mut(target_device_id)?;
        slot.bridges.remove(bridge_id)?;
        let ev = slot.reconcile();
        if slot.is_empty() {
            self.slots.remove(target_device_id);
        }
        ev
    }

    /// Expires stale relayed bridge entries whose `last_seen` exceeds `gossip_timeout`.
    pub fn sweep_expired_relayed(
        &mut self,
        now: Instant,
        gossip_timeout: Duration,
    ) -> Vec<RouteEvent> {
        let mut events = Vec::new();
        let mut empty_targets = Vec::new();

        for (&target_id, slot) in &mut self.slots {
            let before = slot.bridges.len();
            slot.bridges.retain(|_, entry| {
                now.saturating_duration_since(entry.candidate.last_seen) < gossip_timeout
            });
            if slot.bridges.len() != before {
                if let Some(ev) = slot.reconcile() {
                    events.push(ev);
                }
                if slot.is_empty() {
                    empty_targets.push(target_id);
                }
            }
        }
        for id in empty_targets {
            self.slots.remove(&id);
        }
        events
    }

    /// Returns the currently selected best [`PeerRoute`] for `device_id`.
    pub fn resolve(&self, device_id: &DeviceId) -> Option<PeerRoute> {
        self.slots
            .get(device_id)
            .and_then(|slot| slot.active.clone())
    }

    /// Returns an ordered list of candidate [`Route`]s to try for `device_id`:
    /// `Route::Direct` first (if available), followed by all bridges sorted by `(bridge_load, rtt_ms)`.
    pub fn candidate_routes(&self, device_id: &DeviceId) -> Vec<Route> {
        let Some(slot) = self.slots.get(device_id) else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(1 + slot.bridges.len());
        if let Some(direct) = &slot.direct {
            out.push(Route::Direct(direct.quic_addr));
        }
        let mut bridges: Vec<&BridgeCandidate> =
            slot.bridges.values().map(|e| &e.candidate).collect();
        bridges.sort_by_key(|c| c.sort_key());
        for cand in bridges {
            out.push(cand.to_route());
        }
        out
    }

    /// Returns the known `dev_pk` for `device_id` (from either direct discovery or bridge gossip).
    pub fn peer_dev_pk(&self, device_id: &DeviceId) -> Option<PublicKeyBytes> {
        self.slots
            .get(device_id)
            .and_then(|slot| slot.active.as_ref().map(|r| r.dev_pk))
    }

    /// Returns a snapshot of all currently reachable peers (direct and relayed).
    pub fn all_routes(&self) -> Vec<PeerRoute> {
        self.slots
            .values()
            .filter_map(|slot| slot.active.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};

    fn fake_id(byte: u8) -> [u8; 32] {
        [byte; 32]
    }

    fn summary(id: u8, name: &str, rtt_ms: u16) -> RemotePeerSummary {
        RemotePeerSummary {
            user_id: fake_id(id.wrapping_add(100)),
            device_id: fake_id(id),
            dev_pk: fake_id(id.wrapping_add(50)),
            display_name: name.to_string(),
            device_name: format!("Dev-{id}"),
            device_type: DeviceType::Desktop,
            presence: PresenceStatus::Online,
            rtt_ms,
        }
    }

    fn direct_peer(id: u8, name: &str, port: u16, now: Instant) -> DiscoveredPeer {
        DiscoveredPeer {
            user_id: fake_id(id.wrapping_add(100)),
            device_id: fake_id(id),
            dev_pk: fake_id(id.wrapping_add(50)),
            display_name: name.to_string(),
            department: String::new(),
            device_name: format!("Dev-{id}"),
            device_type: DeviceType::Desktop,
            presence: PresenceStatus::Online,
            status_text: String::new(),
            profile_version: 1,
            app_version: "0.1.0".to_string(),
            quic_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, id)), port),
            nic_name: Some("eth0".to_string()),
            subnet: Some((
                Ipv4Addr::new(192, 168, 1, 0),
                Ipv4Addr::new(255, 255, 255, 0),
            )),
            is_bridge: false,
            bridge_load: 0,
            capability_flags: 0,
            last_seen: now,
        }
    }

    #[test]
    fn prefers_direct_over_relayed_and_falls_back_on_direct_loss() {
        let mut table = RouteTable::new();
        let now = Instant::now();
        let target = fake_id(3);
        let b1 = fake_id(10);
        let b1_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10)), 47682);

        // Learn target via bridge first.
        let ev = table.upsert_relayed(b1, fake_id(110), b1_addr, 10, summary(3, "Charlie", 5), now);
        assert!(matches!(ev, Some(RouteEvent::PeerAvailable(_))));
        assert!(table.resolve(&target).unwrap().route.is_relayed());

        // Direct beacon arrives -> MUST immediately switch to Direct.
        let ev2 = table.upsert_direct(direct_peer(3, "Charlie", 47682, now));
        assert!(matches!(ev2, Some(RouteEvent::RouteUpdated(r)) if r.route.is_direct()));
        assert!(table.resolve(&target).unwrap().route.is_direct());
        assert_eq!(table.candidate_routes(&target).len(), 2);
        assert!(table.candidate_routes(&target)[0].is_direct());

        // Direct expires -> seamlessly falls back to Relayed via B1.
        let ev3 = table.remove_direct(&target);
        assert!(matches!(ev3, Some(RouteEvent::RouteUpdated(r)) if r.route.is_relayed()));
        assert!(table.resolve(&target).unwrap().route.is_relayed());
    }

    #[test]
    fn selects_lowest_load_then_lowest_rtt_and_fails_over_on_bridge_down() {
        let mut table = RouteTable::new();
        let now = Instant::now();
        let target = fake_id(9);

        let b1 = fake_id(1);
        let b2 = fake_id(2);
        let b3 = fake_id(3);
        let addr1 = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)), 47682);
        let addr2 = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 2)), 47682);
        let addr3 = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 3)), 47682);

        // B1: load=50, rtt=2ms
        table.upsert_relayed(b1, fake_id(101), addr1, 50, summary(9, "Target", 2), now);
        // B2: load=10, rtt=12ms (lower load -> beats B1)
        table.upsert_relayed(b2, fake_id(102), addr2, 10, summary(9, "Target", 12), now);
        // B3: load=10, rtt=4ms (same load as B2, lower rtt -> beats B2)
        table.upsert_relayed(b3, fake_id(103), addr3, 10, summary(9, "Target", 4), now);

        let best = table.resolve(&target).unwrap();
        assert!(matches!(best.route, Route::Relayed { bridge_id, .. } if bridge_id == b3));
        assert_eq!(best.backup_bridges.len(), 2);
        assert_eq!(best.backup_bridges[0].bridge_id, b2);
        assert_eq!(best.backup_bridges[1].bridge_id, b1);

        // Fail B3 -> automatic failover to B2.
        let fail_events = table.invalidate_bridge(&b3);
        assert_eq!(fail_events.len(), 1);
        let best2 = table.resolve(&target).unwrap();
        assert!(matches!(best2.route, Route::Relayed { bridge_id, .. } if bridge_id == b2));

        // Fail B2 -> automatic failover to B1.
        let _ = table.invalidate_bridge(&b2);
        let best3 = table.resolve(&target).unwrap();
        assert!(matches!(best3.route, Route::Relayed { bridge_id, .. } if bridge_id == b1));

        // Fail B1 -> PeerLost.
        let lost_events = table.invalidate_bridge(&b1);
        assert!(matches!(
            lost_events.as_slice(),
            [RouteEvent::PeerLost { device_id, .. }] if *device_id == target
        ));
        assert!(table.resolve(&target).is_none());
    }

    #[test]
    fn expires_stale_relayed_routes_and_reconciles_epochs() {
        let mut table = RouteTable::new();
        let t0 = Instant::now();
        let b1 = fake_id(20);
        let addr1 = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)), 47682);

        table.upsert_relayed(b1, fake_id(120), addr1, 5, summary(1, "P1", 3), t0);
        table.upsert_relayed(b1, fake_id(120), addr1, 5, summary(2, "P2", 3), t0);

        // Next complete epoch only includes P1 -> P2 is immediately withdrawn.
        let mut kept = HashSet::new();
        kept.insert(fake_id(1));
        let withdrawn = table.retain_bridge_epoch_peers(&b1, &kept);
        assert_eq!(withdrawn.len(), 1);
        assert!(table.resolve(&fake_id(1)).is_some());
        assert!(table.resolve(&fake_id(2)).is_none());

        // Timeout expires P1.
        let expired =
            table.sweep_expired_relayed(t0 + Duration::from_secs(31), Duration::from_secs(30));
        assert_eq!(expired.len(), 1);
        assert!(table.resolve(&fake_id(1)).is_none());
    }
}
