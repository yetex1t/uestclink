//! Use interface types from SystemConfiguration. Wi-Fi is not always en0,
//! especially on Macs with Thunderbolt docks or USB network adapters.

use super::IDENTIFIER;
use super::routes;
use crate::config::Kind;
use crate::net::{self, Adapter, Route};
use crate::service::CHANGED;
use core_foundation::array::CFArray;
use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::runloop::{CFRunLoop, kCFRunLoopCommonModes};
use core_foundation::string::CFString;
use std::net::Ipv4Addr;
use std::sync::mpsc;
use std::thread;
use system_configuration::dynamic_store::{
    SCDynamicStore, SCDynamicStoreBuilder, SCDynamicStoreCallBackContext,
};
use system_configuration::network_configuration::{self, SCNetworkInterfaceType};

const GLOBAL: &str = "State:/Network/Global/IPv4";

fn property(store: &SCDynamicStore, path: &str, name: &str) -> Option<CFType> {
    let dict = store.get(path)?.downcast_into::<CFDictionary>()?;
    let key = CFString::new(name);
    let value = dict.find(key.as_CFTypeRef())?;
    // SAFETY: The property list owns this CF object. Retain it while the dictionary is alive.
    Some(unsafe { CFType::wrap_under_get_rule(*value) })
}

fn address(store: &SCDynamicStore, id: &str) -> Option<Ipv4Addr> {
    let path = format!("State:/Network/Interface/{id}/IPv4");
    let addresses = property(store, &path, "Addresses")?.downcast_into::<CFArray>()?;
    for entry in &addresses {
        // SAFETY: The live property-list array owns each CF object until we retain it.
        let object = unsafe { CFType::wrap_under_get_rule(*entry) };
        if let Some(text) = object.downcast_into::<CFString>()
            && let Ok(ip) = text.to_string().parse::<Ipv4Addr>()
            && net::usable(ip)
        {
            return Some(ip);
        }
    }
    None
}

pub fn adapters() -> Vec<Adapter> {
    let Some(store) = SCDynamicStoreBuilder::new(IDENTIFIER).build() else {
        return Vec::new();
    };
    let primary = property(&store, GLOBAL, "PrimaryInterface")
        .and_then(CFType::downcast_into::<CFString>)
        .map(|s| s.to_string());
    let mut routes_by_index = routes::ipv4_routes();
    let mut cards = Vec::new();
    for interface in &network_configuration::get_interfaces() {
        let kind = match interface.interface_type() {
            Some(SCNetworkInterfaceType::IEEE80211) => Kind::Wifi,
            Some(SCNetworkInterfaceType::Ethernet) => Kind::Wired,
            _ => continue,
        };
        let Some(bsd) = interface.bsd_name() else {
            continue;
        };
        let id = bsd.to_string();
        let name = interface
            .display_name()
            .map(|s| s.to_string())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| id.clone());
        let ip = address(&store, &id);
        let path = format!("State:/Network/Interface/{id}/Link");
        // Use the address as a fallback when the driver omits link state.
        let up = property(&store, &path, "Active")
            .and_then(CFType::downcast_into::<CFBoolean>)
            .map_or(ip.is_some(), bool::from);
        let mut routes = std::ffi::CString::new(id.as_str())
            .ok()
            // SAFETY: The CString owns the NUL-terminated name through the lookup.
            .map(|name| unsafe { libc::if_nametoindex(name.as_ptr()) })
            .and_then(|index| routes_by_index.remove(&index))
            .unwrap_or_default();
        // Treat the primary interface as a default route so specific campus routes still win.
        if primary.as_ref() == Some(&id) {
            routes.push(Route::default_v4(0));
        }
        cards.push(Adapter {
            routes,
            display_id: id.clone(),
            id,
            name,
            kind,
            up,
            ip,
            physical: Some(true),
        });
    }
    cards.sort_by(|a, b| a.id.cmp(&b.id));
    cards
}

pub struct Watch(CFRunLoop);

impl Drop for Watch {
    fn drop(&mut self) {
        self.0.stop();
    }
}

// Both the GUI worker and the standalone service run on Tokio threads, so
// neither may assume an AppKit main loop exists. Periodic checks remain active
// if configd is temporarily unavailable.
pub fn watch() -> Option<Watch> {
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("network-changes".into())
        .spawn(move || {
            let Some(store) = SCDynamicStoreBuilder::new(IDENTIFIER)
                .callback_context(SCDynamicStoreCallBackContext {
                    callout: |_, _, _: &mut ()| CHANGED.notify_one(),
                    info: (),
                })
                .build()
            else {
                return;
            };
            let keys = CFArray::from_CFTypes(&[CFString::from(GLOBAL)]);
            let patterns = CFArray::from_CFTypes(&[
                CFString::from("State:/Network/Interface/.*/(Link|IPv4|AirPort)"),
                CFString::from("Setup:/Network/Service/.*/Interface"),
            ]);
            if !store.set_notification_keys(&keys, &patterns) {
                return;
            }
            let Some(source) = store.create_run_loop_source() else {
                return;
            };
            let run_loop = CFRunLoop::get_current();
            // SAFETY: Core Foundation exports this immutable mode for the process lifetime.
            let modes = unsafe { kCFRunLoopCommonModes };
            run_loop.add_source(&source, modes);
            // Only start the run loop if the caller can still receive its stop handle.
            if tx.send(Watch(run_loop.clone())).is_ok() {
                CFRunLoop::run_current();
            }
            run_loop.remove_source(&source, modes);
        })
        .ok()?;
    rx.recv().ok()
}
