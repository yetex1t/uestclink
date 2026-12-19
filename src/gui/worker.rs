//! Runs cancellable connectivity checks off the UI thread.

use super::{Event, NetworkStatus};
use crate::net::Binding;
use crate::portal::{self, Profile};
use crate::{platform, service};
use anyhow::Result;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::watch;

/// GUI probes use the selected link and profile without credentials.
pub(super) struct Probe {
    pub link: Binding,
    pub profile: &'static Profile,
}

/// An offline snapshot cancels the current probe.
pub(super) type Request = Option<Arc<Probe>>;

async fn refresh_on_change(events: &UnboundedSender<Event>) {
    loop {
        service::CHANGED.notified().await;
        // Let route updates settle without delaying cancellation of a pending probe.
        tokio::time::sleep(Duration::from_millis(150)).await;
        if events.send(Event::Refresh).is_err() {
            return;
        }
    }
}

/// Coalesces rapid selection changes so only the latest request needs a probe.
async fn run_probes(events: &UnboundedSender<Event>, mut rx: watch::Receiver<Request>) {
    loop {
        // Drop the watch lock before awaiting a response so the UI can replace the link.
        let request = rx.borrow_and_update().clone();
        let check = async {
            if let Some(probe) = request {
                let result = portal::probe(&probe.link, probe.profile, None).await;
                let state = NetworkStatus::from_portal(result, probe.profile.kind);
                let _ = events.send(Event::Probed(probe, state));
            }
        };
        // A new selection cancels the check. A completed check waits for the next refresh.
        let changed = tokio::select! {
            changed = rx.changed() => changed,
            _ = check => rx.changed().await,
        };
        if changed.is_err() {
            return;
        }
    }
}

pub(super) fn start(events: UnboundedSender<Event>, rx: watch::Receiver<Request>) -> Result<()> {
    let rt = service::runtime()?;
    std::thread::spawn(move || {
        // Keep callbacks registered until the desktop drops its request channel.
        let _watch = platform::watch();
        rt.block_on(async {
            tokio::select! {
                _ = refresh_on_change(&events) => {}
                _ = run_probes(&events, rx) => {}
            }
        })
    });
    Ok(())
}

#[tokio::test]
async fn worker_checks_the_latest_request_and_stops_when_the_form_closes() {
    use tokio::sync::mpsc;
    use tokio::time;

    // Invalid bindings fail before opening a connection to the campus network.
    let probe = || {
        Arc::new(Probe {
            link: Binding {
                id: String::new(),
                ip: std::net::Ipv4Addr::UNSPECIFIED,
            },
            profile: &portal::PROFILES[0],
        })
    };
    let (tx, rx) = watch::channel(None);
    let (events, mut results) = mpsc::unbounded_channel();
    let current = probe();
    tx.send_replace(Some(probe()));
    tx.send_replace(None);
    tx.send_replace(Some(current.clone()));
    let worker = tokio::spawn(async move { run_probes(&events, rx).await });
    let limit = Duration::from_secs(5);
    let event = time::timeout(limit, results.recv()).await.unwrap();
    assert!(matches!(event, Some(Event::Probed(request, _)) if Arc::ptr_eq(&request, &current)));
    drop(tx);
    time::timeout(limit, worker).await.unwrap().unwrap();
    assert!(results.recv().await.is_none());
}
