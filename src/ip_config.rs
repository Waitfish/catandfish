use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    net::Ipv4Addr,
    os::windows::process::CommandExt,
    process::Command,
    thread,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::npcap::{Adapter, Npcap, system_directory};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Subnet {
    network: u32,
    prefix: u8,
}

impl Subnet {
    pub fn new(ip: Ipv4Addr, prefix: u8) -> Option<Self> {
        if !usable_ip(ip) || prefix == 0 || prefix > 32 {
            return None;
        }
        let mask = u32::MAX << (32 - prefix);
        Some(Self {
            network: u32::from(ip) & mask,
            prefix,
        })
    }

    pub fn parse(value: &str) -> Option<Self> {
        let (ip, prefix) = value.trim().split_once('/')?;
        Self::new(ip.trim().parse().ok()?, prefix.trim().parse().ok()?)
    }

    fn bounds(self) -> (u32, u32) {
        let last = self.network | u32::MAX.checked_shr(u32::from(self.prefix)).unwrap_or(0);
        if self.prefix < 31 {
            (self.network + 1, last - 1)
        } else {
            (self.network, last)
        }
    }

    pub fn contains(self, ip: Ipv4Addr) -> bool {
        let (first, last) = self.bounds();
        (first..=last).contains(&u32::from(ip))
    }

    pub fn address(self, ip: Ipv4Addr) -> Option<Address> {
        (usable_ip(ip) && self.contains(ip)).then_some(Address {
            ip,
            prefix: self.prefix,
        })
    }
}

impl std::fmt::Display for Subnet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", Ipv4Addr::from(self.network), self.prefix)
    }
}

pub fn usable_ip(ip: Ipv4Addr) -> bool {
    let first = ip.octets()[0];
    first != 0 && first != 127 && first < 224
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Address {
    pub ip: Ipv4Addr,
    pub prefix: u8,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CurrentAddress {
    pub ip: Ipv4Addr,
    pub prefix: u8,
    pub dhcp: bool,
    pub preferred: bool,
}

impl CurrentAddress {
    pub fn subnet(&self) -> Option<Subnet> {
        Subnet::new(self.ip, self.prefix)
    }

    pub fn lease(&self) -> bool {
        self.dhcp && self.preferred && !self.ip.is_link_local() && self.subnet().is_some()
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct AdapterConfig {
    pub name: String,
    mac: String,
    pub dhcp: bool,
    pub addresses: Vec<CurrentAddress>,
    other_addresses: Vec<Ipv4Addr>,
    pub gateways: Vec<Ipv4Addr>,
    pub dns: Vec<Ipv4Addr>,
}

impl AdapterConfig {
    fn mac(&self) -> io::Result<[u8; 6]> {
        self.mac
            .split(['-', ':'])
            .map(|part| u8::from_str_radix(part, 16))
            .collect::<Result<Vec<_>, _>>()
            .ok()
            .and_then(|octets| octets.try_into().ok())
            .filter(|mac: &[u8; 6]| *mac != [0; 6] && mac[0] & 1 == 0)
            .ok_or_else(|| io::Error::other("The adapter has no usable Ethernet MAC address."))
    }
}

pub fn adapter_guid(adapter: &Adapter) -> Option<Uuid> {
    let name = adapter.name().to_str().ok()?;
    let guid = name.rsplit_once('_')?.1;
    Uuid::parse_str(guid).ok()
}

fn windows_config(request: Value) -> io::Result<AdapterConfig> {
    let powershell = system_directory()?.join("WindowsPowerShell/v1.0/powershell.exe");
    let script: Vec<_> = include_str!("ip_config.ps1")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let result = Command::new(powershell)
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-EncodedCommand",
        ])
        .arg(STANDARD.encode(script))
        .env("CATANDFISH_IP_CONFIG_REQUEST", request.to_string())
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    if !result.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&result.stderr).trim().to_owned(),
        ));
    }
    serde_json::from_slice(&result.stdout).map_err(io::Error::other)
}

