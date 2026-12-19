//! Installs and controls per-user systemd units and their private executables.

use super::storage;

use crate::config::{self, Kind, Settings};
use crate::service::Action;
use crate::status::{LoginMarker, ServiceStatus};
use anyhow::{Context, Result, bail, ensure};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::{fs, io};

fn unit(kind: Kind) -> String {
    format!("{}.service", kind.service_stem())
}

fn unit_path(kind: Kind) -> PathBuf {
    super::config().join("systemd/user").join(unit(kind))
}

fn binary(kind: Kind) -> PathBuf {
    super::user_dir().join(kind.service_stem())
}

fn systemctl(args: &[&str]) -> Result<String> {
    let out = Command::new("systemctl")
        .args(["--user", "--no-pager"])
        .args(args)
        .output()?;
    ensure!(
        out.status.success(),
        "systemctl: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub fn status(kind: Kind) -> Result<ServiceStatus> {
    // An inactive unit can still be installed.
    if !unit_path(kind).try_exists()? {
        return Ok(ServiceStatus::Missing);
    }
    let state = systemctl(&["show", "--property=ActiveState", "--value", &unit(kind)])?;
    Ok(match state.as_str() {
        "active"
            if fs::read(storage::status_path(kind)).unwrap_or_default()
                == [LoginMarker::Rejected as u8] =>
        {
            ServiceStatus::LoginRejected
        }
        "active" => ServiceStatus::Running,
        "activating" => ServiceStatus::Starting,
        "deactivating" => ServiceStatus::Stopping,
        _ => ServiceStatus::Stopped,
    })
}

fn remove(kind: Kind) -> Result<()> {
    if unit_path(kind).try_exists()? {
        systemctl(&["disable", "--now", &unit(kind)])?;
        config::remove_file(&unit_path(kind))?;
        systemctl(&["daemon-reload"])?;
    }
    // A failed install may leave files behind even if the unit was never published.
    for file in [
        super::user_dir().join(storage::key(kind)),
        binary(kind),
        storage::status_path(kind),
    ] {
        config::remove_file(&file)?
    }
    Ok(())
}

fn install(kind: Kind, settings: &Settings) -> Result<()> {
    ensure!(!unit_path(kind).try_exists()?, "service.alreadyExists");
    let exe = binary(kind);
    let path = exe.to_str().context("error.utf8Path")?;
    ensure!(!path.chars().any(char::is_control), "error.invalidPath");
    // systemd expands specifiers and variables even inside quoted ExecStart arguments.
    let path = path
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    let contents = format!(
        "[Unit]\nDescription=UESTCLink ({0})\nAfter=network.target\n\n[Service]\nType=exec\nExecStart=\"{path}\" --service {0}\nRestart=on-failure\nRestartSec=20\nNoNewPrivileges=yes\nUMask=0077\n\n[Install]\nWantedBy=default.target\n",
        kind.id()
    );
    // Prepare the credentials and binary before exposing the unit to systemd.
    storage::store(&storage::key(kind), settings)?;
    config::atomic_write(&exe, &fs::read(std::env::current_exe()?)?)?;
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700))?;
    config::atomic_write(&unit_path(kind), contents.as_bytes())?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "--now", &unit(kind)])?;
    Ok(())
}

pub fn change(action: Action, kind: Kind, settings: &Settings, _label: &str) -> Result<()> {
    let dir = super::user_dir();
    if std::env::current_exe()?.starts_with(&dir) && action == Action::Reset {
        bail!("dialog.resetFromDataDirectory")
    }
    fs::create_dir_all(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    // Lock the directory across setup and rollback so two windows cannot race.
    let lock = fs::File::open(&dir)?;
    if lock.try_lock().is_err() {
        bail!("service.busy")
    }
    match action {
        Action::Create => {
            ensure!(!unit_path(kind).try_exists()?, "service.alreadyExists");
            // The existence check keeps rollback from deleting an existing unit.
            if let Err(e) = install(kind, settings) {
                if let Err(cleanup) = remove(kind) {
                    bail!("service.cleanupFailed\n{e}\n{cleanup}")
                }
                return Err(e);
            }
        }
        Action::Delete => remove(kind)?,
        Action::Reset => {
            for kind in Kind::ALL {
                remove(kind)?;
                config::remove_file(&dir.join(storage::user_key(Some(kind))))?
            }
            config::remove_file(&dir.join(storage::user_key(None)))?;
            config::remove_file(&dir.join("language.txt"))?;
            // Preserve any files that reset does not recognize.
            match fs::remove_dir(&dir) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
    Ok(())
}
