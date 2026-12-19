//! Per-user macOS integration. Neither the app nor its agents require root.

mod net;
mod routes;
mod service;
mod storage;

pub use net::{adapters, watch};
pub use service::{change, status};
pub use storage::{mark, read_service, read_user, write_user};

use std::path::PathBuf;

pub(crate) const IDENTIFIER: &str = "uestclink";

fn library() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .expect("macOS user home is unavailable");
    home.join("Library")
}

pub fn user_dir() -> PathBuf {
    library().join("Application Support").join("UESTCLink")
}
