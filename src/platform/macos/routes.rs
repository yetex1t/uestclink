//! Reads IPv4 routes, including scoped routes hidden behind a tunnel.

use crate::net::Route;
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::ptr;

pub(super) fn ipv4_routes() -> HashMap<u32, Vec<Route>> {
    let mut routes = HashMap::<_, Vec<Route>>::new();
    let mut mib = [
        libc::CTL_NET,
        libc::PF_ROUTE,
        0,
        libc::AF_INET,
        libc::NET_RT_DUMP2,
        0,
    ];
    let mut len = 0;
    // The table can grow between the size query and the actual read.
    let mut bytes = Vec::<u8>::new();
    for _ in 0..2 {
        // SAFETY: The MIB lives through both calls. A null buffer queries the size, then the
        // second call receives exactly that many writable bytes.
        let mut read = |buf, size| unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as _,
                buf,
                size,
                ptr::null_mut(),
                0,
            )
        };
        if read(ptr::null_mut(), &mut len) != 0 || len == 0 {
            return routes;
        }
        bytes.resize(len, 0);
        if read(bytes.as_mut_ptr().cast(), &mut len) == 0 {
            bytes.truncate(len);
            break;
        }
        bytes.clear();
    }
    let mut rest = bytes.as_slice();
    while rest.len() >= size_of::<libc::rt_msghdr2>() {
        // SAFETY: The length check covers the entire integer header. Route records may be unaligned.
        let header = unsafe { rest.as_ptr().cast::<libc::rt_msghdr2>().read_unaligned() };
        let len = usize::from(header.rtm_msglen);
        if len < size_of::<libc::rt_msghdr2>() || len > rest.len() {
            break;
        }
        let addresses = &rest[size_of::<libc::rt_msghdr2>()..len];
        if let Some(route) = parse_route(header.rtm_flags, header.rtm_addrs, addresses) {
            routes
                .entry(u32::from(header.rtm_index))
                .or_default()
                .push(route);
        }
        rest = &rest[len..];
    }
    routes
}

// Darwin rounds each sockaddr up to a 32-bit boundary, including an empty mask.
fn sockaddr<'a>(bytes: &mut &'a [u8]) -> Option<&'a [u8]> {
    let len = usize::from(*bytes.first()?);
    let addr = bytes.get(..len)?;
    *bytes = bytes.get(len.max(1).next_multiple_of(4)..)?;
    Some(addr)
}

fn parse_route(flags: i32, fields: i32, mut bytes: &[u8]) -> Option<Route> {
    if flags & libc::RTF_UP == 0
        || flags & (libc::RTF_REJECT | libc::RTF_BLACKHOLE | libc::RTF_LLINFO | libc::RTF_WASCLONED)
            != 0
        || fields & libc::RTA_DST == 0
    {
        return None;
    }
    let dst = sockaddr(&mut bytes)?;
    if dst.get(1).copied()? != libc::AF_INET as u8 {
        return None;
    }
    let network = Ipv4Addr::new(*dst.get(4)?, *dst.get(5)?, *dst.get(6)?, *dst.get(7)?);
    // For equal prefixes, prefer routes that do not require an interface scope.
    let metric = u64::from(flags & libc::RTF_IFSCOPE != 0);
    if flags & libc::RTF_HOST != 0 {
        return Some(Route {
            network,
            prefix: 32,
            metric,
        });
    }
    // Optional addresses appear in flag order. Advance past the gateway to read the mask.
    if fields & libc::RTA_GATEWAY != 0 {
        sockaddr(&mut bytes)?;
    }
    if fields & libc::RTA_NETMASK == 0 {
        return network
            .is_unspecified()
            .then_some(Route::default_v4(metric));
    }
    // The kernel omits trailing zero bytes from IPv4 masks.
    let mask = sockaddr(&mut bytes)?;
    let mut octets = [0; 4];
    for (dest, src) in octets.iter_mut().zip(mask.iter().skip(4)) {
        *dest = *src;
    }
    Route::from_mask(network, octets.into(), metric)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_routes_handle_compact_masks_and_truncated_records() {
        let fields = libc::RTA_DST | libc::RTA_GATEWAY | libc::RTA_NETMASK;
        let flags = libc::RTF_UP | libc::RTF_IFSCOPE;
        let bytes = [
            16, 2, 0, 0, 10, 253, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 18, 0, 0, 0, 0, 0, 0, 7, 0, 0,
            0, 255, 255, 255, 0,
        ];
        let route = parse_route(flags, fields, &bytes).unwrap();
        assert_eq!(route.network, Ipv4Addr::new(10, 253, 0, 0));
        assert_eq!((route.prefix, route.metric), (24, 1));
        assert_eq!(parse_route(flags | libc::RTF_REJECT, fields, &bytes), None);
        for len in 0..bytes.len() {
            assert_eq!(parse_route(flags, fields, &bytes[..len]), None);
        }
    }
}
