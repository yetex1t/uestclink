//! GPUI desktop entry point. The service never constructs an Application.

mod desktop;
mod events;
mod form;
mod icons;
mod main_window;
mod presentation;
mod text_input;
mod view;
mod worker;

use crate::config::{Kind, Settings};
use crate::net::Adapter;
use crate::platform;
use crate::service::Action;
use crate::status::ServiceStatus;
use anyhow::Result;
use desktop::Desktop;
use main_window::{Choice, Dialog, Field, MainWindow};
use presentation::NetworkStatus;
use std::sync::Arc;

pub use desktop::run;

// Keep host operations injectable so GUI tests never touch installed services or user data.
#[derive(Clone, Copy)]
struct Host {
    directory: fn() -> std::path::PathBuf,
    read: fn(Option<Kind>) -> Result<Settings>,
    save: fn(Option<Kind>, &Settings) -> Result<()>,
    read_service: fn(Kind) -> Result<Settings>,
    change: fn(Action, Kind, &Settings, &str) -> Result<()>,
    status: fn(Kind) -> Result<ServiceStatus>,
    adapters: fn() -> Vec<Adapter>,
}

const SYSTEM: Host = Host {
    directory: platform::user_dir,
    read: platform::read_user,
    save: platform::write_user,
    read_service: platform::read_service,
    change: platform::change,
    status: platform::status,
    adapters: platform::adapters,
};

enum Event {
    Refresh,
    Probed(Arc<worker::Probe>, NetworkStatus),
    Completed(Action, Result<(), String>),
}

#[cfg(test)]
mod tests;
