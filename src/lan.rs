use std::{
    io,
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    time::Duration,
};

use reqwest::{Url, blocking::Client, redirect::Policy};
use socket2::{Domain, Protocol, Socket, Type};

pub fn multicast_socket(source: Ipv4Addr, ttl: u32) -> io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.bind(&SocketAddr::from((source, 0)).into())?;
    socket.set_multicast_if_v4(&source)?;
    socket.set_multicast_ttl_v4(ttl)?;
    socket.set_read_timeout(Some(Duration::from_millis(120)))?;
    Ok(socket.into())
}

pub fn is_timeout(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    )
}

pub fn device_url(value: &str, sender: Ipv4Addr) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url
            .host_str()
            .and_then(|host| host.parse::<Ipv4Addr>().ok())
            == Some(sender))
    .then_some(url)
}

pub fn client(source: Ipv4Addr) -> io::Result<Client> {
    Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .local_address(std::net::IpAddr::V4(source))
        .timeout(Duration::from_millis(1200))
        .build()
        .map_err(io::Error::other)
}

pub fn label(value: &str) -> Option<String> {
    let value: String = value
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(160)
        .collect();
    (!value.is_empty()).then_some(value)
}

pub fn hostname(value: &str) -> Option<String> {
    let value = value.trim().trim_end_matches('.');
    let valid = !value.is_empty()
        && value.len() <= 253
        && value.parse::<std::net::IpAddr>().is_err()
        && value.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        });
    valid.then(|| value.to_owned())
}
