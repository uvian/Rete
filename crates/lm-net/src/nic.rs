//! Physical IPv4 NIC enumeration, virtual adapter filtering, and subnet classification.
//!
//! Enforces `docs/02-protocol-and-relay-spec.md` Section 2:
//! - Filters loopback (`127.0.0.0/8`), link-local (`169.254.0.0/16`), unspecified/multicast, and
//!   known virtual adapters (`vEthernet (WSL)`, `Docker`, `Hyper-V`, `VMware`, `VirtualBox`,
//!   `Tailscale`, `Clash`, `Meta`, `ZeroTier`, `WireGuard`, `Radmin`, `Hamachi`, `utun`, etc.).
//! - Supports `allow_nic_keywords` (whitelist override) and `ignored_nic_keywords` (blacklist).
//! - Marks `is_bridge = true` when remaining active interfaces span `>= 2` distinct IPv4 subnets.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr};

use crate::NetError;

/// Default virtual adapter name substrings (matched case-insensitively).
const DEFAULT_VIRTUAL_SUBSTRINGS: &[&str] = &[
    "vethernet",
    "wsl",
    "docker",
    "hyper-v",
    "vmware",
    "virtualbox",
    "vbox",
    "tailscale",
    "clash",
    "mihomo",
    "flclash",
    "sing-box",
    "zerotier",
    "wireguard",
    "radmin",
    "hamachi",
    "utun",
    "veth",
    "virbr",
    "teredo",
    "isatap",
    "loopback",
    "wintun",
    "npcap",
    "nordlynx",
    "mullvad",
    "nebula",
    "flannel",
    "kube",
    "metatunnel",
    // Android cellular, tunnel, loopback dummy, Wi-Fi Direct, and hotspot interfaces
    "rmnet",
    "ccmni",
    "pdp",
    "seth_lte",
    "wwan",
    "dummy",
    "p2p",
    "swlan",
    "softap",
    "ap0",
    "ip6tnl",
];

/// Virtual interface prefixes that should match at interface-name start (e.g. `br-1234`, `cni0`, `tun0`).
const DEFAULT_VIRTUAL_PREFIXES: &[&str] = &["br-", "cni", "tun", "clat", "v4-", "epdg", "ipsec"];

/// Raw IPv4 interface description extracted from the OS or constructed in unit tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawIpv4Interface {
    pub name: String,
    pub ip: Ipv4Addr,
    pub netmask: Ipv4Addr,
    pub broadcast: Option<Ipv4Addr>,
}

/// Filter policy controlling physical NIC selection and user whitelist/blacklist overrides.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NicFilterConfig {
    /// Case-insensitive substrings that force-allow a matching NIC even if it looks virtual.
    pub allow_nic_keywords: Vec<String>,
    /// Case-insensitive substrings that force-ignore a matching NIC.
    pub ignored_nic_keywords: Vec<String>,
    /// Allows `127.0.0.0/8` loopback interfaces (strictly `false` in production; useful in tests).
    pub allow_loopback: bool,
}

/// Active physical IPv4 interface selected for LAN discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhysicalNic {
    pub name: String,
    pub ip: Ipv4Addr,
    pub netmask: Ipv4Addr,
    pub network: Ipv4Addr,
    pub broadcast: Ipv4Addr,
    pub prefix_len: u8,
}

impl PhysicalNic {
    /// Returns `(network, netmask)` uniquely identifying this NIC's IPv4 subnet.
    pub const fn subnet_key(&self) -> (Ipv4Addr, Ipv4Addr) {
        (self.network, self.netmask)
    }

    /// Returns `true` if `peer_ip` belongs to this NIC's IPv4 subnet.
    pub fn contains_ip(&self, peer_ip: Ipv4Addr) -> bool {
        let peer_bits = u32::from(peer_ip);
        let mask_bits = u32::from(self.netmask);
        let net_bits = u32::from(self.network);
        (peer_bits & mask_bits) == net_bits
    }
}

/// Point-in-time snapshot of active physical NICs and multi-subnet bridge eligibility.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NicSnapshot {
    pub nics: Vec<PhysicalNic>,
    /// `true` when `nics` cover at least 2 distinct IPv4 subnets.
    pub is_bridge: bool,
}

impl NicSnapshot {
    /// Counts distinct `(network, netmask)` subnets represented in this snapshot.
    pub fn distinct_subnet_count(&self) -> usize {
        let unique: HashSet<(Ipv4Addr, Ipv4Addr)> =
            self.nics.iter().map(PhysicalNic::subnet_key).collect();
        unique.len()
    }

