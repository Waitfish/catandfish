use std::{
    io,
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::{Duration, Instant},
};

use crate::{discovery::Device, lan};

fn request(id: u16) -> [u8; 50] {
    let mut packet = [0; 50];
    packet[..2].copy_from_slice(&id.to_be_bytes());
    packet[5] = 1;
    packet[12] = 32;
    packet[13..45].fill(b'A');
    packet[13..15].copy_from_slice(b"CK"); // NetBIOS wildcard '*' padded with NULs.
    packet[47] = 0x21; // NBSTAT
    packet[49] = 1; // IN
    packet
}

fn word(packet: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        packet.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn name_end(packet: &[u8], mut offset: usize) -> Option<usize> {
    loop {
        match *packet.get(offset)? {
            0 => return Some(offset + 1),
            len @ 1..=63 => offset += 1 + usize::from(len),
            192..=255 => return packet.get(offset + 1).map(|_| offset + 2),
            _ => return None,
        }
    }
}

fn hostname(packet: &[u8], id: u16) -> Option<String> {
    if word(packet, 0)? != id || word(packet, 2)? & 0xf80f != 0x8000 {
        return None;
    }
    let mut offset = 12;
    for _ in 0..word(packet, 4)? {
        offset = name_end(packet, offset)? + 4;
    }
    let mut server = None;
    for _ in 0..word(packet, 6)? {
        offset = name_end(packet, offset)?;
        let len = usize::from(word(packet, offset + 8)?);
        let data = packet.get(offset + 10..offset + 10 + len)?;
        if word(packet, offset)? == 0x21 && word(packet, offset + 2)? == 1 {
            let count = usize::from(*data.first()?);
            for entry in data.get(1..1 + count * 18)?.chunks_exact(18) {
                if entry[16] & 0x80 != 0 {
                    continue; // A group name may identify a workgroup instead of the host.
                }
                let name = std::str::from_utf8(&entry[..15])
                    .ok()
                    .and_then(|name| lan::hostname(name.trim_end_matches([' ', '\0'])));
                match (entry[15], name) {
                    (0, Some(name)) => return Some(name),
                    (0x20, Some(name)) => server = Some(name),
                    _ => {}
                }
            }
        }
        offset += 10 + len;
    }
    server
}

pub fn discover(
    source: Ipv4Addr,
    addresses: &[Ipv4Addr],
    stop: &AtomicBool,
    publish: &(dyn Fn(Device) + Sync),
) -> io::Result<()> {
    let socket = UdpSocket::bind((source, 0))?;
    socket.set_read_timeout(Some(Duration::from_millis(100)))?;
    let mut pending = addresses.len();
    let mut answered = vec![false; pending];
    let id_start = (uuid::Uuid::new_v4().as_u128() & 0xffff) as u16;
    let send = |retry: bool, answered: &[bool]| {
        for (i, address) in addresses.iter().enumerate() {
            if stop.load(Relaxed) {
                break;
            }
            if !retry || !answered[i] {
                let _ = socket.send_to(&request(id_start.wrapping_add(i as u16)), (*address, 137));
            }
        }
    };
    send(false, &answered);
    let start = Instant::now();
    let mut retried = false;
    let mut packet = [0; 2048];
    while pending != 0 && !stop.load(Relaxed) && start.elapsed() < Duration::from_millis(1500) {
        if !retried && start.elapsed() >= Duration::from_millis(550) {
            retried = true;
            send(true, &answered);
        }
        let (size, from) = match socket.recv_from(&mut packet) {
            Ok(reply) => reply,
            Err(error)
                if lan::is_timeout(&error) || error.kind() == io::ErrorKind::ConnectionReset =>
            {
                continue;
            }
            Err(error) => return Err(error),
        };
        let SocketAddr::V4(from) = from else { continue };
        if from.port() != 137 {
            continue;
        }
        if let Ok(index) = addresses.binary_search(from.ip())
            && !answered[index]
            && let Some(name) = hostname(&packet[..size], id_start.wrapping_add(index as u16))
        {
            answered[index] = true;
            pending -= 1;
            let mut device = Device::new(*from.ip());
            device.nbns_hostname = Some(name);
            publish(device);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_workstation_name_and_checks_transaction() {
        let mut packet = vec![0, 7, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        packet.extend_from_slice(&[0, 0, 0x21, 0, 1, 0, 0, 0, 0, 0, 37, 2]);
        packet.extend_from_slice(b"WORKGROUP      \x00\x84\x00");
        packet.extend_from_slice(b"OFFICE-PC      \x00\x04\x00");
        assert_eq!(hostname(&packet, 7).as_deref(), Some("OFFICE-PC"));
        assert!(hostname(&packet, 8).is_none());
        assert!(hostname(&packet[..packet.len() - 1], 7).is_none());
    }
}
