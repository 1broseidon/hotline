use super::lock;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::Mutex;

pub(super) const ALL: &str = "all";
/// The port a fresh install asks for before falling back to an available one.
/// A busy port falls back to an ephemeral one, and whatever was bound is saved.
pub(super) const DEFAULT_PORT: u16 = 8788;

pub(super) fn reachable(ip: IpAddr) -> bool {
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    match ip {
        IpAddr::V4(ip) => !ip.is_link_local() && ip != Ipv4Addr::BROADCAST,
        // A phone cannot reuse this computer's interface scope for fe80:: URLs.
        IpAddr::V6(ip) => !ip.is_unicast_link_local() && ip.to_ipv4_mapped().is_none(),
    }
}

// Some macOS virtual bridges expose the subnet address itself as an interface.
// It is enumerable but cannot receive a TCP connection from this machine.
fn usable_v4(ip: Ipv4Addr, netmask: Ipv4Addr) -> bool {
    let host_mask = !u32::from(netmask);
    let host = u32::from(ip) & host_mask;
    host_mask <= 1 || (host != 0 && host != host_mask)
}

pub(super) fn addresses() -> Vec<String> {
    let mut ips: Vec<_> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|interface| match &interface.addr {
            if_addrs::IfAddr::V4(address) => usable_v4(address.ip, address.netmask),
            if_addrs::IfAddr::V6(_) => true,
        })
        .map(|interface| interface.ip())
        .filter(|ip| reachable(*ip))
        .collect();
    ips.sort();
    ips.dedup();
    // Prefer the active LAN/VPN route over a Docker bridge when making the
    // pairing QR.
    let primary = primary();
    if let Some(index) = ips.iter().position(|ip| Some(*ip) == primary) {
        let ip = ips.remove(index);
        ips.insert(0, ip);
    }
    ips.into_iter().map(|ip| ip.to_string()).collect()
}

/// The address this computer's default route leaves from, which
/// [`addresses`] puts first: a UDP connect selects the local route without
/// sending a packet. None without a default route.
pub(super) fn primary() -> Option<IpAddr> {
    UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|socket| {
            socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9))?;
            socket.local_addr()
        })
        .ok()
        .map(|address| address.ip())
}

pub(super) fn endpoint(host: &str, port: u16) -> String {
    let ip: IpAddr = host.parse().expect("validated interface address");
    format!("https://{}", SocketAddr::new(ip, port))
}
pub(super) async fn bind(
    host: &str,
    port: u16,
    addresses: &[String],
) -> std::io::Result<tokio::net::TcpListener> {
    if port == 0
        && let Ok(listener) = bind_once(host, DEFAULT_PORT, addresses).await
    {
        return Ok(listener);
    }
    bind_once(host, port, addresses).await
}
async fn bind_once(
    host: &str,
    port: u16,
    addresses: &[String],
) -> std::io::Result<tokio::net::TcpListener> {
    if host != ALL {
        return tokio::net::TcpListener::bind((host, port)).await;
    }
    let dual_stack = || {
        let socket = socket2::Socket::new(
            socket2::Domain::IPV6,
            socket2::Type::STREAM,
            Some(socket2::Protocol::TCP),
        )?;
        socket.set_only_v6(false)?;
        socket.set_reuse_address(true)?;
        socket.set_nonblocking(true)?;
        socket.bind(&SocketAddr::new(Ipv6Addr::UNSPECIFIED.into(), port).into())?;
        socket.listen(128)?;
        tokio::net::TcpListener::from_std(socket.into())
    };
    match dual_stack() {
        Ok(listener) => Ok(listener),
        Err(error) if addresses.iter().any(|host| host.contains(':')) => Err(error),
        Err(_) => tokio::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await,
    }
}

/// A socket the caller bound for a Remote, so a test reaches its desk over
/// loopback and never races another test for a free port. The first start
/// serves on it; a start after a stop binds its address again, because a
/// stopped Remote must refuse connections and only a closed socket does.
pub(super) struct Bound {
    pub(super) address: SocketAddr,
    first: Mutex<Option<std::net::TcpListener>>,
}
impl Bound {
    pub(super) fn new(listener: std::net::TcpListener) -> std::io::Result<Self> {
        listener.set_nonblocking(true)?;
        Ok(Self {
            address: listener.local_addr()?,
            first: Mutex::new(Some(listener)),
        })
    }
    pub(super) async fn listen(&self) -> std::io::Result<tokio::net::TcpListener> {
        let first = lock(&self.first).take();
        match first {
            Some(listener) => tokio::net::TcpListener::from_std(listener),
            None => tokio::net::TcpListener::bind(self.address).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subnet_identifiers_are_not_advertised_as_hosts() {
        let mask = Ipv4Addr::new(255, 255, 255, 0);
        assert!(!usable_v4(Ipv4Addr::new(192, 168, 215, 0), mask));
        assert!(!usable_v4(Ipv4Addr::new(192, 168, 215, 255), mask));
        assert!(usable_v4(Ipv4Addr::new(192, 168, 215, 1), mask));
        assert!(usable_v4(
            Ipv4Addr::new(192, 168, 215, 0),
            Ipv4Addr::new(255, 255, 255, 254)
        ));
        assert!(usable_v4(
            Ipv4Addr::new(192, 168, 215, 0),
            Ipv4Addr::BROADCAST
        ));
    }

    #[test]
    fn advertised_addresses_are_routable_and_ipv6_urls_have_brackets() {
        for host in [
            "127.0.0.1",
            "127.2.3.4",
            "::1",
            "0.0.0.0",
            "::",
            "169.254.2.3",
            "fe80::1234",
            "224.0.0.1",
            "::ffff:127.0.0.1",
        ] {
            assert!(!reachable(host.parse().unwrap()), "{host}");
        }
        for host in ["192.168.1.5", "100.64.1.2", "fd00::42", "2001:db8::1"] {
            assert!(reachable(host.parse().unwrap()), "{host}");
        }
        assert_eq!(endpoint("fd00::42", 52261), "https://[fd00::42]:52261");
        assert_eq!(endpoint("192.168.1.5", 8788), "https://192.168.1.5:8788");
    }
}
