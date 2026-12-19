//! Enumerates Windows adapters and watches for link, address and route changes.

use crate::config::Kind;
use crate::net::{self, Adapter, Route};
use crate::service::CHANGED;
use std::collections::HashMap;
use std::ffi::{CStr, c_void};
use std::net::Ipv4Addr;
use std::ptr;
use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, HANDLE, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    CancelMibChangeNotify2, FreeMibTable, GAA_FLAG_SKIP_DNS_SERVER, GetAdaptersAddresses,
    GetIfEntry2, GetIpForwardTable2, IP_ADAPTER_ADDRESSES_LH, MIB_IF_ROW2, MIB_IPFORWARD_ROW2,
    MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE, MIB_UNICASTIPADDRESS_ROW, NotifyIpInterfaceChange,
    NotifyRouteChange2, NotifyUnicastIpAddressChange,
};
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::NetworkManagement::WiFi::{
    L2_NOTIFICATION_DATA, WLAN_INTERFACE_INFO, WLAN_NOTIFICATION_SOURCE_ACM, WlanCloseHandle,
    WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WlanRegisterNotification,
    wlan_interface_state_connected,
};
use windows_sys::Win32::Networking::WinSock::{
    AF_INET, AF_UNSPEC, IpDadStatePreferred, SOCKADDR_IN, SOCKET_ADDRESS,
};

pub struct Watch {
    ip: HANDLE,
    address: HANDLE,
    route: HANDLE,
    wlan: HANDLE,
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: Each non-null handle belongs to this watch and is cancelled or closed once.
        unsafe {
            for h in [self.ip, self.address, self.route] {
                if !h.is_null() {
                    CancelMibChangeNotify2(h);
                }
            }
            if !self.wlan.is_null() {
                WlanCloseHandle(self.wlan, ptr::null());
            }
        }
    }
}

pub fn watch() -> Watch {
    // Callbacks reference only the process lifetime notifier, never the window.
    extern "system" fn ip(
        _: *const c_void,
        _: *const MIB_IPINTERFACE_ROW,
        _: MIB_NOTIFICATION_TYPE,
    ) {
        CHANGED.notify_one()
    }
    extern "system" fn address(
        _: *const c_void,
        _: *const MIB_UNICASTIPADDRESS_ROW,
        _: MIB_NOTIFICATION_TYPE,
    ) {
        CHANGED.notify_one()
    }
    extern "system" fn route(
        _: *const c_void,
        _: *const MIB_IPFORWARD_ROW2,
        _: MIB_NOTIFICATION_TYPE,
    ) {
        CHANGED.notify_one()
    }

    /// # Safety
    /// A non-null notification must remain readable until this callback returns.
    unsafe extern "system" fn wlan(info: *mut L2_NOTIFICATION_DATA, _: *mut c_void) {
        // SAFETY: WLAN keeps the notification alive for the duration of the callback.
        if !info.is_null() && matches!(unsafe { (*info).NotificationCode }, 10 | 13 | 14 | 21) {
            CHANGED.notify_one()
        }
    }
    let mut w = Watch {
        ip: ptr::null_mut(),
        address: ptr::null_mut(),
        route: ptr::null_mut(),
        wlan: ptr::null_mut(),
    };
    // SAFETY: Each output slot is writable. The callbacks retain no borrowed state and use
    // only the static notifier after registration.
    unsafe {
        NotifyIpInterfaceChange(AF_UNSPEC, Some(ip), ptr::null(), false, &mut w.ip);
        NotifyUnicastIpAddressChange(AF_INET, Some(address), ptr::null(), false, &mut w.address);
        NotifyRouteChange2(AF_INET, Some(route), ptr::null(), false, &mut w.route);
        if WlanOpenHandle(2, ptr::null(), &mut 0, &mut w.wlan) == 0 {
            WlanRegisterNotification(
                w.wlan,
                WLAN_NOTIFICATION_SOURCE_ACM,
                1,
                Some(wlan),
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
            );
        }
    }
    w
}

/// Returns connected Wi-Fi interfaces, or `None` if WLAN status is unavailable.
fn wireless_links() -> Option<Vec<windows_sys::core::GUID>> {
    // SAFETY: On success the returned list contains dwNumberOfItems entries. Copy the GUIDs
    // before freeing the list with WlanFreeMemory.
    unsafe {
        let mut client = ptr::null_mut();
        if WlanOpenHandle(2, ptr::null(), &mut 0, &mut client) != 0 {
            return None;
        }
        let mut ptr = ptr::null_mut();
        let ret = WlanEnumInterfaces(client, ptr::null(), &mut ptr);
        WlanCloseHandle(client, ptr::null());
        if ret != 0 || ptr.is_null() {
            return None;
        }
        let list = std::slice::from_raw_parts(
            std::ptr::addr_of!((*ptr).InterfaceInfo).cast::<WLAN_INTERFACE_INFO>(),
            (*ptr).dwNumberOfItems as usize,
        );
        let links = list
            .iter()
            .filter(|i| i.isState == wlan_interface_state_connected)
            .map(|i| i.InterfaceGuid)
            .collect();
        WlanFreeMemory(ptr.cast());
        Some(links)
    }
}

