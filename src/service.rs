//! Monitors the selected link and schedules automatic login retries.

use crate::config::Settings;
use crate::status::{LoginMarker, NetworkStatus as State};
use crate::{net, platform, portal};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Create,
    Delete,
    Reset,
}

/// Signals that the adapter list may be stale. Multiple changes can coalesce.
pub static CHANGED: Notify = Notify::const_new();

// A missed route notification must not delay a switch for the full login backoff.
const LINK_CHECK_INTERVAL: Duration = Duration::from_secs(30);
const INITIAL_RETRY_SECS: u64 = 20;

/// Returns the delay in seconds and updates the backoff for the next failure.
fn retry(state: State, failure: &mut u64) -> u64 {
    match state {
        State::Online => {
            *failure = INITIAL_RETRY_SECS;
            25
        }
        // A network outage leaves the login backoff unchanged.
        State::Unreachable => 20,
        _ => {
            let delay = if state == State::RateLimited {
                120
            } else {
                *failure
            };
            *failure = (*failure * 2).min(300);
            delay
        }
    }
}

pub fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

/// Keeps the retry delay attached to the current binding.
async fn probe_and_wait(
    profile: &portal::Profile,
    settings: &Settings,
    link: Option<&net::Binding>,
    failure: &mut u64,
) {
    let delay = if let Some(link) = link {
        let state = portal::probe(link, profile, Some(settings)).await;
        // Keep a rejection visible until the gateway confirms an online session.
        match state {
            State::Online => platform::mark(profile.kind, LoginMarker::Clear),
            State::Rejected => platform::mark(profile.kind, LoginMarker::Rejected),
            _ => {}
        }
        retry(state, failure)
    } else {
        25
    };
    time::sleep(Duration::from_secs(delay)).await;
}

/// Monitors one connection until `stop` resolves, even during a probe.
pub async fn monitor(settings: Settings, stop: impl Future<Output = ()>) {
    // Keep the native subscription alive across probes and retry delays.
    let _watch = platform::watch();
    tokio::pin!(stop);
    let profile = settings.profile();
    let check = || {
        profile
            .binding(&platform::adapters(), &settings.adapter_id)
            .ok()
    };
    let mut current = check();
    let mut failure = INITIAL_RETRY_SECS;
    platform::mark(profile.kind, LoginMarker::Clear);
    'monitor: loop {
        let next = {
            // Keep the same probe and retry timer across unrelated notifications.
            let work = probe_and_wait(profile, &settings, current.as_ref(), &mut failure);
            tokio::pin!(work);
            loop {
                let due = tokio::select! {
                    _ = &mut stop => break 'monitor,
                    _ = &mut work => true,
                    _ = CHANGED.notified() => false,
                    _ = time::sleep(LINK_CHECK_INTERVAL) => false,
                };
                // A link check alone must not shorten the gateway's retry delay.
                let next = check();
                if due || next != current {
                    break next;
                }
            }
        };
        // A new adapter or source address starts with a fresh retry budget.
        if next != current {
            current = next;
            failure = INITIAL_RETRY_SECS;
            platform::mark(profile.kind, LoginMarker::Clear);
        }
    }
    platform::mark(profile.kind, LoginMarker::Clear);
}

#[test]
fn backoff() {
    let mut d = 20;
    assert_eq!(
        (0..6)
            .map(|_| retry(State::Rejected, &mut d))
            .collect::<Vec<_>>(),
        [20, 40, 80, 160, 300, 300]
    );
    assert_eq!(retry(State::RateLimited, &mut d), 120);
    assert_eq!(retry(State::Online, &mut d), 25);
    assert_eq!(retry(State::Unexpected, &mut d), 20);
}
