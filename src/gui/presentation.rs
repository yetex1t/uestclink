//! Maps platform and gateway results to UI states and translation keys.

use crate::config::Kind;
use crate::i18n::TEXTS;
use crate::net::Adapter;
use crate::service::Action;
use crate::status::{self, LinkError, ServiceStatus};

/// Shows the display ID once, even when the system name already includes it.
pub(super) fn adapter_label(lang: i32, adapter: &Adapter) -> String {
    let id = adapter.display_id.as_str();
    let name = match (adapter.name.trim(), adapter.kind) {
        ("", Kind::Wired) => TEXTS.get(lang, "adapter.ethernet"),
        ("", Kind::Wifi) => TEXTS.get(lang, "adapter.wifi"),
        (name, _) => name,
    };
    if id.is_empty() || name == id {
        return name.to_owned();
    }
    // Normalize identifiers already supplied by the OS, such as "Ethernet(en3)".
    let suffix = format!("({id})");
    let wide_suffix = format!("（{id}）");
    let mut base = name;
    while let Some(prefix) = base
        .strip_suffix(&suffix)
        .or_else(|| base.strip_suffix(&wide_suffix))
    {
        base = prefix.trim_end();
    }
    if base.is_empty() || base == id {
        return id.to_owned();
    }
    // Preserve an identifier embedded in a longer system name.
    if base.contains(&suffix) || base.contains(&wide_suffix) {
        return base.to_owned();
    }
    format!("{base} {suffix}")
}

impl NetworkStatus {
    pub(super) fn from_link(error: LinkError, kind: Kind) -> Self {
        match (error, kind) {
            (LinkError::Missing, Kind::Wifi) => Self::NoWifiAdapter,
            (LinkError::Missing, Kind::Wired) => Self::NoWiredAdapter,
            (LinkError::Unavailable, Kind::Wifi) => Self::WifiAdapterUnavailable,
            (LinkError::Unavailable, Kind::Wired) => Self::WiredAdapterUnavailable,
            (LinkError::Disconnected, Kind::Wifi) => Self::WifiDisconnected,
            (LinkError::Disconnected, Kind::Wired) => Self::CableDisconnected,
            (LinkError::NoAddress, Kind::Wifi) => Self::WifiNoAddress,
            (LinkError::NoAddress, Kind::Wired) => Self::WiredNoAddress,
            (LinkError::Ambiguous, _) => Self::SelectAdapter,
        }
    }

    pub(super) fn from_portal(state: status::NetworkStatus, kind: Kind) -> Self {
        use status::NetworkStatus::*;
        match state {
            Online => Self::Authenticated,
            Offline => Self::Unauthenticated,
            Rejected => Self::Rejected,
            Unknown => Self::UnknownResponse,
            RateLimited => Self::RateLimited,
            MissingAc => Self::WifiParams,
            Unreachable if kind == Kind::Wifi => Self::WifiGatewayUnreachable,
            Unreachable => Self::GatewayUnreachable,
            Unexpected if kind == Kind::Wifi => Self::WifiUnsupported,
            Unexpected => Self::GatewayError,
        }
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::CheckingNetwork => "status.checkingNetwork",
            Self::CheckFailed => "status.networkCheckFailed",
            Self::Authenticated => "status.authenticated",
            Self::Unauthenticated => "status.unauthenticated",
            Self::Rejected => "status.rejected",
            Self::UnknownResponse => "status.unknownResponse",
            Self::RateLimited => "status.rateLimited",
            Self::WifiParams => "status.wifiParams",
            Self::WifiGatewayUnreachable => "status.wifiGatewayUnreachable",
            Self::GatewayUnreachable => "status.gatewayUnreachable",
            Self::WifiUnsupported => "status.wifiUnsupported",
            Self::GatewayError => "status.gatewayError",
            Self::NoWifiAdapter => "status.noWifiAdapter",
            Self::NoWiredAdapter => "status.noWiredAdapter",
            Self::WifiAdapterUnavailable => "status.wifiAdapterUnavailable",
            Self::WiredAdapterUnavailable => "status.wiredAdapterUnavailable",
            Self::WifiDisconnected => "status.wifiDisconnected",
            Self::CableDisconnected => "status.cableDisconnected",
            Self::WifiNoAddress => "status.wifiNoAddress",
            Self::WiredNoAddress => "status.wiredNoAddress",
            Self::SelectAdapter => "status.selectAdapter",
        }
    }
}

impl ServiceState {
    pub(super) fn key(self) -> &'static str {
        use ServiceStatus::*;
        match self {
            Self::Checking => "status.checking",
            Self::Reported(Missing) => "status.missing",
            Self::Reported(Running) => "status.running",
            Self::Reported(LoginRejected) => "status.loginRejected",
            #[cfg(any(windows, target_os = "linux"))]
            Self::Reported(Starting) => "status.starting",
            #[cfg(any(windows, target_os = "linux"))]
            Self::Reported(Stopping) => "status.stopping",
            Self::Reported(Stopped) => "status.stopped",
            Self::ServiceError => "status.serviceError",
            Self::Changing(Action::Create) => "service.creating",
            Self::Changing(Action::Delete) => "service.deleting",
            Self::Changing(Action::Reset) => "service.resetting",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use status::NetworkStatus::{Rejected, Unknown};

    #[test]
    fn distinguish_gateway_and_link_failures() {
        assert_eq!(
            NetworkStatus::from_portal(Unknown, Kind::Wifi),
            NetworkStatus::UnknownResponse
        );
        assert_eq!(
            NetworkStatus::from_portal(Rejected, Kind::Wired),
            NetworkStatus::Rejected
        );
        assert_eq!(
            NetworkStatus::from_link(LinkError::NoAddress, Kind::Wired),
            NetworkStatus::WiredNoAddress
        );
        assert_eq!(
            NetworkStatus::from_link(LinkError::Missing, Kind::Wifi),
            NetworkStatus::NoWifiAdapter
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum NetworkStatus {
    #[default]
    CheckingNetwork,
    CheckFailed,
    Authenticated,
    Unauthenticated,
    Rejected,
    UnknownResponse,
    RateLimited,
    WifiParams,
    WifiGatewayUnreachable,
    GatewayUnreachable,
    WifiUnsupported,
    GatewayError,
    NoWifiAdapter,
    NoWiredAdapter,
    WifiAdapterUnavailable,
    WiredAdapterUnavailable,
    WifiDisconnected,
    CableDisconnected,
    WifiNoAddress,
    WiredNoAddress,
    SelectAdapter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum ServiceState {
    #[default]
    Checking,
    Reported(ServiceStatus),
    ServiceError,
    Changing(Action),
}