pub fn read(guid: Uuid, renew: bool) -> io::Result<AdapterConfig> {
    windows_config(json!({"action": "read", "guid": guid.to_string(), "renew": renew}))
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum SubnetSource {
    Dhcp,
    Adapter,
    Inferred,
    Manual,
}

pub fn subnets(
    config: &AdapterConfig,
    observed: &BTreeSet<Ipv4Addr>,
) -> BTreeMap<Subnet, SubnetSource> {
    let mut subnets = BTreeMap::new();
    for address in config.addresses.iter().filter(|address| address.lease()) {
        if let Some(subnet) = address.subnet() {
            subnets.insert(subnet, SubnetSource::Dhcp);
        }
    }
    for &ip in observed {
        let subnet = config
            .addresses
            .iter()
            .filter(|address| address.preferred)
            .filter_map(CurrentAddress::subnet)
            .filter(|subnet| subnet.contains(ip))
            .max_by_key(|subnet| subnet.prefix);
        if let Some(subnet) = subnet {
            subnets.entry(subnet).or_insert(SubnetSource::Adapter);
        } else if let Some(subnet) = Subnet::new(ip, if ip.is_link_local() { 16 } else { 24 }) {
            subnets.entry(subnet).or_insert(SubnetSource::Inferred);
        }
    }
    subnets
}

pub fn suggest(
    adapter: &Adapter,
    config: &AdapterConfig,
    subnets: &[Subnet],
    observed: &BTreeSet<Ipv4Addr>,
) -> io::Result<Vec<Option<Ipv4Addr>>> {
    let mut occupied = observed.clone();
    occupied.extend(config.other_addresses.iter().chain(&config.gateways));
    occupied.extend(config.addresses.iter().map(|address| address.ip));
    let mut used = BTreeSet::new();
    let mut result = vec![None; subnets.len()];
    let mut pending = Vec::new();
    for (index, &subnet) in subnets.iter().enumerate() {
        let existing = config
            .addresses
            .iter()
            .filter(|a| {
                a.preferred && a.subnet() == Some(subnet) && !config.other_addresses.contains(&a.ip)
            })
            .max_by_key(|a| a.lease());
        if let Some(address) = existing
            && used.insert(address.ip)
        {
            result[index] = Some(address.ip);
        } else {
            pending.push(index);
        }
    }
    for _ in 0..8 {
        let candidates: Vec<_> = pending
            .into_iter()
            .filter_map(|index| {
                candidate(subnets[index], &occupied, &mut used).map(|ip| (index, ip))
            })
            .collect();
        if candidates.is_empty() {
            break;
        }
        let addresses = candidates.iter().map(|&(_, ip)| ip).collect();
        let conflicts = probe(adapter, config.mac()?, &addresses)?;
        pending = Vec::new();
        for (index, ip) in candidates {
            if conflicts.contains(&ip) {
                occupied.insert(ip);
                pending.push(index);
            } else {
                result[index] = Some(ip);
            }
        }
    }
    Ok(result)
}

fn candidate(
    subnet: Subnet,
    occupied: &BTreeSet<Ipv4Addr>,
    used: &mut BTreeSet<Ipv4Addr>,
) -> Option<Ipv4Addr> {
    let (first, last) = subnet.bounds();
    let unicast_ranges = [(0x8000_0000, 0xdfff_ffff), (0x0100_0000, 0x7eff_ffff)];
    for (min, max) in unicast_ranges {
        let (first, last) = (first.max(min), last.min(max));
        if first > last {
            continue;
        }
        let start = first + (Uuid::new_v4().as_u128() as u32) % (last - first + 1);
        let candidates = (start..=last).chain(first..start).map(Ipv4Addr::from);
        if let Some(ip) = candidates
            .into_iter()
            .find(|ip| !occupied.contains(ip) && used.insert(*ip))
        {
            return Some(ip);
        }
    }
    None
}

pub struct Plan {
    pub addresses: Vec<Address>,
    pub gateway: Option<Ipv4Addr>,
    pub dns: Option<Vec<Ipv4Addr>>,
}

pub fn apply(
    adapter: &Adapter,
    guid: Uuid,
    plan: Plan,
    expected_dhcp: bool,
) -> io::Result<AdapterConfig> {
    if !crate::preferences::is_elevated() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Run 小猫和鱼 as administrator to change IPv4 settings.",
        ));
    }
    let config = read(guid, false)?;
    if config.dhcp != expected_dhcp {
        return Err(io::Error::other(
            "The IPv4 mode changed. Reopen the drawer and review the settings.",
        ));
    }
    let addresses: BTreeSet<_> = plan.addresses.iter().map(|address| address.ip).collect();
    let conflicts: Vec<_> = config
        .other_addresses
        .iter()
        .filter(|ip| addresses.contains(ip))
        .copied()
        .collect();
    if !conflicts.is_empty() {
        return Err(conflict(&conflicts));
    }
    if !addresses.is_empty() {
        let conflicts: Vec<_> = probe(adapter, config.mac()?, &addresses)?
            .into_iter()
            .collect();
        if !conflicts.is_empty() {
            return Err(conflict(&conflicts));
        }
    }
    windows_config(json!({
        "action": "apply", "guid": guid.to_string(), "expected_dhcp": expected_dhcp,
        "addresses": plan.addresses, "gateway": plan.gateway, "dns": plan.dns,
    }))
}

