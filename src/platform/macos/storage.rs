//! Only non-sensitive preferences and the rejection flag are written to disk.
//! Form autofill and each LaunchAgent own separate generic-password items.

use super::IDENTIFIER;
use crate::config::{self, Kind, Settings};
use crate::status::LoginMarker;
use anyhow::{Context, Result, ensure};
use security_framework::passwords;
use security_framework_sys::base::errSecItemNotFound;
use std::fs;
use std::path::PathBuf;
use zeroize::Zeroizing;

fn preferences(kind: Option<Kind>) -> PathBuf {
    super::user_dir().join(format!(
        "last-login-{}.json",
        kind.map_or("selection", Kind::id)
    ))
}

pub(super) fn status_path(kind: Kind) -> PathBuf {
    super::user_dir().join(format!("status-{}", kind.id()))
}

fn load(account: &str) -> Result<Settings> {
    let data = Zeroizing::new(
        passwords::get_generic_password(IDENTIFIER, account).context("error.keychain")?,
    );
    Ok(serde_json::from_slice(&data)?)
}

fn save(account: &str, settings: &Settings) -> Result<()> {
    let data = Zeroizing::new(serde_json::to_vec(settings)?);
    passwords::set_generic_password(IDENTIFIER, account, &data).context("error.keychain")
}

fn forget(account: &str) -> Result<()> {
    match passwords::delete_generic_password(IDENTIFIER, account) {
        Ok(()) => Ok(()),
        Err(e) if e.code() == errSecItemNotFound => Ok(()),
        Err(e) => Err(e).context("error.keychain"),
    }
}

/// Reads the Keychain only when a connection has autofill enabled.
pub fn read_user(kind: Option<Kind>) -> Result<Settings> {
    let prefs: Settings = serde_json::from_slice(&fs::read(preferences(kind))?)?;
    ensure!(
        prefs.username.is_empty() && prefs.password.is_empty(),
        "error.unencryptedSettings"
    );
    if let Some(kind) = kind
        && prefs.remember_login
    {
        return load(&format!("form-{}", kind.id()));
    }
    Ok(prefs)
}

pub fn write_user(kind: Option<Kind>, settings: &Settings) -> Result<()> {
    let mut prefs = settings.without_credentials();
    if let Some(kind) = kind {
        let account = format!("form-{}", kind.id());
        // Save the Keychain item before advertising autofill in preferences.
        if settings.remember_login {
            save(&account, settings)?;
            prefs.remember_login = true;
        } else {
            forget(&account)?;
        }
    }
    config::atomic_write(&preferences(kind), &serde_json::to_vec(&prefs)?)
}

/// Clears form data. Each agent's credentials are removed with its service.
pub(super) fn reset_user() -> Result<()> {
    for kind in Kind::ALL {
        forget(&format!("form-{}", kind.id()))?;
        config::remove_file(&preferences(Some(kind)))?;
    }
    config::remove_file(&preferences(None))?;
    config::remove_file(&super::user_dir().join("language.txt"))
}

pub fn read_service(kind: Kind) -> Result<Settings> {
    load(&format!("agent-{}", kind.id()))
}

/// Stores agent credentials separately so disabling autofill leaves the agent running.
pub(super) fn save_service(kind: Kind, settings: &Settings) -> Result<()> {
    settings.validate(kind)?;
    save(&format!("agent-{}", kind.id()), settings)
}

pub(super) fn remove_service(kind: Kind) -> Result<()> {
    forget(&format!("agent-{}", kind.id()))?;
    config::remove_file(&status_path(kind))
}

pub fn mark(kind: Kind, marker: LoginMarker) {
    let _ = config::atomic_write(&status_path(kind), &[marker as u8]);
}
