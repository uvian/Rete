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
];

/// Virtual interface prefixes that should match at interface-name start (e.g. `br-1234`, `cni0`).
const DEFAULT_VIRTUAL_PREFIXES: &[&str] = &["br-", "cni"];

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
}