    /// Matches a peer's source IPv4 address against active local interfaces by subnet mask,
    /// preferring the longest matching prefix when multiple interfaces overlap.
    pub fn match_peer_nic(&self, peer_ip: Ipv4Addr) -> Option<&PhysicalNic> {
        self.nics
            .iter()
            .filter(|nic| nic.contains_ip(peer_ip))
            .max_by_key(|nic| nic.prefix_len)
    }
}

/// Returns `true` if `name` matches a known virtual / VPN / container / tunnel adapter signature.
pub fn is_virtual_nic_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }

    if DEFAULT_VIRTUAL_SUBSTRINGS
        .iter()
        .any(|kw| lower.contains(kw))
    {
        return true;
    }

    if DEFAULT_VIRTUAL_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    {
        return true;
    }

    // Exact or numbered tunnel adapter names (`lo`, `lo0`, `meta`, `tun0`, `tap0`, `wg0`).
    if lower == "lo" || lower == "meta" {
        return true;
    }
    if is_numbered_prefix(&lower, "lo")
        || is_numbered_prefix(&lower, "tun")
        || is_numbered_prefix(&lower, "tap")
        || is_numbered_prefix(&lower, "wg")
        || is_numbered_prefix(&lower, "ap")
        || is_numbered_prefix(&lower, "ppp")
        || is_numbered_prefix(&lower, "sit")
    {
        return true;
    }

    // Word-level match for "meta" (e.g., "Clash Meta", "Meta TUN") without falsely matching
    // unrelated substrings inside hardware vendor names.
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|token| token == "meta")
}

