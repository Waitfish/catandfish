use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    thread,
    time::Duration,
};

use socket2::{Domain, Protocol, Socket, Type};

use crate::discovery::Device;

pub const PORTS: &[u16] = &[
    21, 22, 23, 80, 135, 139, 443, 445, 554, 631, 3389, 5000, 8000, 8080, 8443, 9000, 9100,
];

fn connect(source: Ipv4Addr, address: Ipv4Addr, port: u16) -> io::Result<()> {
    let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    socket.bind(&SocketAddr::from((source, 0)).into())?;
    socket.connect_timeout(
        &SocketAddr::from((address, port)).into(),
        Duration::from_millis(350),
    )
}

pub fn discover(
    source: Ipv4Addr,
    addresses: &[Ipv4Addr],
    stop: &AtomicBool,
    publish: &(dyn Fn(Device) + Sync),
) {
    let next = AtomicUsize::new(0);
    let work = addresses.len() * PORTS.len();
    thread::scope(|scope| {
        for _ in 0..work.min(64) {
            scope.spawn(|| {
                while !stop.load(Relaxed) {
                    let index = next.fetch_add(1, Relaxed);
                    if index >= work {
                        break;
                    }
                    let address = addresses[index % addresses.len()];
                    let port = PORTS[index / addresses.len()];
                    if connect(source, address, port).is_ok() {
                        let mut device = Device::new(address);
                        device.open_ports.insert(port);
                        publish(device);
                    }
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn detects_open_port_on_loopback() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(connect(Ipv4Addr::LOCALHOST, Ipv4Addr::LOCALHOST, port).is_ok());
    }
}
