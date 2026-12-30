use std::{
    collections::BTreeMap,
    io::{self, Read},
    net::{Ipv4Addr, SocketAddr},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    thread,
    time::{Duration, Instant},
};

use roxmltree::Document;

use crate::{
    discovery::{Device, DeviceKind},
    lan,
};

const GROUP: (Ipv4Addr, u16) = (Ipv4Addr::new(239, 255, 255, 250), 1900);

fn search(target: &str) -> String {
    format!(
        "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {target}\r\nUSER-AGENT: Windows UPnP/1.1 CatAndFish/{}\r\n\r\n",
        env!("CARGO_PKG_VERSION"),
    )
}

fn kind(value: &str) -> Option<DeviceKind> {
    let value = value.to_ascii_lowercase();
    if value.contains(":device:digitalsecuritycamera:") {
        Some(DeviceKind::Camera)
    } else if value.contains(":device:printer:") || value.contains(":device:printerbasic:") {
        Some(DeviceKind::Printer)
    } else if value.contains(":device:internetgatewaydevice:") {
        Some(DeviceKind::Router)
    } else if value.contains(":device:mediaserver:") || value.contains(":device:mediarenderer:") {
        Some(DeviceKind::Media)
    } else {
        None
    }
}

fn parse_reply(text: &str) -> Option<(&str, Option<&str>)> {
    let mut lines = text.lines();
    let mut status = lines.next()?.split_ascii_whitespace();
    if !matches!(status.next(), Some("HTTP/1.0" | "HTTP/1.1")) || status.next() != Some("200") {
        return None;
    }
    let mut target = None;
    let mut location = None;
    for (name, value) in lines
        .take_while(|line| !line.trim().is_empty())
        .filter_map(|line| line.split_once(':'))
    {
        if name.trim().eq_ignore_ascii_case("st") {
            target = Some(value.trim());
        } else if name.trim().eq_ignore_ascii_case("location") {
            location = Some(value.trim());
        }
    }
    Some((target.filter(|value| !value.is_empty())?, location))
}

fn description(xml: &str, address: Ipv4Addr) -> Option<Device> {
    let document = Document::parse(xml).ok()?;
    let root = document.root_element();
    if !root.has_tag_name(("urn:schemas-upnp-org:device-1-0", "root")) {
        return None;
    }
    let entry = root
        .children()
        .find(|node| node.has_tag_name(("urn:schemas-upnp-org:device-1-0", "device")))?;
    let field = |name| {
        entry
            .children()
            .find(|node| node.has_tag_name(("urn:schemas-upnp-org:device-1-0", name)))
            .and_then(|node| node.text())
    };
    let mut device = Device::new(address);
    device.ssdp = true;
    device.ssdp_name = field("friendlyName").and_then(lan::label);
    device.ssdp_vendor = field("manufacturer").and_then(lan::label);
    device.ssdp_kind = field("deviceType").and_then(kind);
    Some(device)
}

pub fn discover(
    source: Ipv4Addr,
    first: u32,
    last: u32,
    stop: &AtomicBool,
    publish: &(dyn Fn(Device) + Sync),
) -> io::Result<()> {
    let socket = lan::multicast_socket(source, 2)?;
    let start = Instant::now();
    for target in ["ssdp:all", "upnp:rootdevice"] {
        socket.send_to(search(target).as_bytes(), GROUP)?;
    }
    let mut endpoints = BTreeMap::new();
    let mut buffer = [0; 65_536];
    while !stop.load(Relaxed) && start.elapsed() < Duration::from_secs(3) {
        let (len, sender) = match socket.recv_from(&mut buffer) {
            Ok(value) => value,
            Err(error) if lan::is_timeout(&error) => continue,
            Err(error) => return Err(error),
        };
        let SocketAddr::V4(sender) = sender else {
            continue;
        };
        let address = *sender.ip();
        if !(first..=last).contains(&u32::from(address)) {
            continue;
        }
        let text = String::from_utf8_lossy(&buffer[..len]);
        if let Some((target, location)) = parse_reply(&text) {
            let mut device = Device::new(address);
            device.ssdp = true;
            device.ssdp_kind = kind(target);
            publish(device);
            if let Some(endpoint) = location.and_then(|value| lan::device_url(value, address)) {
                endpoints.entry(address).or_insert(endpoint);
            }
        }
    }
    if endpoints.is_empty() || stop.load(Relaxed) {
        return Ok(());
    }
    let client = lan::client(source)?;
    let endpoints: Vec<_> = endpoints.into_iter().collect();
    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..endpoints.len().min(12) {
            scope.spawn(|| {
                while !stop.load(Relaxed) && start.elapsed() < Duration::from_secs(9) {
                    let Some((address, url)) = endpoints.get(next.fetch_add(1, Relaxed)) else {
                        break;
                    };
                    if let Ok(response) = client.get(url.clone()).send()
                        && response.status().is_success()
                    {
                        let mut xml = String::new();
                        if response.take(131_073).read_to_string(&mut xml).is_ok()
                            && xml.len() <= 131_072
                            && let Some(device) = description(&xml, *address)
                        {
                            publish(device);
                        }
                    }
                }
            });
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_upnp_metadata_without_using_friendly_name_as_hostname() {
        let address = Ipv4Addr::new(192, 168, 1, 40);
        let packet = "HTTP/1.1 200 OK\r\nsT: upnp:rootdevice\r\nLocation: http://192.168.1.40/root.xml\r\n\r\n";
        let (_, location) = parse_reply(packet).unwrap();
        assert!(lan::device_url(location.unwrap(), address).is_some());
        assert!(lan::device_url(location.unwrap(), Ipv4Addr::new(192, 168, 1, 41)).is_none());
        let device = description(
            r#"<root xmlns="urn:schemas-upnp-org:device-1-0"><device>
            <deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
            <friendlyName>Living Room</friendlyName><manufacturer>Example Co</manufacturer>
            </device></root>"#,
            address,
        )
        .unwrap();
        assert_eq!(device.ssdp_kind, Some(DeviceKind::Media));
        assert_eq!(
            device.value(
                crate::discovery::Field::Vendor,
                crate::preferences::Locale::Chinese
            ),
            Some("Example Co")
        );
        assert_eq!(device.ssdp_name.as_deref(), Some("Living Room"));
        assert_eq!(
            device.value(
                crate::discovery::Field::Hostname,
                crate::preferences::Locale::Chinese
            ),
            None
        );
    }
}
