use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::{Duration, Instant},
};

use hickory_proto::{
    op::{Message, MessageType, OpCode, Query, ResponseCode},
    rr::{DNSClass, Name, RData, RecordType},
};

use crate::{
    discovery::{Device, DeviceKind},
    lan,
};

const GROUP: (Ipv4Addr, u16) = (Ipv4Addr::new(224, 0, 0, 251), 5353);
const SERVICE_TYPES: [&str; 16] = [
    "_services._dns-sd._udp.local.",
    "_http._tcp.local.",
    "_https._tcp.local.",
    "_onvif._tcp.local.",
    "_rtsp._tcp.local.",
    "_ipp._tcp.local.",
    "_ipps._tcp.local.",
    "_printer._tcp.local.",
    "_airplay._tcp.local.",
    "_raop._tcp.local.",
    "_googlecast._tcp.local.",
    "_workstation._tcp.local.",
    "_smb._tcp.local.",
    "_axis-video._tcp.local.",
    "_dahua._tcp.local.",
    "_hap._tcp.local.",
];
type Question = (Name, RecordType);

fn ask(socket: &UdpSocket, questions: impl IntoIterator<Item = Question>) -> io::Result<()> {
    let mut message = Message::new();
    for (name, kind) in questions {
        let mut query = Query::query(name, kind);
        query.set_mdns_unicast_response(true);
        message.add_query(query);
    }
    let packet = message.to_vec().map_err(io::Error::other)?;
    socket.send_to(&packet, GROUP)?;
    Ok(())
}

fn service_kind(service: &Name) -> Option<DeviceKind> {
    match service.to_ascii().to_ascii_lowercase().as_str() {
        "_onvif._tcp.local."
        | "_rtsp._tcp.local."
        | "_axis-video._tcp.local."
        | "_dahua._tcp.local." => Some(DeviceKind::Video),
        "_ipp._tcp.local." | "_ipps._tcp.local." | "_printer._tcp.local." => {
            Some(DeviceKind::Printer)
        }
        "_airplay._tcp.local." | "_raop._tcp.local." | "_googlecast._tcp.local." => {
            Some(DeviceKind::Media)
        }
        _ => None,
    }
}

#[derive(Default)]
struct Records {
    responders: BTreeSet<Ipv4Addr>,
    addresses: BTreeMap<Name, BTreeSet<Ipv4Addr>>,
    targets: BTreeMap<Name, Name>,
    vendors: BTreeMap<Name, String>,
}

impl Records {
    fn ingest(
        &mut self,
        message: &Message,
        sender: Ipv4Addr,
        local: &Name,
        meta: &Name,
    ) -> Vec<Question> {
        let mut questions = Vec::new();
        if message.message_type() != MessageType::Response
            || message.op_code() != OpCode::Query
            || message.response_code() != ResponseCode::NoError
        {
            return questions;
        }
        for record in message.answers().iter().chain(message.additionals()) {
            let name = record.name();
            if record.dns_class() != DNSClass::IN || record.ttl() == 0 || !local.zone_of(name) {
                continue;
            }
            self.responders.insert(sender);
            match record.data() {
                RData::A(address) => {
                    self.addresses
                        .entry(name.clone())
                        .or_default()
                        .insert(address.0);
                }
                RData::PTR(target) if local.zone_of(&target.0) => {
                    if name == meta {
                        questions.push((target.0.clone(), RecordType::PTR));
                    } else {
                        questions.push((target.0.clone(), RecordType::SRV));
                        questions.push((target.0.clone(), RecordType::TXT));
                    }
                }
                RData::SRV(service) if local.zone_of(service.target()) => {
                    self.targets.insert(name.clone(), service.target().clone());
                    questions.push((service.target().clone(), RecordType::A));
                }
                RData::TXT(fields) => {
                    if let Some(vendor) = fields
                        .txt_data()
                        .iter()
                        .filter_map(|field| std::str::from_utf8(field).ok())
                        .filter_map(|field| field.split_once('='))
                        .find_map(|(key, value)| {
                            matches!(
                                key.to_ascii_lowercase().as_str(),
                                "manufacturer" | "vendor" | "usb_mfg"
                            )
                            .then(|| lan::label(value))
                            .flatten()
                        })
                    {
                        self.vendors.insert(name.clone(), vendor);
                    }
                }
                _ => {}
            }
        }
        questions
    }

