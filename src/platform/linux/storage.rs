//! Stores Linux user settings and protects credentials with systemd-creds.

use crate::config::{self, Kind, Settings};
use crate::status::LoginMarker;
use anyhow::{Context, Result, ensure};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use zeroize::Zeroizing;

pub(super) fn status_path(kind: Kind) -> PathBuf {
    super::user_dir().join(format!("status-{}", kind.id()))
}

pub(super) fn user_key(kind: Option<Kind>) -> String {
    format!("last-login-{}", kind.map(Kind::id).unwrap_or("selection"))
}

pub(super) fn key(kind: Kind) -> String {
    format!("service-{}", kind.id())
}

/// Pipes credentials through systemd-creds to keep secrets off the command line.
fn crypt(op: &str, key: &str, data: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let mut p = Command::new("systemd-creds")
        .args(["--user", &format!("--name={key}"), op, "-", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("error.credentialsTool")?;
    // Drop the pipe after writing so systemd-creds sees EOF before we wait.
    p.stdin
        .take()
        .context("Missing systemd-creds input pipe")?
        .write_all(data)?;
    let out = p.wait_with_output()?;
    ensure!(
        out.status.success(),
        "systemd-creds --user: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(Zeroizing::new(out.stdout))
}

pub(super) fn store(key: &str, settings: &Settings) -> Result<()> {
    // Wipe the plaintext buffer even if systemd-creds fails.
    let plain = Zeroizing::new(serde_json::to_vec(settings)?);
    if !settings.password.is_empty() {
        let encrypted = crypt("encrypt", key, &plain)?;
        config::atomic_write(&super::user_dir().join(key), &encrypted)
    } else {
        config::atomic_write(&super::user_dir().join(key), &plain)
    }
}

fn read(key: &str) -> Result<Settings> {
    let data = fs::read(super::user_dir().join(key))?;
    // Only password-free user preferences may be stored as plain JSON.
    if data.starts_with(b"{") {
        let settings: Settings = serde_json::from_slice(&data)?;
        ensure!(
            !key.starts_with("service-") && settings.password.is_empty(),
            "error.unencryptedSettings"
        );
        return Ok(settings);
    }
    Ok(serde_json::from_slice(&crypt("decrypt", key, &data)?)?)
}

pub fn read_user(kind: Option<Kind>) -> Result<Settings> {
    read(&user_key(kind))
}

pub fn write_user(kind: Option<Kind>, settings: &Settings) -> Result<()> {
    store(&user_key(kind), settings)
}

pub fn read_service(kind: Kind) -> Result<Settings> {
    read(&key(kind))
}

pub fn mark(kind: Kind, marker: LoginMarker) {
    let _ = config::atomic_write(&status_path(kind), &[marker as u8]);
}
