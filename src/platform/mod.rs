//! Exposes the native implementation selected for the build target.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(windows)]
pub use windows::*;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::*;

// launchd and systemd use the same shutdown signals for a user service.
#[cfg(unix)]
pub fn run_service(kind: crate::config::Kind) -> anyhow::Result<()> {
    use crate::service;
    let settings = read_service(kind)?;
    settings.validate(kind)?;
    service::runtime()?.block_on(async {
        use tokio::signal::unix::{self, SignalKind};
        let mut term = unix::signal(SignalKind::terminate())?;
        service::monitor(settings, async {
            tokio::select! {
                _ = term.recv() => {},
                _ = tokio::signal::ctrl_c() => {},
            }
        })
        .await;
        Ok(())
    })
}