fn conflict(conflicts: &[Ipv4Addr]) -> io::Error {
    io::Error::new(
        io::ErrorKind::AddrInUse,
        conflicts
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", "),
    )
}

fn arp_probe(mac: [u8; 6], ip: Ipv4Addr) -> [u8; 60] {
    let mut packet = [0; 60];
    packet[..6].fill(255);
    packet[6..12].copy_from_slice(&mac);
    packet[12..22].copy_from_slice(&[8, 6, 0, 1, 8, 0, 6, 4, 0, 1]);
    packet[22..28].copy_from_slice(&mac);
    packet[38..42].copy_from_slice(&ip.octets());
    packet
}

fn arp_claim(frame: &[u8], mac: [u8; 6]) -> Option<Ipv4Addr> {
    if frame.len() < 42
        || frame[6..12] == mac
        || frame[6..12] != frame[22..28]
        || frame[12..20] != [8, 6, 0, 1, 8, 0, 6, 4]
        || !matches!(frame[20..22], [0, 1] | [0, 2])
    {
        return None;
    }
    let sender = Ipv4Addr::from(<[u8; 4]>::try_from(&frame[28..32]).ok()?);
    if sender.is_unspecified() && frame[21] == 1 {
        return Some(Ipv4Addr::from(<[u8; 4]>::try_from(&frame[38..42]).ok()?));
    }
    Some(sender)
}

fn probe(
    adapter: &Adapter,
    mac: [u8; 6],
    addresses: &BTreeSet<Ipv4Addr>,
) -> io::Result<BTreeSet<Ipv4Addr>> {
    let npcap = Npcap::load()?.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Npcap"))?;
    let mut capture = npcap.open(adapter)?;
    let mut conflicts = BTreeSet::new();
    for wait in [1, 1, 2] {
        for &ip in addresses.difference(&conflicts) {
            capture.send(&arp_probe(mac, ip))?;
        }
        let until = Instant::now() + Duration::from_secs(wait);
        while Instant::now() < until && conflicts.len() < addresses.len() {
            for _ in 0..256 {
                let Some(frame) = capture.next()? else { break };
                if let Some(ip) = arp_claim(frame, mac)
                    && addresses.contains(&ip)
                {
                    conflicts.insert(ip);
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
    Ok(conflicts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_lease_prefix_and_infers_other_observed_subnets() {
        let config: AdapterConfig = serde_json::from_value(json!({
            "name": "Ethernet", "mac": "02-11-22-33-44-55", "dhcp": true,
            "addresses": [{ "ip": "192.168.16.20", "prefix": 20, "dhcp": true, "preferred": true }],
            "other_addresses": [], "gateways": ["192.168.16.1"], "dns": [],
        }))
        .unwrap();
        let observed = [
            Ipv4Addr::new(192, 168, 30, 1),
            Ipv4Addr::new(192, 168, 50, 2),
        ]
        .into();
        let plans = subnets(&config, &observed);
        assert_eq!(plans.len(), 2);
        assert!(plans[&Subnet::parse("192.168.16.0/20").unwrap()] == SubnetSource::Dhcp);
        assert!(plans[&Subnet::parse("192.168.50.0/24").unwrap()] == SubnetSource::Inferred);
    }

    #[test]
    fn skips_in_use_addresses_and_subnet_boundaries() {
        let subnet = Subnet::parse("192.168.31.2/29").unwrap();
        let occupied = [1, 2, 3, 4, 6]
            .map(|n| Ipv4Addr::new(192, 168, 31, n))
            .into();
        let mut used = BTreeSet::new();
        assert_eq!(
            candidate(subnet, &occupied, &mut used),
            Some(Ipv4Addr::new(192, 168, 31, 5))
        );
        assert_eq!(candidate(subnet, &occupied, &mut used), None);
        assert!(
            Subnet::parse("192.168.31.32/32")
                .unwrap()
                .contains(Ipv4Addr::new(192, 168, 31, 32))
        );
    }

    #[test]
    fn detects_an_arp_claim_and_another_hosts_probe() {
        let our_mac = [0x02, 1, 2, 3, 4, 5];
        let peer_mac = [0x02, 6, 7, 8, 9, 10];
        let ip = Ipv4Addr::new(192, 168, 31, 40);
        let own = arp_probe(our_mac, ip);
        assert_eq!(&own[28..32], &[0; 4]);
        assert_eq!(arp_claim(&own, our_mac), None);
        let mut peer = arp_probe(peer_mac, ip);
        assert_eq!(arp_claim(&peer, our_mac), Some(ip));
        peer[21] = 2;
        peer[28..32].copy_from_slice(&ip.octets());
        assert_eq!(arp_claim(&peer, our_mac), Some(ip));
        assert_eq!(arp_claim(&peer[..40], our_mac), None);
    }
}
