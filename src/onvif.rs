use std::{
    collections::BTreeMap,
    io::{self, Read},
    net::{Ipv4Addr, SocketAddr},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    thread,
    time::{Duration, Instant},
};

use percent_encoding::percent_decode_str;
use reqwest::{Url, blocking::Client};
use roxmltree::{Document, Node};
use uuid::Uuid;

use crate::{
    discovery::{Device, DeviceKind},
    lan::{self, label},
};

const DISCOVERY: &str = "http://schemas.xmlsoap.org/ws/2005/04/discovery";
const DISCOVERY_2009: &str = "http://docs.oasis-open.org/ws-dd/ns/discovery/2009/01";
const ADDRESSING: &str = "http://schemas.xmlsoap.org/ws/2004/08/addressing";
const ADDRESSING_2005: &str = "http://www.w3.org/2005/08/addressing";
const SOAP: &str = "http://www.w3.org/2003/05/soap-envelope";
const DEVICE: &str = "http://www.onvif.org/ver10/device/wsdl";
const NETWORK: &str = "http://www.onvif.org/ver10/network/wsdl";
const SCHEMA: &str = "http://www.onvif.org/ver10/schema";

fn probe(id: &str, prefix: &str, kind: &str, ns: &str) -> String {
    format!(
        r#"<s:Envelope xmlns:s="{SOAP}" xmlns:a="{ADDRESSING}" xmlns:d="{DISCOVERY}" xmlns:{prefix}="{ns}">
<s:Header><a:Action>{DISCOVERY}/Probe</a:Action><a:MessageID>{id}</a:MessageID>
<a:To>urn:schemas-xmlsoap-org:ws:2005:04:discovery</a:To></s:Header>
<s:Body><d:Probe><d:Types>{prefix}:{kind}</d:Types></d:Probe></s:Body></s:Envelope>"#
    )
}

fn child<'a, 'input>(node: Node<'a, 'input>, ns: &str, name: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|node| node.has_tag_name((ns, name)))
}

fn parse_reply(xml: &str, sender: Ipv4Addr, ids: &[String]) -> Option<(Device, Option<Url>)> {
    let document = Document::parse(xml).ok()?;
    let root = document.root_element();
    let header = child(root, SOAP, "Header")?;
    let relates_to = child(header, ADDRESSING, "RelatesTo")
        .or_else(|| child(header, ADDRESSING_2005, "RelatesTo"))?
        .text()?
        .trim();
    if !ids.iter().any(|id| id == relates_to) {
        return None;
    }
    let body = child(root, SOAP, "Body")?;
    let matches = child(body, DISCOVERY, "ProbeMatches")
        .or_else(|| child(body, DISCOVERY_2009, "ProbeMatches"))?;
    let discovery = matches.tag_name().namespace()?;
    let mut device = Device::new(sender);
    device.onvif = true;
    let mut endpoint = None;
    let mut found = false;
    for matched in matches
        .children()
        .filter(|node| node.has_tag_name((discovery, "ProbeMatch")))
    {
        found = true;
        let scopes = child(matched, discovery, "Scopes")
            .and_then(|node| node.text())
            .unwrap_or("");
        let types = child(matched, discovery, "Types")
            .and_then(|node| node.text())
            .unwrap_or("");
        let camera = types
            .split_whitespace()
            .any(|kind| kind.rsplit(':').next() == Some("NetworkVideoTransmitter"));
        if camera {
            device.onvif_kind = Some(DeviceKind::Camera);
        }
        for scope in scopes
            .split_whitespace()
            .filter_map(|scope| scope.strip_prefix("onvif://www.onvif.org/"))
        {
            if matches!(scope, "type/video_encoder" | "type/ptz") {
                device.onvif_kind = Some(DeviceKind::Camera);
            }
            if let Some(value) = scope.strip_prefix("manufacturer/") {
                device.onvif_vendor = device
                    .onvif_vendor
                    .or_else(|| label(&percent_decode_str(value).decode_utf8_lossy()));
            }
            if let Some(value) = scope.strip_prefix("name/") {
                device.onvif_name = device
                    .onvif_name
                    .or_else(|| label(&percent_decode_str(value).decode_utf8_lossy()));
            }
        }
        if let Some(addresses) = child(matched, discovery, "XAddrs").and_then(|node| node.text()) {
            endpoint = endpoint.or_else(|| {
                addresses
                    .split_whitespace()
                    .find_map(|address| lan::device_url(address, sender))
            });
        }
    }
    if found && device.onvif_kind.is_none() {
        device.onvif_kind = Some(DeviceKind::Onvif);
    }
    found.then_some((device, endpoint))
}