/// # Safety
/// The socket address must come from a live adapter buffer.
unsafe fn read_ip(addr: &SOCKET_ADDRESS) -> Option<Ipv4Addr> {
    if addr.lpSockaddr.is_null() || addr.iSockaddrLength < size_of::<SOCKADDR_IN>() as i32 {
        return None;
    }
    // SAFETY: The caller keeps the buffer alive. The checks above cover a full SOCKADDR_IN,
    // and the IPv4 union member is read only for AF_INET.
    unsafe {
        let v = &*addr.lpSockaddr.cast::<SOCKADDR_IN>();
        if v.sin_family != AF_INET {
            return None;
        }
        let ip = Ipv4Addr::from(v.sin_addr.S_un.S_addr.to_ne_bytes());
        net::usable(ip).then_some(ip)
    }
}

/// Keep per-interface routes so a more specific TUN route cannot hide a campus route.
fn ipv4_routes() -> HashMap<u32, Vec<Route>> {
    // SAFETY: A successful IPv4 query returns NumEntries IPv4 rows. Copy the route data
    // before releasing the table with FreeMibTable.
    unsafe {
        let mut table = ptr::null_mut();
        if GetIpForwardTable2(AF_INET, &mut table) != NO_ERROR || table.is_null() {
            return HashMap::new();
        }
        let rows = std::slice::from_raw_parts(
            std::ptr::addr_of!((*table).Table).cast::<MIB_IPFORWARD_ROW2>(),
            (*table).NumEntries as usize,
        );
        let mut routes = HashMap::<_, Vec<Route>>::new();
        for row in rows {
            if row.ValidLifetime == 0 || row.Loopback {
                continue;
            }
            // GetIpForwardTable2 was restricted to AF_INET.
            let prefix = &row.DestinationPrefix;
            let address = prefix.Prefix.Ipv4.sin_addr.S_un.S_addr;
            routes.entry(row.InterfaceIndex).or_default().push(Route {
                network: Ipv4Addr::from(address.to_ne_bytes()),
                prefix: prefix.PrefixLength,
                metric: u64::from(row.Metric),
            });
        }
        FreeMibTable(table.cast());
        routes
    }
}

pub fn adapters() -> Vec<Adapter> {
    let mut bytes = 16 * 1024;
    let mut out = Vec::new();
    let wifi = wireless_links();
    let mut routes_by_index = ipv4_routes();
    // SAFETY: The u64 buffer covers the requested byte count and alignment. After a successful
    // call it remains alive and unmoved while we follow the returned nodes and strings.
    unsafe {
        let mut buf = Vec::<u64>::new();
        let mut cur;
        loop {
            buf.resize((bytes as usize).div_ceil(8), 0);
            cur = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
            let err = GetAdaptersAddresses(
                AF_INET as u32,
                GAA_FLAG_SKIP_DNS_SERVER,
                ptr::null(),
                cur,
                &mut bytes,
            );
            // The adapter list can grow between calls. Retry with the new byte count.
            if err == ERROR_BUFFER_OVERFLOW {
                continue;
            }
            if err != 0 {
                return out;
            }
            break;
        }
        while !cur.is_null() {
            let a = &*cur;
            cur = a.Next;
            let kind = match a.IfType {
                71 => Kind::Wifi,
                6 | 26 | 62 | 69 | 117 => Kind::Wired,
                _ => continue,
            };
            if a.AdapterName.is_null() || a.FriendlyName.is_null() {
                continue;
            }
            // Persist the adapter ID so renaming a connection preserves its binding.
            let id = CStr::from_ptr(a.AdapterName.cast())
                .to_string_lossy()
                .into_owned();
            let mut n = 0;
            while *a.FriendlyName.add(n) != 0 {
                n += 1
            }
            let name = String::from_utf16_lossy(std::slice::from_raw_parts(a.FriendlyName, n));
            let mut row = MIB_IF_ROW2 {
                InterfaceLuid: a.Luid,
                ..Default::default()
            };
            let mut up = a.OperStatus == IfOperStatusUp;
            // A failed hardware lookup leaves this adapter eligible as a last resort.
            let mut physical = None;
            if GetIfEntry2(&mut row) == 0 {
                physical = Some(row.InterfaceAndOperStatusFlags._bitfield & 1 != 0);
                up &= row.MediaConnectState != 2;
                // Check association when WLAN data is available.
                if kind == Kind::Wifi
                    && let Some(links) = &wifi
                {
                    up &= links.iter().any(|id| {
                        id.data1 == row.InterfaceGuid.data1
                            && id.data2 == row.InterfaceGuid.data2
                            && id.data3 == row.InterfaceGuid.data3
                            && id.data4 == row.InterfaceGuid.data4
                    });
                }
            }
            let mut ip = None;
            let mut u = a.FirstUnicastAddress;
            while !u.is_null() {
                // Skip addresses still awaiting duplicate address detection.
                if (*u).DadState == IpDadStatePreferred {
                    ip = read_ip(&(*u).Address);
                    if ip.is_some() {
                        break;
                    }
                }
                u = (*u).Next;
            }
            // Windows adds the interface cost to each route's metric.
            let index = a.Anonymous1.Anonymous.IfIndex;
            let mut routes = routes_by_index.remove(&index).unwrap_or_default();
            for route in &mut routes {
                route.metric += u64::from(a.Ipv4Metric);
            }
            out.push(Adapter {
                id,
                // Show the short index but persist the GUID across reconnects.
                display_id: if index == 0 {
                    String::new()
                } else {
                    index.to_string()
                },
                name,
                kind,
                physical,
                up,
                ip,
                routes,
            });
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

#[test]
fn enumerate_with_notifications() {
    let _watch = watch();
    for card in adapters() {
        assert!(!card.id.is_empty());
        assert!(card.ip.is_none_or(net::usable));
    }
}
