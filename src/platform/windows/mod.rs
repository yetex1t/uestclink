//! Shares Windows paths and native string conversion across platform modules.

mod net;
mod service;
mod shell;
mod storage;

pub use net::{adapters, watch};
pub use service::{change, run_service, status};
pub use shell::{decorate, elevate};
pub use storage::{mark, read_service, read_user, write_user};

use std::env;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

fn wide(v: impl AsRef<OsStr>) -> Vec<u16> {
    v.as_ref().encode_wide().chain([0]).collect()
}

fn base() -> PathBuf {
    // Reset removes the service directory. Never use the app install root for it.
    PathBuf::from(env::var_os("ProgramFiles").expect("ProgramFiles"))
        .join("UESTCLink")
        .join("Services")
}

pub fn user_dir() -> PathBuf {
    PathBuf::from(env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA")).join("UESTCLink")
}