fn soap(client: &Client, endpoint: &Url, operation: &str, read: impl FnOnce(Node<'_, '_>)) {
    let body = format!(
        r#"<s:Envelope xmlns:s="{SOAP}" xmlns:d="{DEVICE}"><s:Body><d:{operation}/></s:Body></s:Envelope>"#
    );
    let Ok(response) = client
        .post(endpoint.clone())
        .header(
            "Content-Type",
            format!(r#"application/soap+xml; charset=utf-8; action="{DEVICE}/{operation}""#),
        )
        .body(body)
        .send()
        .and_then(|response| response.error_for_status())
    else {
        return;
    };
    let mut xml = String::new();
    if response.take(65_536).read_to_string(&mut xml).is_ok()
        && let Ok(document) = Document::parse(&xml)
        && let Some(body) = child(document.root_element(), SOAP, "Body")
        && let Some(result) = child(body, DEVICE, &format!("{operation}Response"))
    {
        read(result);
    }
}

pub fn discover(
    source: Ipv4Addr,
    first: u32,
    last: u32,
    stop: &AtomicBool,
    publish: &(dyn Fn(Device) + Sync),
) -> io::Result<()> {
    let socket = lan::multicast_socket(source, 1)?;
    let group = (Ipv4Addr::new(239, 255, 255, 250), 3702);
    let ids = [
        format!("urn:uuid:{}", Uuid::new_v4()),
        format!("urn:uuid:{}", Uuid::new_v4()),
    ];
    // Some devices match the literal QName instead of resolving its namespace prefix.
    let probes = [
        probe(&ids[0], "dn", "NetworkVideoTransmitter", NETWORK),
        probe(&ids[1], "tds", "Device", DEVICE),
    ];
    let start = Instant::now();
    let mut retried = false;
    let mut candidates = BTreeMap::new();
    let mut buffer = [0; 65_536];
    for request in &probes {
        socket.send_to(request.as_bytes(), group)?;
    }
    while !stop.load(Relaxed) && start.elapsed() < Duration::from_secs(3) {
        if !retried && start.elapsed() >= Duration::from_millis(500) {
            retried = true;
            for request in &probes {
                socket.send_to(request.as_bytes(), group)?;
            }
        }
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
        if let Ok(xml) = std::str::from_utf8(&buffer[..len])
            && let Some((device, endpoint)) = parse_reply(xml, address, &ids)
        {
            publish(device);
            if let Some(endpoint) = endpoint {
                candidates.entry(address).or_insert(endpoint);
            }
        }
    }

    let candidates: Vec<_> = candidates.into_iter().collect();
    if candidates.is_empty() || stop.load(Relaxed) {
        return Ok(());
    }
    let client = lan::client(source)?;
    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..candidates.len().min(16) {
            scope.spawn(|| {
                while !stop.load(Relaxed) && start.elapsed() < Duration::from_secs(10) {
                    let Some((address, endpoint)) = candidates.get(next.fetch_add(1, Relaxed))
                    else {
                        break;
                    };
                    let mut device = Device::new(*address);
                    device.onvif = true;
                    soap(&client, endpoint, "GetDeviceInformation", |response| {
                        device.onvif_vendor = child(response, DEVICE, "Manufacturer")
                            .and_then(|node| node.text())
                            .and_then(label);
                    });
                    if !stop.load(Relaxed) {
                        soap(&client, endpoint, "GetHostname", |response| {
                            device.onvif_hostname = child(response, DEVICE, "HostnameInformation")
                                .and_then(|node| child(node, SCHEMA, "Name"))
                                .and_then(|node| node.text())
                                .and_then(lan::hostname);
                        });
                    }
                    publish(device);
                }
            });
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(endpoint: &str) -> String {
        format!(
            r#"<s:Envelope xmlns:s="{SOAP}" xmlns:a="{ADDRESSING}" xmlns:d="{DISCOVERY}" xmlns:n="{NETWORK}">
<s:Header><a:RelatesTo>urn:uuid:test</a:RelatesTo></s:Header>
<s:Body><d:ProbeMatches><d:ProbeMatch>
<d:Types>n:NetworkVideoTransmitter</d:Types>
<d:Scopes>onvif://www.onvif.org/manufacturer/Example%20Devices onvif://www.onvif.org/name/Camera%20Name</d:Scopes>
<d:XAddrs>{endpoint}</d:XAddrs>
</d:ProbeMatch></d:ProbeMatches></s:Body></s:Envelope>"#
        )
    }

    #[test]
    fn accepts_correlated_onvif_reply_and_merges_arp_result() {
        let address = Ipv4Addr::new(192, 168, 1, 40);
        let ids = ["urn:uuid:test".into()];
        let (result, endpoint) = parse_reply(
            &response("http://192.168.1.40:8080/onvif/device_service"),
            address,
            &ids,
        )
        .unwrap();
        assert_eq!(endpoint.unwrap().port(), Some(8080));
        let mut device = Device::new(address);
        device.arp = true;
        device.mac = Some([2, 3, 4, 5, 6, 7]);
        device.merge(result);
        assert_eq!(
            device.source(crate::preferences::Locale::Chinese),
            "ARP · ONVIF"
        );
        assert_eq!(device.mac, Some([2, 3, 4, 5, 6, 7]));
        assert_eq!(
            device.value(
                crate::discovery::Field::Vendor,
                crate::preferences::Locale::Chinese
            ),
            Some("Example Devices")
        );
        assert_eq!(device.onvif_kind, Some(DeviceKind::Camera));
    }

    #[test]
    fn accepts_smartbeacon_reply_with_new_discovery_and_addressing_namespaces() {
        let address = Ipv4Addr::new(192, 168, 31, 53);
        let xml = format!(
            r#"<s:Envelope xmlns:s="{SOAP}" xmlns:a="{ADDRESSING_2005}"
            xmlns:d="{DISCOVERY_2009}" xmlns:tds="{DEVICE}">
            <s:Header><a:RelatesTo>urn:uuid:test</a:RelatesTo></s:Header>
            <s:Body><d:ProbeMatches><d:ProbeMatch>
                <d:Types>tds:Device</d:Types>
                <d:Scopes>onvif://www.onvif.org/type/Device onvif://www.onvif.org/name/SmartBeacon</d:Scopes>
                <d:XAddrs>https://{address}:8443/onvif/device_service</d:XAddrs>
            </d:ProbeMatch></d:ProbeMatches></s:Body></s:Envelope>"#
        );
        let (device, endpoint) = parse_reply(&xml, address, &["urn:uuid:test".into()]).unwrap();
        assert!(device.onvif);
        assert_eq!(device.onvif_name.as_deref(), Some("SmartBeacon"));
        assert_eq!(device.onvif_kind, Some(DeviceKind::Onvif));
        assert_eq!(endpoint.unwrap().port(), Some(8443));
        assert!(parse_reply(&xml, address, &["urn:uuid:other".into()]).is_none());
    }

    #[test]
    fn rejects_unrelated_reply_and_does_not_follow_other_hosts() {
        let address = Ipv4Addr::new(192, 168, 1, 40);
        let xml = response("http://192.168.1.41/onvif http://camera.local/onvif");
        assert!(parse_reply(&xml, address, &["urn:uuid:other".into()]).is_none());
        let (device, endpoint) = parse_reply(&xml, address, &["urn:uuid:test".into()]).unwrap();
        assert!(endpoint.is_none());
        assert_eq!(
            device.value(
                crate::discovery::Field::Hostname,
                crate::preferences::Locale::Chinese
            ),
            None
        );
        assert_eq!(device.onvif_name.as_deref(), Some("Camera Name"));
    }
}
