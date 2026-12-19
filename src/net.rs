//! Selects an adapter and source IPv4 address for campus network requests.

use crate::config::Kind;
use crate::status::LinkError;
use std::cmp::Reverse;
use std::net::Ipv4Addr;

/// An IPv4 route on one adapter. More specific prefixes win before metric.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Route {
    pub network: Ipv4Addr,
    pub prefix: u8,
    pub metric: u64,
}

impl Route {
    #[cfg(any(test, target_os = "macos"))]
    pub fn default_v4(metric: u64) -> Self {
        Self {
            network: Ipv4Addr::UNSPECIFIED,
            prefix: 0,
            metric,
        }
    }

    #[cfg(unix)]
    pub fn from_mask(network: Ipv4Addr, mask: Ipv4Addr, metric: u64) -> Option<Self> {
        let mask = u32::from(mask);
        // Reject masks with a gap between set bits.
        let prefix = mask.leading_ones();
        (prefix + mask.trailing_zeros() == 32).then_some(Self {
            network,
            prefix: prefix as u8,
            metric,
        })
    }

    fn matches(self, target: Ipv4Addr) -> bool {
        (u32::from(self.network) ^ u32::from(target)).leading_zeros() >= u32::from(self.prefix)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Adapter {
    pub id: String,
    /// Shown in the picker. Only `id` is used for saved bindings.
    pub display_id: String,
    pub name: String,
    pub kind: Kind,
    /// `None` means the platform could not classify the adapter.
    pub physical: Option<bool>,
    pub up: bool,
    pub ip: Option<Ipv4Addr>,
    pub routes: Vec<Route>,
}

/// A probe stays valid only while both the adapter and source IP match.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Binding {
    pub id: String,
    pub ip: Ipv4Addr,
}

pub fn usable(ip: Ipv4Addr) -> bool {
    !ip.is_unspecified() && !ip.is_loopback() && !ip.is_link_local() && !ip.is_broadcast()
}

// Windows GUIDs can differ in case. Unix interface names must match exactly.
pub fn same_id(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// A manual selection remains valid while the adapter is offline.
pub fn find<'a>(all: &'a [Adapter], kind: Kind, id: &str) -> Result<&'a Adapter, LinkError> {
    let mut cards = all.iter().filter(|a| a.kind == kind).peekable();
    cards.peek().ok_or(LinkError::Missing)?;
    cards
        .find(|a| same_id(&a.id, id))
        .ok_or(LinkError::Unavailable)
}

impl Adapter {
    fn route(&self, target: Ipv4Addr) -> Option<(Reverse<u8>, u64)> {
        self.routes
            .iter()
            .filter(|r| r.matches(target))
            .map(|r| (Reverse(r.prefix), r.metric))
            .min()
    }

    fn address(&self) -> Result<Ipv4Addr, LinkError> {
        if !self.up {
            return Err(LinkError::Disconnected);
        }
        self.ip.filter(|&ip| usable(ip)).ok_or(LinkError::NoAddress)
    }
}

/// Manual selection never consults system routes or switches adapters.
pub fn select(
    all: &[Adapter],
    kind: Kind,
    id: &str,
    target: Ipv4Addr,
) -> Result<Binding, LinkError> {
    let (card, ip) = if id.is_empty() {
        automatic(all, kind, target, || portal_source(target))?
    } else {
        let card = find(all, kind, id)?;
        (card, card.address()?)
    };
    Ok(Binding {
        id: card.id.clone(),
        ip,
    })
}

fn automatic(
    all: &[Adapter],
    kind: Kind,
    target: Ipv4Addr,
    source: impl FnOnce() -> Option<Ipv4Addr>,
) -> Result<(&Adapter, Ipv4Addr), LinkError> {
    let mut cards = all
        .iter()
        .filter(|a| a.kind == kind && a.physical != Some(false))
        .peekable();
    cards.peek().ok_or(LinkError::Missing)?;
    // Distinguish a missing adapter, a down link and a link still waiting for IPv4.
    let mut connected = cards.filter(|a| a.up).peekable();
    connected.peek().ok_or(LinkError::Disconnected)?;
    let links = connected.filter_map(|a| a.address().ok().map(|ip| (a, ip)));

    // A tunnel with an unknown device type must not displace usable hardware.
    let physical = links
        .clone()
        .any(|(a, _)| a.physical == Some(true))
        .then_some(true);
    let eligible = links.filter(|(a, _)| a.physical == physical);
    let mut candidates = eligible.clone();
    let first = candidates.next().ok_or(LinkError::NoAddress)?;
    // A single usable link needs no route lookup, even before it has a default route.
    if candidates.next().is_none() {
        return Ok(first);
    }

    // A source shared with a tunnel cannot identify a physical interface.
    if physical == Some(true)
        && let Some(ip) = source()
        && all.iter().filter(|a| a.address() == Ok(ip)).count() == 1
        && let Some(link) = eligible.clone().find(|(_, addr)| *addr == ip)
    {
        return Ok(link);
    }

    // A TUN source is not an adapter candidate. Compare the remaining physical routes.
    let routes = eligible.filter_map(|(a, ip)| a.route(target).map(|rank| (rank, a, ip)));
    let best = routes
        .clone()
        .map(|(rank, _, _)| rank)
        .min()
        .ok_or(LinkError::Ambiguous)?;
    // Enumeration order can change on hotplug. Leave equal routes unresolved.
    let mut matches = routes.filter(|(rank, _, _)| *rank == best);
    match (matches.next(), matches.next()) {
        (Some((_, card, ip)), None) => Ok((card, ip)),
        _ => Err(LinkError::Ambiguous),
    }
}

