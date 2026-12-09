use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Space {
    Public,
    Private,
    Local,
}

pub(crate) fn space(address: IpAddr) -> Space {
    let v4 = match address {
        IpAddr::V4(v4) => Some(v4),
        IpAddr::V6(v6) => v6.to_ipv4_mapped().or_else(|| {
            let segments = v6.segments();
            (segments[..6] == [0, 0, 0, 0, 0, 0] || segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0])
                .then(|| Ipv4Addr::new((segments[6] >> 8) as u8, segments[6] as u8, (segments[7] >> 8) as u8, segments[7] as u8))
        }),
    };
    let local = match (address, v4) {
        (IpAddr::V6(v6), _) if v6.is_loopback() || v6.is_unspecified() => true,
        (_, Some(v4)) => v4.is_loopback() || v4.octets()[0] == 0,
        _ => false,
    };
    if local {
        Space::Local
    } else if is_private(address) {
        Space::Private
    } else {
        Space::Public
    }
}

pub(crate) fn is_private(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => private_v4(v4),
        IpAddr::V6(v6) => private_v6(v6),
    }
}

fn private_v4(address: Ipv4Addr) -> bool {
    let [a, b, ..] = address.octets();
    address.is_loopback()
        || address.is_private()
        || address.is_link_local()
        || address.is_unspecified()
        || address.is_broadcast()
        || a == 0
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && address.octets()[2] == 0)
        || (a == 198 && (b == 18 || b == 19))
        || a >= 240
}

fn private_v6(address: Ipv6Addr) -> bool {
    if let Some(v4) = address.to_ipv4_mapped() {
        return private_v4(v4);
    }
    let segments = address.segments();
    let embedded = || Ipv4Addr::new((segments[6] >> 8) as u8, segments[6] as u8, (segments[7] >> 8) as u8, segments[7] as u8);
    if segments[..6] == [0, 0, 0, 0, 0, 0] || segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return address.is_unspecified() || address.is_loopback() || private_v4(embedded());
    }
    let first = segments[0];
    (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80 || (first & 0xffc0) == 0xfec0 || (first & 0xff00) == 0xff00
}

pub(crate) async fn reachable(target: &crate::runtime::proxy::Target, reach: Space) -> Result<IpAddr, String> {
    let host = target.host.trim_start_matches('[').trim_end_matches(']').to_owned();
    let port = target.port;
    let found: Vec<SocketAddr> = match host.parse::<IpAddr>() {
        Ok(address) => vec![SocketAddr::new(address, port)],
        Err(_) => {
            let name = host.clone();
            crate::runtime::rt::blocking(move || (name.as_str(), port).to_socket_addrs().map(Iterator::collect::<Vec<_>>))
                .await
                .map_err(|error| format!("cannot look up {host}: {error}"))?
                .map_err(|error| format!("cannot look up {host}: {error}"))?
        }
    };
    if found.is_empty() {
        return Err(format!("{host} has no address"));
    }
    if let Some(closer) = found.iter().find(|address| space(address.ip()) > reach) {
        return Err(format!("{host} is {}, an address of a {:?} network that a {reach:?} document may not reach", closer.ip(), space(closer.ip())));
    }
    Ok(found[0].ip())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_machine_is_local_the_lan_private_and_the_rest_public() {
        for address in ["127.0.0.1", "127.9.9.9", "0.0.0.0", "::1", "::", "::ffff:127.0.0.1", "64:ff9b::7f00:1", "::7f00:1"] {
            assert_eq!(space(address.parse().expect(address)), Space::Local, "{address}");
        }
        for address in ["10.1.2.3", "192.168.1.5", "172.16.0.1", "169.254.169.254", "fd12::1", "fe80::1", "::ffff:192.168.0.1"] {
            assert_eq!(space(address.parse().expect(address)), Space::Private, "{address}");
        }
        for address in ["8.8.8.8", "2606:2800:220:1::1", "::ffff:8.8.8.8"] {
            assert_eq!(space(address.parse().expect(address)), Space::Public, "{address}");
        }
        assert!(Space::Public < Space::Private && Space::Private < Space::Local);
    }

    #[test]
    fn private_networks_and_this_machine_are_private() {
        let private = [
            "127.0.0.1",
            "127.255.0.9",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.5",
            "169.254.169.254",
            "0.0.0.0",
            "100.64.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:169.254.169.254",
            "64:ff9b::7f00:1",
            "::7f00:1",
        ];
        for address in private {
            assert!(is_private(address.parse().expect(address)), "{address}");
        }
        for address in ["93.184.216.34", "8.8.8.8", "172.32.0.1", "100.128.0.1", "2606:2800:220:1::1", "::ffff:8.8.8.8", "64:ff9b::808:808"] {
            assert!(!is_private(address.parse().expect(address)), "{address}");
        }
    }
}
