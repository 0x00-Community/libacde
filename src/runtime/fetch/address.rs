use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Space {
    Public,
    Private,
    Local,
}

pub(crate) fn is_loopback_name(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    host == "localhost" || host.ends_with(".localhost")
}

pub(crate) fn space(address: IpAddr) -> Space {
    match address {
        IpAddr::V4(v4) => space_v4(v4),
        IpAddr::V6(v6) => space_v6(v6),
    }
}

pub(crate) fn is_private(address: IpAddr) -> bool {
    space(address) != Space::Public
}

fn space_v4(address: Ipv4Addr) -> Space {
    if address.is_loopback() || address.octets()[0] == 0 {
        Space::Local
    } else if private_v4(address) {
        Space::Private
    } else {
        Space::Public
    }
}

fn private_v4(address: Ipv4Addr) -> bool {
    let [a, b, ..] = address.octets();
    address.is_private()
        || address.is_link_local()
        || address.is_broadcast()
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && address.octets()[2] == 0)
        || (a == 198 && (b == 18 || b == 19))
        || a >= 240
}

fn space_v6(address: Ipv6Addr) -> Space {
    if address.is_loopback() || address.is_unspecified() {
        return Space::Local;
    }
    if let Some(v4) = address.to_ipv4_mapped() {
        return space_v4(v4);
    }
    let segments = address.segments();
    let v4_at = |at: usize| Ipv4Addr::new((segments[at] >> 8) as u8, segments[at] as u8, (segments[at + 1] >> 8) as u8, segments[at + 1] as u8);
    if segments[..6] == [0, 0, 0, 0, 0, 0] || segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return space_v4(v4_at(6));
    }
    if segments[..3] == [0x64, 0xff9b, 1] {
        return space_v4(v4_at(6)).max(Space::Private);
    }
    if segments[0] == 0x2002 {
        return space_v4(v4_at(1));
    }
    if segments[..2] == [0x2001, 0] {
        let client = Ipv4Addr::from(u32::from(v4_at(6)) ^ u32::MAX);
        return space_v4(v4_at(2)).max(space_v4(client));
    }
    let first = segments[0];
    if (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80 || (first & 0xffc0) == 0xfec0 || (first & 0xff00) == 0xff00 {
        Space::Private
    } else {
        Space::Public
    }
}

pub(crate) async fn reachable(target: &crate::runtime::proxy::Target, reach: Space) -> Result<IpAddr, String> {
    let host = target.host.trim_start_matches('[').trim_end_matches(']').to_owned();
    let port = target.port;
    let found: Vec<SocketAddr> = match host.parse::<IpAddr>() {
        Ok(address) => vec![SocketAddr::new(address, port)],
        Err(_) if is_loopback_name(&host) => vec![SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port)],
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
    fn a_v6_address_that_carries_a_v4_one_is_classed_by_that_address() {
        for (address, expected) in [
            ("64:ff9b:1::7f00:1", Space::Local),
            ("64:ff9b:1::c0a8:101", Space::Private),
            ("64:ff9b:1::808:808", Space::Private),
            ("2002:7f00:1::", Space::Local),
            ("2002:7f00:1:2:3:4:5:6", Space::Local),
            ("2002:c0a8:101::1", Space::Private),
            ("2002:a9fe:a9fe::", Space::Private),
            ("2002:808:808::1", Space::Public),
            ("2001:0:4136:e378:8000:63bf:80ff:fffe", Space::Local),
            ("2001:0:4136:e378:8000:63bf:3f57:fefe", Space::Private),
            ("2001:0:4136:e378:8000:63bf:f7f7:f7f7", Space::Public),
            ("2001:0:c0a8:101:8000:63bf:f7f7:f7f7", Space::Private),
        ] {
            assert_eq!(space(address.parse().expect(address)), expected, "{address}");
            assert_eq!(is_private(address.parse().expect(address)), expected != Space::Public, "{address}");
        }
    }

    #[test]
    fn a_localhost_name_reaches_only_this_machine_whatever_the_resolver_says() {
        let target =
            |host: &str| crate::runtime::proxy::Target { host: host.into(), port: 9, secure: false, authority: host.into(), path: "/".into(), pinned: None };
        for host in ["localhost", "LOCALHOST", "app.localhost", "a.b.localhost.", "x.LocalHost"] {
            assert!(is_loopback_name(host), "{host}");
            let reach = |reach: Space| {
                let target = target(host);
                crate::runtime::rt::block_on(async move { reachable(&target, reach).await }).expect("the runtime ran it")
            };
            let found = reach(Space::Local).expect(host);
            assert!(found.is_loopback(), "{host}: {found}");
            assert!(reach(Space::Public).is_err(), "{host}");
        }
        for host in ["localhost.example", "notlocalhost", "localhost.com"] {
            assert!(!is_loopback_name(host), "{host}");
        }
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