    fn devices(self, first: u32, last: u32) -> BTreeMap<Ipv4Addr, Device> {
        let mut devices = BTreeMap::new();
        for address in self.responders {
            let mut device = Device::new(address);
            device.mdns = true;
            devices.insert(address, device);
        }
        for (hostname, addresses) in &self.addresses {
            let hostname = lan::hostname(&hostname.to_ascii());
            for &address in addresses {
                if (first..=last).contains(&u32::from(address)) {
                    let device = devices
                        .entry(address)
                        .or_insert_with(|| Device::new(address));
                    device.mdns = true;
                    device.mdns_hostname = device.mdns_hostname.take().or_else(|| hostname.clone());
                }
            }
        }
        for (service, target) in self.targets {
            let Some(addresses) = self.addresses.get(&target) else {
                continue;
            };
            let kind = service_kind(&service.base_name());
            for address in addresses {
                if let Some(device) = devices.get_mut(address) {
                    device.mdns_kind = device.mdns_kind.max(kind);
                    if device.mdns_name.is_none() {
                        device.mdns_name = service
                            .iter()
                            .next()
                            .and_then(|label| std::str::from_utf8(label).ok())
                            .and_then(lan::label);
                    }
                    if device.mdns_vendor.is_none() {
                        device.mdns_vendor = self.vendors.get(&service).cloned();
                    }
                }
            }
        }
        devices
    }
}

pub fn discover(
    source: Ipv4Addr,
    first: u32,
    last: u32,
    stop: &AtomicBool,
    publish: &(dyn Fn(Device) + Sync),
) -> io::Result<()> {
    // An ephemeral source port receives legacy unicast replies, even when Windows
    // or Bonjour already owns the shared multicast listener on port 5353.
    let socket = lan::multicast_socket(source, 255)?;
    let local = Name::from_ascii("local.").map_err(io::Error::other)?;
    let meta = Name::from_ascii(SERVICE_TYPES[0]).map_err(io::Error::other)?;
    let mut asked = BTreeSet::new();
    for service in SERVICE_TYPES {
        let name = Name::from_ascii(service).map_err(io::Error::other)?;
        asked.insert((name, RecordType::PTR));
    }
    ask(&socket, asked.iter().cloned())?;
    let start = Instant::now();
    let mut records = Records::default();
    let mut packet = [0; 65_536];
    while !stop.load(Relaxed) && start.elapsed() < Duration::from_secs(4) {
        let (len, sender) = match socket.recv_from(&mut packet) {
            Ok(value) => value,
            Err(error) if lan::is_timeout(&error) => continue,
            Err(error) => return Err(error),
        };
        let SocketAddr::V4(sender) = sender else {
            continue;
        };
        if sender.port() != GROUP.1 || !(first..=last).contains(&u32::from(*sender.ip())) {
            continue;
        }
        let Ok(message) = Message::from_vec(&packet[..len]) else {
            continue;
        };
        for (name, kind) in records.ingest(&message, *sender.ip(), &local, &meta) {
            if asked.len() >= 192 || stop.load(Relaxed) {
                break;
            }
            if asked.insert((name.clone(), kind)) {
                ask(&socket, [(name, kind)])?;
            }
        }
    }
    for device in records.devices(first, last).into_values() {
        publish(device);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hickory_proto::rr::{
        Record,
        rdata::{A, SRV, TXT},
    };

    #[test]
    fn joins_addresses_services_and_txt_across_packets() {
        let address = Ipv4Addr::new(192, 168, 1, 40);
        let target = Name::from_ascii("printer.local.").unwrap();
        let instance = Name::from_ascii("Lobby._ipp._tcp.local.").unwrap();
        let local = Name::from_ascii("local.").unwrap();
        let meta = Name::from_ascii(SERVICE_TYPES[0]).unwrap();
        let mut message = Message::new();
        message.set_message_type(MessageType::Response);
        message.add_answer(Record::from_rdata(
            instance.clone(),
            120,
            RData::TXT(TXT::new(vec!["usb_mfg=Example Printer".into()])),
        ));
        let mut records = Records::default();
        records.ingest(&message, address, &local, &meta);
        let mut message = Message::new();
        message.set_message_type(MessageType::Response);
        message.add_answer(Record::from_rdata(
            instance,
            120,
            RData::SRV(SRV::new(0, 0, 631, target.clone())),
        ));
        message.add_additional(Record::from_rdata(target, 120, RData::A(A(address))));
        let parsed = Message::from_vec(&message.to_vec().unwrap()).unwrap();
        records.ingest(&parsed, address, &local, &meta);
        let devices = records.devices(u32::from(address), u32::from(address));
        let device = &devices[&address];
        assert_eq!(
            device.value(
                crate::discovery::Field::Hostname,
                crate::preferences::Locale::Chinese
            ),
            Some("printer.local")
        );
        assert_eq!(device.mdns_kind, Some(DeviceKind::Printer));
        assert_eq!(
            device.value(
                crate::discovery::Field::Vendor,
                crate::preferences::Locale::Chinese
            ),
            Some("Example Printer")
        );
        assert_eq!(device.source(crate::preferences::Locale::Chinese), "mDNS");
    }
}
