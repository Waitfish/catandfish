use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    net::{IpAddr, Ipv4Addr},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use etherparse::{
    ArpPacketSlice, Ethernet2HeaderSlice, Ipv4HeaderSlice, Ipv6HeaderSlice, SingleVlanHeaderSlice,
};

use crate::npcap::{Adapter, Npcap};

pub const DEVICE_LIMIT: usize = 4096;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Evidence {
    Arp,
    Dhcp,
    Lldp,
    Broadcast,
    Multicast,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Identity {
    pub mac: [u8; 6],
    pub vlans: Vec<u16>,
}

#[derive(Clone)]
pub struct Observation {
    pub identity: Identity,
    pub addresses: BTreeSet<IpAddr>,
    pub evidence: BTreeSet<Evidence>,
    pub last_seen: Duration,
}

fn parse(frame: &[u8], at: Duration) -> Option<Observation> {
    let ethernet = Ethernet2HeaderSlice::from_slice(frame).ok()?;
    let mac = ethernet.source();
    if mac == [0; 6] || mac[0] & 1 != 0 {
        return None;
    }
    let destination = ethernet.destination();
    let broadcast = destination == [0xff; 6];
    let multicast = destination[0] & 1 != 0;
    let mut payload = frame.get(ethernet.slice().len()..)?;
    let mut kind = ethernet.ether_type().0;
    let mut vlans = Vec::new();
    while matches!(kind, 0x8100 | 0x88a8 | 0x9100) {
        let tag = SingleVlanHeaderSlice::from_slice(payload).ok()?;
        vlans.push(tag.vlan_identifier().value());
        kind = tag.ether_type().0;
        payload = payload.get(tag.slice().len()..)?;
    }
    if kind != 0x0806 && !multicast {
        return None;
    }
    let mut evidence = if broadcast {
        Evidence::Broadcast
    } else {
        Evidence::Multicast
    };
    let address = match kind {
        0x0806 => {
            let arp = ArpPacketSlice::from_slice(payload).ok()?;
            evidence = Evidence::Arp;
            // ARP probes advertise 0.0.0.0 as sender. Their target is a candidate,
            // so only consider the sender address associated with the frame's MAC.
            if arp.hw_addr_type().0 == 1
                && arp.proto_addr_type().0 == 0x0800
                && arp.sender_hw_addr() == mac
            {
                <[u8; 4]>::try_from(arp.sender_protocol_addr())
                    .ok()
                    .map(|ip| IpAddr::V4(ip.into()))
            } else {
                None
            }
        }
        0x0800 => {
            let ip = Ipv4HeaderSlice::from_slice(payload).ok()?;
            if ip.protocol().0 == 17 && !ip.is_fragmenting_payload() {
                let udp = payload.get(ip.slice().len()..)?;
                if matches!(udp.get(..4), Some([0, 67, 0, 68] | [0, 68, 0, 67]))
                    && udp.get(244..248) == Some(&[99, 130, 83, 99])
                {
                    evidence = Evidence::Dhcp;
                }
            }
            Some(IpAddr::V4(ip.source_addr()))
        }
        0x86dd => Some(IpAddr::V6(
            Ipv6HeaderSlice::from_slice(payload).ok()?.source_addr(),
        )),
        0x88cc => {
            evidence = Evidence::Lldp;
            None
        }
        _ => None,
    };
    let addresses = address
        .into_iter()
        .filter(|ip| {
            !ip.is_unspecified() && !ip.is_multicast() && *ip != IpAddr::V4(Ipv4Addr::BROADCAST)
        })
        .collect();
    Some(Observation {
        identity: Identity { mac, vlans },
        addresses,
        evidence: BTreeSet::from([evidence]),
        last_seen: at,
    })
}

#[derive(Clone)]
pub enum State {
    Starting,
    Listening,
    Stopped,
    Failed(String),
}

pub struct Snapshot {
    pub state: State,
    pub observations: Vec<Observation>,
    pub limit_reached: bool,
}

struct Results {
    state: State,
    observations: BTreeMap<Identity, Observation>,
    limit_reached: bool,
    revision: u64,
}

impl Results {
    fn record(&mut self, observation: Observation) {
        if let Some(entry) = self.observations.get_mut(&observation.identity) {
            entry.evidence.extend(observation.evidence);
            entry.addresses.extend(
                observation
                    .addresses
                    .into_iter()
                    .take(32usize.saturating_sub(entry.addresses.len())),
            );
            entry.last_seen = observation.last_seen;
        } else if self.observations.len() < DEVICE_LIMIT {
            self.observations
                .insert(observation.identity.clone(), observation);
        } else {
            self.limit_reached = true;
        }
    }
}

pub struct Listener {
    stop: Arc<AtomicBool>,
    results: Arc<Mutex<Results>>,
    seen_revision: u64,
}

impl Listener {
    pub fn start(adapter: Adapter) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let results = Arc::new(Mutex::new(Results {
            state: State::Starting,
            observations: BTreeMap::new(),
            limit_reached: false,
            revision: 0,
        }));
        let requested = stop.clone();
        let shared = results.clone();
        thread::Builder::new()
            .name("layer2-listener".into())
            .spawn(move || {
                let outcome = listen(&adapter, &requested, &shared);
                let mut results = shared.lock().unwrap();
                results.state = match outcome {
                    Ok(()) => State::Stopped,
                    Err(error) => State::Failed(error.to_string()),
                };
                results.revision += 1;
            })?;
        Ok(Self {
            stop,
            results,
            seen_revision: 0,
        })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn snapshot(&mut self) -> Option<Snapshot> {
        let results = self.results.lock().unwrap();
        if self.seen_revision == results.revision {
            return None;
        }
        self.seen_revision = results.revision;
        Some(Snapshot {
            state: results.state.clone(),
            observations: results.observations.values().cloned().collect(),
            limit_reached: results.limit_reached,
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop();
    }
}

fn listen(adapter: &Adapter, stop: &AtomicBool, results: &Mutex<Results>) -> io::Result<()> {
    let npcap = Npcap::load()?.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Npcap"))?;
    let mut capture = npcap.open(adapter)?;
    {
        let mut results = results.lock().unwrap();
        results.state = State::Listening;
        results.revision += 1;
    }
    let started = Instant::now();
    let mut batch = Vec::with_capacity(256);
    while !stop.load(Ordering::Relaxed) {
        for _ in 0..256 {
            let Some(frame) = capture.next()? else { break };
            if let Some(observation) = parse(frame, started.elapsed()) {
                batch.push(observation);
            }
        }
        if !batch.is_empty() {
            let mut results = results.lock().unwrap();
            for observation in batch.drain(..) {
                results.record(observation);
            }
            results.revision += 1;
        }
        thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arp(sender_ip: [u8; 4]) -> Vec<u8> {
        let mut data = vec![255; 6];
        let mac = [0xe8, 0xa0, 0xed, 0xcc, 0xe9, 0x73];
        data.extend(mac);
        data.extend([0x81, 0, 0, 42, 8, 6]);
        data.extend([0, 1, 8, 0, 6, 4, 0, 1]);
        data.extend(mac);
        data.extend(sender_ip);
        data.extend([0, 0, 0, 0, 0, 0, 192, 168, 31, 83]);
        data
    }

    #[test]
    fn arp_probe_records_vlan_and_mac_without_claiming_the_target_ip() {
        let frame = arp([0; 4]);
        let seen = parse(&frame, Duration::ZERO).unwrap();
        assert_eq!(seen.identity.vlans, [42]);
        assert_eq!(seen.identity.mac, [0xe8, 0xa0, 0xed, 0xcc, 0xe9, 0x73]);
        assert!(seen.addresses.is_empty());
        assert_eq!(seen.evidence, BTreeSet::from([Evidence::Arp]));
        assert!(parse(&frame[..20], Duration::ZERO).is_none());
    }

    #[test]
    fn merges_observed_sender_ip_into_the_same_vlan_device() {
        let mut results = Results {
            state: State::Listening,
            observations: BTreeMap::new(),
            limit_reached: false,
            revision: 0,
        };
        results.record(parse(&arp([0; 4]), Duration::ZERO).unwrap());
        results.record(parse(&arp([192, 168, 31, 83]), Duration::from_secs(3)).unwrap());
        assert_eq!(results.observations.len(), 1);
        let device = results.observations.values().next().unwrap();
        assert_eq!(
            device.addresses,
            BTreeSet::from([IpAddr::V4(Ipv4Addr::new(192, 168, 31, 83))])
        );
        assert_eq!(device.last_seen, Duration::from_secs(3));
    }

    #[test]
    fn observes_dhcp_client_before_it_has_an_ip() {
        let mut packet = vec![0; 14 + 20 + 8 + 244];
        packet[..6].fill(255);
        packet[6..12].copy_from_slice(&[2, 3, 4, 5, 6, 7]);
        packet[12..14].copy_from_slice(&[8, 0]);
        packet[14] = 0x45;
        packet[16..18].copy_from_slice(&(272u16).to_be_bytes());
        packet[23] = 17;
        packet[30..34].fill(255);
        packet[34..38].copy_from_slice(&[0, 68, 0, 67]);
        packet[278..282].copy_from_slice(&[99, 130, 83, 99]);
        let seen = parse(&packet, Duration::ZERO).unwrap();
        assert!(seen.addresses.is_empty());
        assert_eq!(seen.evidence, BTreeSet::from([Evidence::Dhcp]));
    }
}
