//! Resolves the Linux user configuration directory and exposes the platform API.

mod net;
mod service;
mod storage;

pub use net::{adapters, watch};
pub use service::{change, status};
pub use storage::{mark, read_service, read_user, write_user};

use std::path::PathBuf;

fn config() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").expect("HOME")).join(".config"))
}

pub fn user_dir() -> PathBuf {
    config().join("uestclink")
}