fn is_numbered_prefix(lower: &str, prefix: &str) -> bool {
    lower
        .strip_prefix(prefix)
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

fn matches_any_keyword(name_lower: &str, keywords: &[String]) -> bool {
    keywords.iter().any(|kw| {
        let trimmed = kw.trim();
        !trimmed.is_empty() && name_lower.contains(&trimmed.to_ascii_lowercase())
    })
}

fn is_valid_prefix_netmask(netmask: Ipv4Addr) -> bool {
    let bits = u32::from(netmask);
    if bits == 0 {
        return false;
    }
    // Valid CIDR netmask has contiguous leading 1-bits followed by 0-bits.
    let inv = !bits;
    (inv & inv.wrapping_add(1)) == 0
}

/// Applies the frozen physical NIC filtering rules to `raw` interfaces and calculates `is_bridge`.
pub fn filter_interfaces(raw: &[RawIpv4Interface], cfg: &NicFilterConfig) -> NicSnapshot {
    let mut nics = Vec::new();
    let mut seen_ips = HashSet::new();

    for iface in raw {
        let ip = iface.ip;

        // Always reject unspecified, link-local (169.254.0.0/16), multicast, and limited broadcast.
        if ip.is_unspecified() || ip.is_link_local() || ip.is_multicast() || ip.is_broadcast() {
            continue;
        }
        if ip.is_loopback() && !cfg.allow_loopback {
            continue;
        }
        if !is_valid_prefix_netmask(iface.netmask) {
            continue;
        }

        let name_lower = iface.name.to_ascii_lowercase();
        let explicitly_allowed = matches_any_keyword(&name_lower, &cfg.allow_nic_keywords);
        let explicitly_ignored = matches_any_keyword(&name_lower, &cfg.ignored_nic_keywords);

        // Whitelist overrides built-in virtual filters; explicit blacklist always excludes unless
        // also explicitly whitelisted (whitelist takes highest precedence for operator overrides).
        if !explicitly_allowed {
            if explicitly_ignored {
                continue;
            }
            // Skip built-in virtual name filter for loopback ONLY when `allow_loopback` is enabled
            // and this interface is actually a loopback address.
            let skip_virtual_check = cfg.allow_loopback && ip.is_loopback();
            if !skip_virtual_check && is_virtual_nic_name(&iface.name) {
                continue;
            }
        }

        if !seen_ips.insert(ip) {
            continue;
        }

        let ip_bits = u32::from(ip);
        let mask_bits = u32::from(iface.netmask);
        let net_bits = ip_bits & mask_bits;
        let network = Ipv4Addr::from(net_bits);
        let computed_broadcast = Ipv4Addr::from(net_bits | !mask_bits);
        let broadcast = iface
            .broadcast
            .filter(|b| !b.is_unspecified())
            .unwrap_or(computed_broadcast);
        let prefix_len = mask_bits.count_ones() as u8;

        nics.push(PhysicalNic {
            name: iface.name.clone(),
            ip,
            netmask: iface.netmask,
            network,
            broadcast,
            prefix_len,
        });
    }

    let unique_subnets: HashSet<(Ipv4Addr, Ipv4Addr)> =
        nics.iter().map(PhysicalNic::subnet_key).collect();
    let is_bridge = unique_subnets.len() >= 2;

    NicSnapshot { nics, is_bridge }
}

/// Enumerates active local IPv4 interfaces from the operating system and applies `cfg`.
pub fn enumerate_physical_nics(cfg: &NicFilterConfig) -> Result<NicSnapshot, NetError> {
    let raw_addrs = if_addrs::get_if_addrs()?;
    let mut raw_v4 = Vec::new();

    for iface in raw_addrs {
        if let IpAddr::V4(ip) = iface.ip() {
            let (netmask, broadcast) = match iface.addr {
                if_addrs::IfAddr::V4(v4) => (v4.netmask, v4.broadcast),
                if_addrs::IfAddr::V6(_) => continue,
            };
            raw_v4.push(RawIpv4Interface {
                name: iface.name,
                ip,
                netmask,
                broadcast,
            });
        }
    }

    Ok(filter_interfaces(&raw_v4, cfg))
}

/// Applies externally injected fallback interfaces (e.g., from Android `ConnectivityManager`) ONLY
/// when `system_snap` yielded zero active physical NICs.
pub fn resolve_nic_snapshot_with_fallback(
    system_snap: NicSnapshot,
    fallback_raw: &[RawIpv4Interface],
    cfg: &NicFilterConfig,
) -> NicSnapshot {
    if !system_snap.nics.is_empty() || fallback_raw.is_empty() {
        return system_snap;
    }
    let fallback_snap = filter_interfaces(fallback_raw, cfg);
    if fallback_snap.nics.is_empty() {
        system_snap
    } else {
        fallback_snap
    }
}

/// Enumerates active physical IPv4 interfaces from the OS and falls back to `fallback_raw` when
/// the OS returns an empty list (or restricts `getifaddrs()`, as on some Android 11+ OEM ROMs).
pub fn enumerate_physical_nics_with_fallback(
    cfg: &NicFilterConfig,
    fallback_raw: &[RawIpv4Interface],
) -> Result<NicSnapshot, NetError> {
    match enumerate_physical_nics(cfg) {
        Ok(snap) => Ok(resolve_nic_snapshot_with_fallback(snap, fallback_raw, cfg)),
        Err(err) => {
            if !fallback_raw.is_empty() {
                let fallback_snap = filter_interfaces(fallback_raw, cfg);
                if !fallback_snap.nics.is_empty() {
                    return Ok(fallback_snap);
                }
            }
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(name: &str, ip: [u8; 4], mask: [u8; 4]) -> RawIpv4Interface {
        RawIpv4Interface {
            name: name.to_string(),
            ip: Ipv4Addr::from(ip),
            netmask: Ipv4Addr::from(mask),
            broadcast: None,
        }
    }

    #[test]
    fn filters_loopback_link_local_and_virtual_adapters() {
        let interfaces = vec![
            raw(
                "Loopback Pseudo-Interface 1",
                [127, 0, 0, 1],
                [255, 0, 0, 0],
            ),
            raw("Ethernet", [169, 254, 12, 34], [255, 255, 0, 0]),
            raw("vEthernet (WSL)", [172, 22, 16, 1], [255, 255, 240, 0]),
            raw("DockerDesktopNAT", [172, 17, 0, 1], [255, 255, 0, 0]),
            raw(
                "VMware Network Adapter VMnet8",
                [192, 168, 126, 1],
                [255, 255, 255, 0],
            ),
            raw(
                "VirtualBox Host-Only Network",
                [192, 168, 56, 1],
                [255, 255, 255, 0],
            ),
            raw("Tailscale", [100, 64, 1, 2], [255, 192, 0, 0]),
            raw("Clash", [198, 18, 0, 1], [255, 255, 0, 0]),
            raw("Meta", [198, 18, 0, 2], [255, 255, 0, 0]),
            raw("ZeroTier One [abc]", [10, 147, 17, 5], [255, 255, 255, 0]),
            raw("WireGuard Tunnel", [10, 8, 0, 2], [255, 255, 255, 0]),
            raw("Radmin VPN", [26, 1, 2, 3], [255, 0, 0, 0]),
            raw("Hamachi", [25, 1, 2, 3], [255, 0, 0, 0]),
            raw("utun3", [10, 0, 0, 2], [255, 255, 255, 0]),
            raw("Realtek PCIe GbE", [192, 168, 1, 42], [255, 255, 255, 0]),
        ];

        let snap = filter_interfaces(&interfaces, &NicFilterConfig::default());
        assert_eq!(snap.nics.len(), 1);
        assert_eq!(snap.nics[0].name, "Realtek PCIe GbE");
        assert_eq!(snap.nics[0].network, Ipv4Addr::new(192, 168, 1, 0));
        assert_eq!(snap.nics[0].broadcast, Ipv4Addr::new(192, 168, 1, 255));
        assert_eq!(snap.nics[0].prefix_len, 24);
        assert!(!snap.is_bridge);
    }

    #[test]
    fn detects_dual_subnet_bridge_and_matches_peer_subnets() {
        let interfaces = vec![
            raw("Ethernet", [192, 168, 1, 10], [255, 255, 255, 0]),
            raw("Wi-Fi", [10, 10, 0, 25], [255, 255, 255, 0]),
        ];

        let snap = filter_interfaces(&interfaces, &NicFilterConfig::default());
        assert_eq!(snap.nics.len(), 2);
        assert!(snap.is_bridge);
        assert_eq!(snap.distinct_subnet_count(), 2);

        let wired_peer = snap.match_peer_nic(Ipv4Addr::new(192, 168, 1, 99)).unwrap();
        assert_eq!(wired_peer.name, "Ethernet");

        let wifi_peer = snap.match_peer_nic(Ipv4Addr::new(10, 10, 0, 88)).unwrap();
        assert_eq!(wifi_peer.name, "Wi-Fi");

        assert!(snap.match_peer_nic(Ipv4Addr::new(172, 16, 9, 1)).is_none());
    }

    #[test]
    fn two_ips_in_same_subnet_do_not_trigger_bridge() {
        let interfaces = vec![
            raw("eth0", [192, 168, 1, 10], [255, 255, 255, 0]),
            raw("eth1", [192, 168, 1, 11], [255, 255, 255, 0]),
        ];
        let snap = filter_interfaces(&interfaces, &NicFilterConfig::default());
        assert_eq!(snap.nics.len(), 2);
        assert_eq!(snap.distinct_subnet_count(), 1);
        assert!(!snap.is_bridge);
    }

    #[test]
    fn supports_allow_and_ignore_keyword_overrides() {
        let interfaces = vec![
            raw("Tailscale", [100, 64, 1, 2], [255, 192, 0, 0]),
            raw("Intel Wi-Fi", [10, 10, 0, 5], [255, 255, 255, 0]),
            raw("USB-LAN", [192, 168, 50, 2], [255, 255, 255, 0]),
        ];
        let cfg = NicFilterConfig {
            allow_nic_keywords: vec!["tailscale".to_string()],
            ignored_nic_keywords: vec!["usb-lan".to_string()],
            allow_loopback: false,
        };
        let snap = filter_interfaces(&interfaces, &cfg);
        let names: Vec<&str> = snap.nics.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, vec!["Tailscale", "Intel Wi-Fi"]);
        assert!(snap.is_bridge);
    }

    #[test]
    fn filters_android_cellular_tunnel_hotspot_and_preserves_wlan() {
        let interfaces = vec![
            raw("rmnet_data0", [10, 88, 12, 34], [255, 255, 255, 0]),
            raw("ccmni1", [10, 89, 1, 2], [255, 255, 255, 0]),
            raw("pdp0", [10, 90, 1, 2], [255, 255, 255, 0]),
            raw("seth_lte0", [10, 91, 1, 2], [255, 255, 255, 0]),
            raw("dummy0", [10, 92, 1, 2], [255, 255, 255, 0]),
            raw("p2p-wlan0-0", [192, 168, 49, 1], [255, 255, 255, 0]),
            raw("swlan0", [192, 168, 43, 1], [255, 255, 255, 0]),
            raw("ap0", [192, 168, 44, 1], [255, 255, 255, 0]),
            raw("tun0", [10, 200, 0, 2], [255, 255, 255, 0]),
            raw("tunl0", [10, 201, 0, 2], [255, 255, 255, 0]),
            raw("tun_custom", [10, 202, 0, 2], [255, 255, 255, 0]),
            // Must NOT falsely match `tun` inside an unrelated interface name.
            raw("eth_fortune0", [192, 168, 10, 5], [255, 255, 255, 0]),
            raw("wlan0", [192, 168, 1, 88], [255, 255, 255, 0]),
        ];

        let snap = filter_interfaces(&interfaces, &NicFilterConfig::default());
        let names: Vec<&str> = snap.nics.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, vec!["eth_fortune0", "wlan0"]);
        assert!(snap.is_bridge);
    }

    #[test]
    fn fallback_nic_injection_used_only_when_system_list_is_empty() {
        let cfg = NicFilterConfig::default();
        let fallback = vec![raw("wlan0", [192, 168, 1, 66], [255, 255, 255, 0])];

        // Empty system snapshot -> uses injected Wi-Fi hint.
        let empty = NicSnapshot {
            nics: Vec::new(),
            is_bridge: false,
        };
        let resolved = resolve_nic_snapshot_with_fallback(empty, &fallback, &cfg);
        assert_eq!(resolved.nics.len(), 1);
        assert_eq!(resolved.nics[0].name, "wlan0");
        assert_eq!(resolved.nics[0].ip, Ipv4Addr::new(192, 168, 1, 66));

        // Non-empty system snapshot -> keeps OS result and ignores fallback.
        let system = filter_interfaces(&[raw("wlan1", [10, 10, 0, 20], [255, 255, 255, 0])], &cfg);
        let kept = resolve_nic_snapshot_with_fallback(system, &fallback, &cfg);
        assert_eq!(kept.nics.len(), 1);
        assert_eq!(kept.nics[0].name, "wlan1");
        assert_eq!(kept.nics[0].ip, Ipv4Addr::new(10, 10, 0, 20));
    }

    #[test]
    fn fallback_nic_injection_still_filters_virtual_and_invalid_entries() {
        let cfg = NicFilterConfig::default();
        let empty = NicSnapshot {
            nics: Vec::new(),
            is_bridge: false,
        };
        let bad_fallback = vec![
            raw("rmnet_data0", [10, 88, 1, 2], [255, 255, 255, 0]),
            raw("tun0", [10, 200, 0, 2], [255, 255, 255, 0]),
            raw("wlan0", [169, 254, 1, 2], [255, 255, 0, 0]),
        ];
        let resolved = resolve_nic_snapshot_with_fallback(empty, &bad_fallback, &cfg);
        assert!(resolved.nics.is_empty());
        assert!(!resolved.is_bridge);
    }

    #[test]
    fn filters_extended_android_cellular_vpn_hotspot_and_preserves_lan() {
        let interfaces = vec![
            raw("wwan0", [10, 100, 1, 2], [255, 255, 255, 0]),
            raw("softap0", [192, 168, 43, 1], [255, 255, 255, 0]),
            raw("ap1", [192, 168, 45, 1], [255, 255, 255, 0]),
            raw("clat4", [192, 0, 0, 4], [255, 255, 255, 248]),
            raw("v4-rmnet_data0", [192, 0, 0, 2], [255, 255, 255, 248]),
            raw("epdg0", [10, 101, 1, 2], [255, 255, 255, 0]),
            raw("ppp0", [10, 102, 1, 2], [255, 255, 255, 255]),
            raw("ipsec0", [10, 103, 1, 2], [255, 255, 255, 0]),
            raw("sit0", [10, 104, 1, 2], [255, 255, 255, 0]),
            raw("ip6tnl0", [10, 105, 1, 2], [255, 255, 255, 0]),
            // Legal Wi-Fi and Ethernet adapters MUST remain allowed.
            raw("wlan0", [192, 168, 1, 10], [255, 255, 255, 0]),
            raw("wlan1", [192, 168, 2, 10], [255, 255, 255, 0]),
            raw("eth0", [10, 10, 0, 10], [255, 255, 255, 0]),
            raw("en0", [172, 16, 0, 10], [255, 255, 255, 0]),
        ];

        let snap = filter_interfaces(&interfaces, &NicFilterConfig::default());
        let names: Vec<&str> = snap.nics.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, vec!["wlan0", "wlan1", "eth0", "en0"]);
        assert!(snap.is_bridge);
    }
}
