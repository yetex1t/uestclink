//! Gateway addresses and login parameters for each supported campus network.

use crate::config::Kind;
use crate::net::{self, Adapter, Binding};
use crate::status::LinkError;

pub(super) const WIFI_HOST: &str = "wifi.uestc.edu.cn";
pub(super) const WIFI_IP: &str = "10.253.0.213";

pub struct Profile {
    /// Shared by saved settings and translation keys.
    pub id: &'static str,
    pub kind: Kind,
    pub(super) host: &'static str,
    /// Wi-Fi discovers its access controller on the portal page.
    pub(super) ac: &'static str,
    /// Applied only when the username omits its provider.
    pub(super) suffix: &'static str,
}

impl Profile {
    /// The GUI and service must select the route for the same authentication endpoint.
    pub fn binding(&self, cards: &[Adapter], id: &str) -> Result<Binding, LinkError> {
        net::select(cards, self.kind, id, self.portal_ip())
    }

    /// Use the same fixed Wi-Fi address as the HTTP client, independent of DNS.
    pub fn portal_ip(&self) -> std::net::Ipv4Addr {
        let address = match self.kind {
            Kind::Wired => self.host,
            Kind::Wifi => WIFI_IP,
        };
        address.parse().expect("built-in portal IPv4 address")
    }
}

/// Menu order also determines the default profile for each connection type.
pub const PROFILES: [Profile; 5] = [
    Profile {
        id: "main-campus",
        kind: Kind::Wired,
        host: "10.253.0.237",
        ac: "1",
        suffix: "@dx-uestc",
    },
    Profile {
        id: "main-telecom",
        kind: Kind::Wired,
        host: "10.253.0.237",
        ac: "1",
        suffix: "@dx",
    },
    Profile {
        id: "dorm-mobile",
        kind: Kind::Wired,
        host: "10.253.0.235",
        ac: "3",
        suffix: "@cmcc",
    },
    Profile {
        id: "dorm-telecom",
        kind: Kind::Wired,
        host: "10.253.0.235",
        ac: "3",
        suffix: "@dx",
    },
    Profile {
        id: "uestc-wifi",
        kind: Kind::Wifi,
        host: WIFI_HOST,
        ac: "",
        suffix: "",
    },
];
