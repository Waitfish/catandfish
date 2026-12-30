use std::{
    collections::BTreeSet,
    io,
    net::Ipv4Addr,
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed},
        mpsc::{self, Receiver},
    },
    thread,
};

use windows_sys::Win32::{
    Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA},
    NetworkManagement::{
        IpHelper::{
            GetAdaptersAddresses, GetIpNetEntry2, IP_ADAPTER_ADDRESSES_LH, MIB_IPNET_ROW2,
            ResolveIpNetEntry2,
        },
        Ndis::IfOperStatusUp,
    },
    Networking::WinSock::{
        AF_INET, IN_ADDR, IN_ADDR_0, IpDadStatePreferred, NlnsPermanent, SOCKADDR_IN, SOCKADDR_INET,
    },
};

use crate::preferences::Locale;

#[derive(Clone)]
pub struct Interface {
    pub name: String,
    pub address: Ipv4Addr,
    pub prefix: u8,
    index: u32,
    mac: Option<[u8; 6]>,
}

impl Interface {
    pub fn key(&self) -> (u32, Ipv4Addr) {
        (self.index, self.address)
    }
}

pub fn interfaces() -> io::Result<Vec<Interface>> {
    let mut size = 15_360;
    for _ in 0..3 {
        // The API populates aligned structs and pointers into this buffer.
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        let mut adapter: *const IP_ADAPTER_ADDRESSES_LH = buffer.as_ptr().cast();
        let status = unsafe {
            GetAdaptersAddresses(
                AF_INET.into(),
                0,
                ptr::null(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        match status {
            ERROR_BUFFER_OVERFLOW => continue,
            ERROR_NO_DATA => return Ok(Vec::new()),
            0 => {}
            error => return Err(io::Error::from_raw_os_error(error as i32)),
        }
        let mut result = Vec::new();
        while let Some(entry) = unsafe { adapter.as_ref() } {
            adapter = entry.Next;
            if entry.OperStatus != IfOperStatusUp || entry.IfType == 24 {
                continue;
            }
            let index = unsafe { entry.Anonymous1.Anonymous.IfIndex };
            let name = if entry.FriendlyName.is_null() {
                format!("网卡 {index}")
            } else {
                let len = (0..)
                    .take_while(|&i| unsafe { *entry.FriendlyName.add(i) != 0 })
                    .count();
                String::from_utf16_lossy(unsafe {
                    std::slice::from_raw_parts(entry.FriendlyName, len)
                })
            };
            let mut unicast = entry.FirstUnicastAddress;
            while let Some(row) = unsafe { unicast.as_ref() } {
                unicast = row.Next;
                if row.DadState != IpDadStatePreferred || row.OnLinkPrefixLength > 32 {
                    continue;
                }
                let Some(socket) = (unsafe { row.Address.lpSockaddr.as_ref() }) else {
                    continue;
                };
                if socket.sa_family != AF_INET
                    || row.Address.iSockaddrLength < size_of::<SOCKADDR_IN>() as i32
                {
                    continue;
                }
                let socket = unsafe { &*row.Address.lpSockaddr.cast::<SOCKADDR_IN>() };
                let address = Ipv4Addr::from(unsafe { socket.sin_addr.S_un.S_addr }.to_ne_bytes());
                result.push(Interface {
                    name: name.clone(),
                    address,
                    prefix: row.OnLinkPrefixLength,
                    index,
                    mac: (entry.PhysicalAddressLength == 6)
                        .then(|| entry.PhysicalAddress[..6].try_into().unwrap()),
                });
            }
        }
        result.sort_by_key(|entry| (entry.index, entry.address));
        return Ok(result);
    }
    Err(io::Error::other("网卡列表正在变化，请刷新后重试"))
}

fn range(address: Ipv4Addr, prefix: u8) -> (u32, u32) {
    let mask = u32::MAX.checked_shl(u32::from(32 - prefix)).unwrap_or(0);
    let first = u32::from(address) & mask;
    (first, first | !mask)
}

const MAX_SCAN_ADDRESSES: u32 = 65_536;

#[derive(Debug, Eq, PartialEq)]
pub enum TargetError {
    InvalidRange,
    ReversedRange,
    TooManyAddresses,
    OutsideSubnet,
    NoHosts,
}

impl TargetError {
    pub fn message(&self, locale: Locale) -> &'static str {
        match self {
            Self::InvalidRange => locale.text(
                "请输入前缀长度（24）、IPv4 CIDR（192.168.31.99/28）或地址段（192.168.31.2~192.168.31.22）。",
                "Enter a prefix length (24), IPv4 CIDR (192.168.31.99/28), or address range (192.168.31.2~192.168.31.22).",
            ),
            Self::ReversedRange => locale.text(
                "起始地址必须小于或等于结束地址。",
                "The first address must be less than or equal to the last address.",
            ),
            Self::TooManyAddresses => locale.text(
                "每个扫描范围最多包含 65,536 个地址，请选择更小的子网或范围。",
                "Each scan range can contain up to 65,536 addresses. Choose a smaller subnet or range.",
            ),
            Self::OutsideSubnet => locale.text(
                "扫描范围必须位于所选网卡的 IPv4 子网内。",
                "The scan range must be within the selected adapter's IPv4 subnet.",
            ),
            Self::NoHosts => locale.text(
                "扫描范围不包含可用的主机地址。",
                "The scan range contains no usable host addresses.",
            ),
        }
    }
}

pub fn targets(interface: &Interface, input: &str) -> Result<(u32, u32), TargetError> {
    let parse_ip = |ip: &str| {
        ip.trim()
            .parse::<Ipv4Addr>()
            .map_err(|_| TargetError::InvalidRange)
    };
    let input = input.trim();
    let (network, broadcast) = range(interface.address, interface.prefix);
    let (mut first, mut last) = if input.is_empty() {
        (network, broadcast)
    } else if let Some((first, last)) = input.split_once('~') {
        (u32::from(parse_ip(first)?), u32::from(parse_ip(last)?))
    } else {
        let (address, prefix) = match input.split_once('/') {
            Some((address, prefix)) => (parse_ip(address)?, prefix),
            None => (interface.address, input),
        };
        let prefix = prefix
            .trim()
            .parse::<u8>()
            .ok()
            .filter(|&prefix| prefix <= 32)
            .ok_or(TargetError::InvalidRange)?;
        range(address, prefix)
    };
    if first > last {
        return Err(TargetError::ReversedRange);
    }
    if first < network || last > broadcast {
        return Err(TargetError::OutsideSubnet);
    }
    if interface.prefix < 31 {
        first = first.max(network + 1);
        last = last.min(broadcast - 1);
    }
    if first > last {
        return Err(TargetError::NoHosts);
    }
    if last - first >= MAX_SCAN_ADDRESSES {
        return Err(TargetError::TooManyAddresses);
    }
    Ok((first, last))
}

pub struct ScanTarget {
    interface: Interface,
    pub first: u32,
    pub last: u32,
    local_addresses: BTreeSet<Ipv4Addr>,
}

pub fn scan_targets(
    interfaces: &[&Interface],
    input: &str,
) -> Result<Vec<ScanTarget>, TargetError> {
    let input = if interfaces.len() > 1 { "" } else { input };
    let mut plan: Vec<ScanTarget> = Vec::new();
    for &interface in interfaces {
        let (first, last) = targets(interface, input)?;
        if let Some(target) = plan.iter_mut().find(|target| {
            target.interface.index == interface.index
                && (target.first, target.last) == (first, last)
        }) {
            target.local_addresses.insert(interface.address);
        } else {
            plan.push(ScanTarget {
                interface: interface.clone(),
                first,
                last,
                local_addresses: [interface.address].into(),
            });
        }
    }
    Ok(plan)
}

pub struct Device {
    pub address: Ipv4Addr,
    pub mac: Option<[u8; 6]>,
    pub local: bool,
    pub arp: bool,
    pub onvif: bool,
    pub ssdp: bool,
    pub mdns: bool,
    pub onvif_vendor: Option<String>,
    pub ssdp_vendor: Option<String>,
    pub mdns_vendor: Option<String>,
    pub onvif_name: Option<String>,
    pub ssdp_name: Option<String>,
    pub mdns_name: Option<String>,
    pub onvif_kind: Option<DeviceKind>,
    pub ssdp_kind: Option<DeviceKind>,
    pub mdns_kind: Option<DeviceKind>,
    pub onvif_hostname: Option<String>,
    pub mdns_hostname: Option<String>,
    pub nbns_hostname: Option<String>,
    pub open_ports: BTreeSet<u16>,
}

#[derive(Clone, Copy)]
pub enum Field {
    Vendor,
    Kind,
    Name,
    Hostname,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum DeviceKind {
    Onvif,
    Media,
    Router,
    Printer,
    Video,
    Camera,
}

impl DeviceKind {
    pub fn label(self, locale: Locale) -> &'static str {
        match self {
            Self::Onvif => locale.text("ONVIF 设备", "ONVIF device"),
            Self::Media => locale.text("媒体设备", "Media device"),
            Self::Router => locale.text("路由器", "Router"),
            Self::Printer => locale.text("打印机", "Printer"),
            Self::Video => locale.text("视频设备", "Video device"),
            Self::Camera => locale.text("摄像机", "Camera"),
        }
    }
}

impl Device {
    pub fn new(address: Ipv4Addr) -> Self {
        Self {
            address,
            mac: None,
            local: false,
            arp: false,
            onvif: false,
            ssdp: false,
            mdns: false,
            onvif_vendor: None,
            ssdp_vendor: None,
            mdns_vendor: None,
            onvif_name: None,
            ssdp_name: None,
            mdns_name: None,
            onvif_kind: None,
            ssdp_kind: None,
            mdns_kind: None,
            onvif_hostname: None,
            mdns_hostname: None,
            nbns_hostname: None,
            open_ports: BTreeSet::new(),
        }
    }

    pub fn merge(&mut self, update: Self) {
        self.mac = update.mac.or(self.mac);
        self.local |= update.local;
        self.arp |= update.arp;
        self.onvif |= update.onvif;
        self.ssdp |= update.ssdp;
        self.mdns |= update.mdns;
        self.onvif_vendor = update.onvif_vendor.or(self.onvif_vendor.take());
        self.ssdp_vendor = update.ssdp_vendor.or(self.ssdp_vendor.take());
        self.mdns_vendor = update.mdns_vendor.or(self.mdns_vendor.take());
        self.onvif_name = update.onvif_name.or(self.onvif_name.take());
        self.ssdp_name = update.ssdp_name.or(self.ssdp_name.take());
        self.mdns_name = update.mdns_name.or(self.mdns_name.take());
        self.onvif_kind = self.onvif_kind.max(update.onvif_kind);
        self.ssdp_kind = self.ssdp_kind.max(update.ssdp_kind);
        self.mdns_kind = self.mdns_kind.max(update.mdns_kind);
        self.onvif_hostname = update.onvif_hostname.or(self.onvif_hostname.take());
        self.mdns_hostname = self.mdns_hostname.take().or(update.mdns_hostname);
        self.nbns_hostname = update.nbns_hostname.or(self.nbns_hostname.take());
        self.open_ports.extend(update.open_ports);
    }

    pub fn mac_text(&self) -> String {
        self.mac.map_or_else(
            || "—".into(),
            |mac| {
                mac.iter()
                    .map(|byte| format!("{byte:02X}"))
                    .collect::<Vec<_>>()
                    .join(":")
            },
        )
    }

    pub fn mac_vendor(&self) -> Option<&'static str> {
        self.mac.and_then(crate::oui::vendor)
    }

    pub fn fields(
        &self,
        field: Field,
        locale: Locale,
    ) -> impl Iterator<Item = (&'static str, &str)> {
        let none = ("", None);
        match field {
            Field::Vendor => [
                ("ONVIF", self.onvif_vendor.as_deref()),
                ("SSDP", self.ssdp_vendor.as_deref()),
                ("mDNS", self.mdns_vendor.as_deref()),
                (
                    locale.text("MAC 注册厂商", "MAC registrant"),
                    self.mac_vendor(),
                ),
            ],
            Field::Kind => [
                ("ONVIF", self.onvif_kind.map(|kind| kind.label(locale))),
                ("SSDP", self.ssdp_kind.map(|kind| kind.label(locale))),
                ("mDNS", self.mdns_kind.map(|kind| kind.label(locale))),
                none,
            ],
            Field::Name => [
                ("ONVIF", self.onvif_name.as_deref()),
                ("SSDP", self.ssdp_name.as_deref()),
                ("mDNS", self.mdns_name.as_deref()),
                none,
            ],
            Field::Hostname => [
                ("ONVIF", self.onvif_hostname.as_deref()),
                ("mDNS", self.mdns_hostname.as_deref()),
                ("NBNS", self.nbns_hostname.as_deref()),
                none,
            ],
        }
        .into_iter()
        .filter_map(|(source, value)| value.map(|value| (source, value)))
    }

    pub fn preferred(&self, field: Field, locale: Locale) -> Option<(&'static str, &str)> {
        self.fields(field, locale).next()
    }

    pub fn value(&self, field: Field, locale: Locale) -> Option<&str> {
        self.preferred(field, locale).map(|(_, value)| value)
    }

    pub fn ports_text(&self) -> String {
        self.open_ports
            .iter()
            .map(u16::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn source(&self, locale: Locale) -> String {
        [
            (self.local, locale.text("本机", "Local")),
            (self.arp, "ARP"),
            (self.onvif, "ONVIF"),
            (self.ssdp, "SSDP"),
            (self.mdns, "mDNS"),
            (self.nbns_hostname.is_some(), "NBNS"),
            (!self.open_ports.is_empty(), "TCP"),
        ]
        .into_iter()
        .filter_map(|(found, name)| found.then_some(name))
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

fn socket(address: Ipv4Addr) -> SOCKADDR_INET {
    SOCKADDR_INET {
        Ipv4: SOCKADDR_IN {
            sin_family: AF_INET,
            sin_addr: IN_ADDR {
                S_un: IN_ADDR_0 {
                    S_addr: u32::from_ne_bytes(address.octets()),
                },
            },
            ..Default::default()
        },
    }
}

fn discover(
    interface: &Interface,
    address: Ipv4Addr,
    local: &BTreeSet<Ipv4Addr>,
) -> Option<Device> {
    if local.contains(&address) {
        return Some(Device {
            mac: interface.mac,
            local: true,
            ..Device::new(address)
        });
    }
    let mut row = MIB_IPNET_ROW2 {
        Address: socket(address),
        InterfaceIndex: interface.index,
        ..Default::default()
    };
    // Resolving an existing entry can flush it. Keep configured static entries intact.
    let mut existing = row;
    if unsafe { GetIpNetEntry2(&mut existing) } == 0 && existing.State == NlnsPermanent {
        return None;
    }
    let status = unsafe { ResolveIpNetEntry2(&mut row, &socket(interface.address)) };
    if status != 0 || row.PhysicalAddressLength != 6 {
        return None;
    }
    let mac: [u8; 6] = row.PhysicalAddress[..6].try_into().unwrap();
    (mac != [0; 6] && mac[0] & 1 == 0).then_some(Device {
        mac: Some(mac),
        arp: true,
        ..Device::new(address)
    })
}

pub struct Scan {
    pub devices: Receiver<(u32, Device)>,
    pub completed: Arc<AtomicU64>,
    pub cancelled: Arc<AtomicBool>,
    pub protocol_failures: Arc<AtomicU32>,
    pub enriching: Arc<AtomicBool>,
    pub total: u64,
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.cancelled.store(true, Relaxed);
    }
}

pub fn scan(targets: Vec<ScanTarget>) -> io::Result<Scan> {
    let (sender, devices) = mpsc::channel();
    let total = targets
        .iter()
        .map(|target| u64::from(target.last - target.first + 1))
        .sum();
    let completed = Arc::new(AtomicU64::new(0));
    let cancelled = Arc::new(AtomicBool::new(false));
    let protocol_failures = Arc::new(AtomicU32::new(0));
    let enriching = Arc::new(AtomicBool::new(false));
    let progress = completed.clone();
    let stop = cancelled.clone();
    let failures = protocol_failures.clone();
    let enrichment_started = enriching.clone();
    thread::Builder::new()
        .name("lan-discovery".into())
        .spawn(move || {
            for target in targets {
                if stop.load(Relaxed) {
                    break;
                }
                let ScanTarget {
                    interface,
                    first,
                    last,
                    local_addresses,
                } = target;
                let total = last - first + 1;
                enrichment_started.store(false, Relaxed);
                let next = AtomicU32::new(0);
                let addresses = Mutex::new(BTreeSet::new());
                let publish = |device: Device| {
                    addresses.lock().unwrap().insert(device.address);
                    let _ = sender.send((interface.index, device));
                };
                thread::scope(|scope| {
                    for (index, probe) in PROBES.into_iter().enumerate() {
                        let stop = &stop;
                        let failures = &failures;
                        let publish = &publish;
                        let address = interface.address;
                        scope.spawn(move || {
                            if probe(address, first, last, stop, publish).is_err() {
                                failures.fetch_or(1 << index, Relaxed);
                            }
                        });
                    }
                    for _ in 0..total.min(32) {
                        scope.spawn(|| {
                            while !stop.load(Relaxed) {
                                let offset = next.fetch_add(1, Relaxed);
                                if offset >= total {
                                    break;
                                }
                                if let Some(device) = discover(
                                    &interface,
                                    Ipv4Addr::from(first + offset),
                                    &local_addresses,
                                ) {
                                    publish(device);
                                }
                                progress.fetch_add(1, Relaxed);
                            }
                        });
                    }
                });
                let addresses: Vec<_> = addresses.into_inner().unwrap().into_iter().collect();
                if !stop.load(Relaxed) && !addresses.is_empty() {
                    enrichment_started.store(true, Relaxed);
                    let publish = |device| {
                        let _ = sender.send((interface.index, device));
                    };
                    thread::scope(|scope| {
                        scope.spawn(|| {
                            if crate::nbns::discover(interface.address, &addresses, &stop, &publish)
                                .is_err()
                            {
                                failures.fetch_or(1 << PROBES.len(), Relaxed);
                            }
                        });
                        crate::tcp::discover(interface.address, &addresses, &stop, &publish);
                    });
                }
            }
        })?;
    Ok(Scan {
        devices,
        completed,
        cancelled,
        protocol_failures,
        enriching,
        total,
    })
}

type Probe = fn(Ipv4Addr, u32, u32, &AtomicBool, &(dyn Fn(Device) + Sync)) -> io::Result<()>;

pub const PROTOCOL_NAMES: [&str; 4] = ["ONVIF", "SSDP", "mDNS", "NBNS"];
const PROBES: [Probe; 3] = [
    crate::onvif::discover,
    crate::ssdp::discover,
    crate::mdns::discover,
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn interface(prefix: u8) -> Interface {
        Interface {
            name: "test".into(),
            address: Ipv4Addr::new(192, 168, 1, 20),
            prefix,
            index: 1,
            mac: None,
        }
    }

    #[test]
    fn merges_metadata_with_onvif_vendor_and_verified_hostname_priority() {
        let address = Ipv4Addr::new(192, 168, 31, 83);
        let mut device = Device::new(address);
        device.arp = true;
        device.mac = Some([0xe8, 0xa0, 0xed, 0xcc, 0xe9, 0x73]);
        let mut onvif = Device::new(address);
        onvif.onvif = true;
        onvif.onvif_vendor = Some("Hikvision".into());
        onvif.onvif_hostname = Some("Hikvision".into());
        device.merge(onvif);
        assert_eq!(
            device.value(Field::Hostname, crate::preferences::Locale::Chinese),
            Some("Hikvision")
        );

        let mut ssdp = Device::new(address);
        ssdp.ssdp = true;
        ssdp.ssdp_vendor = Some("Alternate vendor".into());
        ssdp.ssdp_name = Some("Front entrance".into());
        device.merge(ssdp);
        let mut mdns = Device::new(address);
        mdns.mdns = true;
        mdns.mdns_hostname = Some("entrance-83.local".into());
        device.merge(mdns);
        assert_eq!(
            device.preferred(Field::Vendor, crate::preferences::Locale::Chinese),
            Some(("ONVIF", "Hikvision"))
        );
        assert_eq!(
            device.mac_vendor(),
            Some("Hangzhou Hikvision Digital Technology Co.,Ltd.")
        );
        assert_eq!(
            device.value(Field::Hostname, crate::preferences::Locale::Chinese),
            Some("Hikvision")
        );
        assert_eq!(
            device.source(crate::preferences::Locale::Chinese),
            "ARP · ONVIF · SSDP · mDNS"
        );

        let mut nbns = Device::new(address);
        nbns.nbns_hostname = Some("ENTRANCE-PC".into());
        let mut onvif = Device::new(address);
        onvif.onvif_hostname = Some("camera-83".into());
        onvif.open_ports.extend([443, 554]);
        let mut tcp = Device::new(address);
        tcp.open_ports.extend([80, 443]);
        device.merge(nbns);
        device.merge(onvif);
        device.merge(tcp);
        assert_eq!(
            device.preferred(Field::Hostname, crate::preferences::Locale::Chinese),
            Some(("ONVIF", "camera-83"))
        );
        assert_eq!(
            device
                .fields(Field::Hostname, crate::preferences::Locale::Chinese)
                .collect::<Vec<_>>(),
            [
                ("ONVIF", "camera-83"),
                ("mDNS", "entrance-83.local"),
                ("NBNS", "ENTRANCE-PC")
            ]
        );
        assert_eq!(device.ports_text(), "80, 443, 554");
    }

    #[test]
    fn validates_subnet_boundaries_and_single_host_targets() {
        let entry = interface(24);
        let number = |last| u32::from(Ipv4Addr::new(192, 168, 1, last));
        assert_eq!(targets(&entry, ""), Ok((number(1), number(254))));
        assert_eq!(targets(&entry, " 24 "), targets(&entry, ""));
        assert_eq!(
            targets(&entry, "192.168.1.20/28"),
            Ok((number(16), number(31)))
        );
        assert_eq!(
            targets(&entry, "192.168.1.20/32"),
            Ok((number(20), number(20)))
        );
        assert!(targets(&entry, "192.168.1.255/32").is_err());
        assert!(targets(&entry, "192.168.2.0/24").is_err());
        assert!(targets(&entry, "192.168.1.20/33").is_err());
        assert_eq!(targets(&interface(31), ""), Ok((number(20), number(21))));
        assert_eq!(targets(&entry, "16"), Err(TargetError::OutsideSubnet));
    }

    #[test]
    fn accepts_inclusive_address_ranges_and_prefixes_up_to_a_16_bit_subnet() {
        let entry = interface(24);
        let number = |last| u32::from(Ipv4Addr::new(192, 168, 1, last));
        assert_eq!(
            targets(&entry, "192.168.1.2 ~ 192.168.1.22"),
            Ok((number(2), number(22)))
        );
        assert_eq!(
            targets(&entry, "192.168.1.0~192.168.1.255"),
            targets(&entry, "24")
        );
        assert_eq!(
            targets(&entry, "192.168.1.22~192.168.1.2"),
            Err(TargetError::ReversedRange)
        );
        assert_eq!(
            targets(&entry, "192.168.1.2~192.168.2.22"),
            Err(TargetError::OutsideSubnet)
        );
        for invalid in ["33", "192.168.1.2~", "192.168.1.2～192.168.1.22"] {
            assert_eq!(targets(&entry, invalid), Err(TargetError::InvalidRange));
        }

        let wide = interface(16);
        let start = u32::from(Ipv4Addr::new(192, 168, 0, 1));
        let end = u32::from(Ipv4Addr::new(192, 168, 255, 254));
        assert_eq!(targets(&wide, "16"), Ok((start, end)));
        assert_eq!(targets(&wide, ""), Ok((start, end)));
        assert_eq!(
            targets(&interface(15), "15"),
            Err(TargetError::TooManyAddresses)
        );
    }

    #[test]
    fn multiple_adapter_addresses_use_their_subnets_and_reuse_identical_targets() {
        let first = interface(24);
        let mut alias = first.clone();
        alias.address = Ipv4Addr::new(192, 168, 1, 21);
        let mut second_subnet = first.clone();
        second_subnet.address = Ipv4Addr::new(192, 168, 2, 20);
        let mut other_interface = first.clone();
        other_interface.index = 2;
        let selected = [&first, &alias, &second_subnet, &other_interface];
        let plan = scan_targets(&selected, "32").unwrap();
        assert_eq!(plan.len(), 3);
        assert_eq!((plan[0].first, plan[0].last), targets(&first, "").unwrap());
        assert_eq!(
            plan[0].local_addresses,
            [first.address, alias.address].into()
        );
        assert_eq!(
            (plan[1].first, plan[1].last),
            targets(&second_subnet, "").unwrap()
        );
        assert_eq!(plan[2].interface.index, other_interface.index);
        let plan = scan_targets(&[&first], "32").unwrap();
        assert_eq!(
            (plan[0].first, plan[0].last),
            targets(&first, "32").unwrap()
        );
    }

    #[test]
    fn scan_delivers_local_device_and_finishes() {
        let entry = interface(24);
        let target = u32::from(entry.address);
        let scan = scan(scan_targets(&[&entry], "32").unwrap()).unwrap();
        let (interface, device) = scan.devices.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(interface, entry.index);
        assert_eq!(u32::from(device.address), target);
        assert!(device.local);
        assert!(matches!(
            scan.devices.recv_timeout(Duration::from_secs(5)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
        assert_eq!(scan.completed.load(Relaxed), 1);
    }
}
