//! Enumerates Linux interfaces and listens for address and link changes.

use crate::config::Kind;
use crate::net::{self, Adapter, Route};
use crate::service;
use std::ffi::CStr;
use std::fs;
use std::net::Ipv4Addr;
use std::path::Path;

/// /proc/net/route stores IPv4 addresses in native byte order.
fn parse_route(line: &str) -> Option<(&str, Route)> {
    let ip = |s| {
        u32::from_str_radix(s, 16)
            .ok()
            .map(|n| Ipv4Addr::from(n.to_ne_bytes()))
    };
    let mut fields = line.split_whitespace();
    let name = fields.next()?;
    let network = ip(fields.next()?)?;
    // Skip the gateway column. Only the destination and mask determine a match.
    let flags = u16::from_str_radix(fields.nth(1)?, 16).ok()?;
    if flags & libc::RTF_UP == 0 || flags & libc::RTF_REJECT != 0 {
        return None;
    }
    let metric = fields.nth(2)?.parse().ok()?;
    let mask = ip(fields.next()?)?;
    Some((name, Route::from_mask(network, mask, metric)?))
}

pub fn adapters() -> Vec<Adapter> {
    let table = fs::read_to_string("/proc/net/route").unwrap_or_default();
    let mut routes = std::collections::HashMap::<_, Vec<Route>>::new();
    for (id, route) in table.lines().filter_map(parse_route) {
        routes.entry(id).or_default().push(route);
    }
    let mut cards: Vec<Adapter> = Vec::new();
    // Interface rows let us list unplugged adapters even when they have no address.
    // SAFETY: getifaddrs owns the nodes and names until freeifaddrs. Only non-null AF_INET
    // addresses are read as sockaddr_in.
    unsafe {
        let mut first = std::ptr::null_mut();
        if libc::getifaddrs(&mut first) != 0 {
            return cards;
        }
        let mut addr = first;
        while !addr.is_null() {
            let item = &*addr;
            addr = item.ifa_next;
            if item.ifa_flags & libc::IFF_LOOPBACK as u32 != 0 || item.ifa_name.is_null() {
                continue;
            }
            let name = CStr::from_ptr(item.ifa_name).to_string_lossy();
            let path = Path::new("/sys/class/net").join(name.as_ref());
            // Merge link and address records by interface name regardless of arrival order.
            let pos = cards.iter().position(|a| a.id == name);
            let a = if let Some(i) = pos {
                &mut cards[i]
            } else {
                if fs::read_to_string(path.join("type"))
                    .unwrap_or_default()
                    .trim()
                    != "1"
                {
                    continue;
                }
                // Both wired and Wi-Fi devices can report Ethernet type 1.
                let wifi = path.join("wireless").exists() || path.join("phy80211").exists();
                cards.push(Adapter {
                    id: name.to_string(),
                    display_id: name.to_string(),
                    // The picker localizes the adapter type when no friendly name is available.
                    name: String::new(),
                    kind: if wifi { Kind::Wifi } else { Kind::Wired },
                    up: item.ifa_flags & libc::IFF_RUNNING as u32 != 0,
                    physical: Some(path.join("device").exists()),
                    ip: None,
                    routes: routes.remove(name.as_ref()).unwrap_or_default(),
                });
                cards.last_mut().expect("an adapter was just inserted")
            };
            if !item.ifa_addr.is_null() && (*item.ifa_addr).sa_family as i32 == libc::AF_INET {
                let raw = &*item.ifa_addr.cast::<libc::sockaddr_in>();
                let ip = Ipv4Addr::from(raw.sin_addr.s_addr.to_ne_bytes());
                if net::usable(ip) && a.ip.is_none() {
                    a.ip = Some(ip)
                }
            }
        }
        libc::freeifaddrs(first);
    }
    cards.sort_by(|a, b| a.id.cmp(&b.id));
    cards
}

#[test]
fn parses_network_host_and_default_routes() {
    let network = u32::from_ne_bytes([10, 253, 0, 0]);
    let mask = u32::from_ne_bytes([255, 255, 255, 0]);
    let row = format!("eth0 {network:08X} 00000000 0001 0 0 50 {mask:08X}");
    let (_, route) = parse_route(&row).unwrap();
    assert_eq!(route.network, Ipv4Addr::new(10, 253, 0, 0));
    assert_eq!((route.prefix, route.metric), (24, 50));
    assert_eq!(
        parse_route("eth0 ED00FD0A 010200C0 0007 0 0 1 FFFFFFFF")
            .unwrap()
            .1
            .prefix,
        32
    );
    assert_eq!(
        parse_route("eth1 00000000 00000000 0001 0 0 0 00000000"),
        Some(("eth1", Route::default_v4(0)))
    );
    for row in [
        "eth0 00000000 010200C0 0201 0 0 1 00000000",
        "eth0 00000000 010200C0 0002 0 0 1 00000000",
        "eth0 00000000 010200C0 0003 0 0 bad 00000000",
        "Iface Destination Gateway Flags RefCnt Use Metric Mask",
    ] {
        assert_eq!(parse_route(row), None);
    }
}

pub fn watch() -> std::thread::JoinHandle<()> {
    // One listener per process. Periodic checks remain active if netlink is unavailable.
    // SAFETY: This thread owns the socket until close. Zero is valid for sockaddr_nl fields,
    // and bind and recv use the sizes of their respective live buffers.
    std::thread::spawn(|| unsafe {
        let fd = libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC,
            libc::NETLINK_ROUTE,
        );
        if fd < 0 {
            return;
        }
        let mut addr: libc::sockaddr_nl = std::mem::zeroed();
        addr.nl_family = libc::AF_NETLINK as _;
        addr.nl_groups =
            (libc::RTMGRP_LINK | libc::RTMGRP_IPV4_IFADDR | libc::RTMGRP_IPV4_ROUTE) as _;
        if libc::bind(
            fd,
            (&addr as *const libc::sockaddr_nl).cast(),
            size_of::<libc::sockaddr_nl>() as _,
        ) == 0
        {
            let mut buf = [0u8; 8192];
            // Each notification triggers a fresh snapshot, so the payload can be discarded.
            while libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), 0) > 0 {
                service::CHANGED.notify_one();
            }
        }
        libc::close(fd);
    })
}