/// Query the portal's local source address without sending any datagrams.
fn portal_source(target: Ipv4Addr) -> Option<Ipv4Addr> {
    use std::net::{IpAddr, UdpSocket};
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((target, 80)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) => Some(ip),
        IpAddr::V6(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const TARGET: Ipv4Addr = Ipv4Addr::new(10, 253, 0, 237);

    fn select(all: &[Adapter], kind: Kind, id: &str) -> Result<Binding, LinkError> {
        super::select(all, kind, id, TARGET)
    }

    fn adapter(kind: Kind, id: &str) -> Adapter {
        Adapter {
            id: id.into(),
            display_id: id.into(),
            name: id.into(),
            kind,
            physical: Some(true),
            up: false,
            ip: None,
            routes: vec![],
        }
    }

    #[test]
    fn automatic_selection_waits_for_a_usable_link() {
        for kind in Kind::ALL {
            let mut cards = ["en1", "en2", "en3", "en4"].map(|id| adapter(kind, id));
            assert_eq!(select(&cards, kind, ""), Err(LinkError::Disconnected));
            assert_eq!(select(&cards[..1], kind, ""), Err(LinkError::Disconnected));

            cards[3].up = true;
            assert_eq!(select(&cards, kind, ""), Err(LinkError::NoAddress));

            cards[3].ip = Some([192, 0, 2, 4].into());
            assert_eq!(select(&cards, kind, "").unwrap().id, "en4");
            assert_eq!(select(&cards, kind, "en3"), Err(LinkError::Disconnected));

            cards[2].up = true;
            cards[2].ip = Some([192, 0, 2, 3].into());
            assert_eq!(select(&cards, kind, ""), Err(LinkError::Ambiguous));
            cards[2].routes = vec![Route::default_v4(0)];
            assert_eq!(select(&cards, kind, "").unwrap().id, "en3");
            assert_eq!(select(&cards, kind, "en4").unwrap().id, "en4");
            cards[3].routes = vec![Route::default_v4(100)];
            assert_eq!(select(&cards, kind, "").unwrap().id, "en3");
            cards[2].routes = vec![Route::default_v4(200)];
            assert_eq!(select(&cards, kind, "").unwrap().id, "en4");
            assert_eq!(select(&cards, kind, "en3").unwrap().id, "en3");
            cards[3].up = false;
            assert_eq!(select(&cards, kind, "").unwrap().id, "en3");
        }
    }

    #[test]
    fn tunnel_source_falls_back_to_physical_portal_routes() {
        for kind in Kind::ALL {
            let mut cards = ["internet", "campus", "tun0"].map(|id| adapter(kind, id));
            for (i, card) in cards.iter_mut().enumerate() {
                card.up = true;
                card.ip = Some([192, 0, 2, i as u8 + 1].into());
            }
            cards[0].routes = vec![
                Route::default_v4(1),
                Route {
                    network: Ipv4Addr::new(10, 0, 0, 0),
                    prefix: 8,
                    metric: 1,
                },
            ];
            cards[1].routes = vec![Route {
                network: Ipv4Addr::new(10, 253, 0, 0),
                prefix: 24,
                metric: 500,
            }];
            cards[2].physical = Some(false);
            cards[2].routes = vec![Route {
                network: TARGET,
                prefix: 32,
                metric: 0,
            }];
            let tunnel = cards[2].ip;
            for last in [213, 235, 237] {
                let target = Ipv4Addr::new(10, 253, 0, last);
                let (card, _) = automatic(&cards, kind, target, || tunnel).unwrap();
                assert_eq!(card.id, "campus");
            }
            assert_eq!(select(&cards, kind, "internet").unwrap().id, "internet");
            cards[0].routes.push(Route {
                network: TARGET,
                prefix: 32,
                metric: 900,
            });
            let choose = |target| {
                automatic(&cards, kind, target, || tunnel)
                    .unwrap()
                    .0
                    .id
                    .as_str()
            };
            assert_eq!(choose(TARGET), "internet");
            assert_eq!(choose(Ipv4Addr::new(10, 253, 0, 235)), "campus");
        }
    }

    #[test]
    fn a_tunnel_cannot_resolve_an_ambiguous_physical_route() {
        let kind = Kind::Wired;
        let mut cards = ["a", "b", "tun0"].map(|id| adapter(kind, id));
        for (i, card) in cards.iter_mut().enumerate() {
            card.up = true;
            card.ip = Some([192, 0, 2, i as u8 + 1].into());
            card.routes = vec![Route::default_v4(20)];
        }
        cards[2].physical = Some(false);
        for tunnel_ip in [cards[2].ip, cards[0].ip] {
            cards[2].ip = tunnel_ip;
            assert_eq!(
                automatic(&cards, kind, TARGET, || tunnel_ip),
                Err(LinkError::Ambiguous)
            );
        }
    }

    #[test]
    fn equal_cost_routes_require_a_unique_source_match() {
        for kind in Kind::ALL {
            let mut cards = ["a", "b", "c"].map(|id| adapter(kind, id));
            for (i, card) in cards.iter_mut().enumerate() {
                card.up = true;
                card.ip = Some([192, 0, 2, i as u8 + 1].into());
                card.routes = vec![Route::default_v4(10)];
            }
            cards[0].routes = vec![Route::default_v4(20)];
            assert_eq!(
                automatic(&cards, kind, TARGET, || cards[2].ip)
                    .unwrap()
                    .0
                    .id,
                "c"
            );
            assert_eq!(
                automatic(&cards, kind, TARGET, || cards[0].ip)
                    .unwrap()
                    .0
                    .id,
                "a"
            );
            assert_eq!(
                automatic(&cards, kind, TARGET, || None),
                Err(LinkError::Ambiguous)
            );
            cards[1].ip = cards[2].ip;
            assert_eq!(
                automatic(&cards, kind, TARGET, || cards[2].ip),
                Err(LinkError::Ambiguous)
            );
        }
    }

    #[test]
    fn unclassified_links_are_used_only_when_hardware_is_offline() {
        for kind in Kind::ALL {
            let mut cards = ["lan", "usb", "virtual"].map(|id| adapter(kind, id));
            for (i, card) in cards.iter_mut().enumerate() {
                card.up = true;
                card.ip = Some([192, 0, 2, i as u8 + 1].into());
                card.routes = vec![Route::default_v4([100, 10, 1][i])];
            }
            cards[1].physical = None;
            cards[2].physical = Some(false);
            assert_eq!(select(&cards, kind, "").unwrap().id, "lan");
            assert_eq!(select(&cards, kind, "lan").unwrap().id, "lan");
            cards[1].up = false;
            assert_eq!(select(&cards, kind, "").unwrap().id, "lan");
            cards[0].up = false;
            cards[1].up = true;
            cards[1].ip = None;
            assert_eq!(select(&cards, kind, ""), Err(LinkError::NoAddress));
            cards[1].ip = Some([192, 0, 2, 2].into());
            cards.reverse();
            assert_eq!(select(&cards, kind, "").unwrap().id, "usb");
        }
    }

    #[test]
    fn automatic_selection_skips_virtual_adapters() {
        for kind in Kind::ALL {
            let mut cards = ["a", "b"].map(|id| adapter(kind, id));
            for card in &mut cards {
                card.up = true;
                card.ip = Some([192, 0, 2, 1].into());
                card.physical = Some(false);
            }
            assert_eq!(select(&cards, kind, ""), Err(LinkError::Missing));
            assert_eq!(select(&cards, kind, "b").unwrap().id, "b");

            cards[0].physical = None;
            assert_eq!(select(&cards, kind, "").unwrap().id, "a");
            cards[1].physical = Some(true);
            assert_eq!(select(&cards, kind, "").unwrap().id, "b");
            cards[1].ip = Some([169, 254, 1, 1].into());
            assert_eq!(select(&cards, kind, "").unwrap().id, "a");
        }
    }

    #[test]
    fn automatic_selection_keeps_connection_types_separate() {
        let mut cards = [adapter(Kind::Wired, "en1"), adapter(Kind::Wifi, "en0")];
        cards[0].up = true;
        cards[0].ip = Some([192, 0, 2, 1].into());
        cards[0].routes = vec![Route::default_v4(0)];
        assert_eq!(select(&cards, Kind::Wifi, ""), Err(LinkError::Disconnected));
        assert_eq!(select(&cards, Kind::Wired, "").unwrap().id, "en1");
        assert_eq!(
            select(&cards, Kind::Wifi, "en1"),
            Err(LinkError::Unavailable)
        );
        assert_eq!(select(&cards[..1], Kind::Wifi, ""), Err(LinkError::Missing));
    }
}
