//! Describes service, link, and portal outcomes independently of the desktop UI.

/// State reported by the operating system and the service's login marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceStatus {
    Missing,
    Running,
    /// The service is running, but the gateway rejected its credentials.
    LoginRejected,
    // macOS uses `launchctl list`, which doesn't report these transitions.
    #[cfg(any(windows, target_os = "linux"))]
    Starting,
    #[cfg(any(windows, target_os = "linux"))]
    Stopping,
    Stopped,
}

/// One-byte login status shared by the background service and the desktop.
#[derive(Clone, Copy)]
#[repr(u8)]
pub enum LoginMarker {
    Clear = 0,
    Rejected = 1,
}

/// Reason a connection could not be bound to a single adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkError {
    Missing,
    Unavailable,
    Disconnected,
    NoAddress,
    Ambiguous,
}

/// Result of a portal check or login attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkStatus {
    Online,
    Offline,
    Unreachable,
    RateLimited,
    Rejected,
    /// The gateway replied with an unrecognized or inconclusive status code.
    Unknown,
    MissingAc,
    Unexpected,
}
