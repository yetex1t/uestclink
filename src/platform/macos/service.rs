//! Install one launchd user agent per connection. The managed executable
//! continues to work after the GUI exits or the source app is moved.

use super::{IDENTIFIER, storage};
use crate::config::{self, Kind, Settings};
use crate::service::Action;
use crate::status::{LoginMarker, ServiceStatus};
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn label(kind: Kind) -> String {
    format!("{IDENTIFIER}.{}", kind.id())
}

fn agent_path(kind: Kind) -> PathBuf {
    super::library()
        .join("LaunchAgents")
        .join(format!("{}.plist", label(kind)))
}

fn service_copy(kind: Kind) -> PathBuf {
    super::user_dir().join(kind.service_stem())
}

const BUNDLE_EXE: &str = "Contents/MacOS/uestclink";

fn copy_program(source: &Path, dest: &Path) -> Result<PathBuf> {
    // The script signs the executable together with Info.plist and Resources.
    // Keep that bundle intact, but publish it only after the copy succeeds.
    if source.ends_with(BUNDLE_EXE) {
        let bundle = source
            .ancestors()
            .nth(3)
            .context("Missing app bundle directory")?;
        let staging = tempfile::tempdir_in(dest.parent().context("Missing service directory")?)?;
        let copy = staging.path().join("agent");
        let out = Command::new("/usr/bin/ditto")
            .arg(bundle)
            .arg(&copy)
            .output()?;
        if !out.status.success() {
            bail!("ditto: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        fs::rename(copy, dest)?;
        Ok(dest.join(BUNDLE_EXE))
    } else {
        // Direct Cargo builds run outside an app bundle.
        config::atomic_write(dest, &fs::read(source)?)?;
        fs::set_permissions(dest, fs::Permissions::from_mode(0o700))?;
        Ok(dest.to_owned())
    }
}

fn remove_program(path: &Path) -> Result<()> {
    // Only recurse into a real directory with the expected bundle layout.
    if path.is_dir() && !path.is_symlink() && path.join(BUNDLE_EXE).is_file() {
        fs::remove_dir_all(path)?;
        Ok(())
    } else {
        // Older installations and direct Cargo builds use a standalone file.
        config::remove_file(path)
    }
}

fn domain() -> String {
    // SAFETY: getuid has no arguments or caller-side preconditions.
    format!("gui/{}", unsafe { libc::getuid() })
}

fn launchctl(args: &[&str]) -> Result<String> {
    let out = Command::new("/bin/launchctl")
        .args(args)
        .output()
        .context("error.launchAgent")?;
    if !out.status.success() {
        bail!(
            "error.launchAgent\nlaunchctl {} ({}): {}",
            args[0],
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

// launchctl list reports PID, last exit status and label in the calling
// user's bootstrap namespace. Exact label matching keeps the two jobs separate.
fn loaded(kind: Kind) -> Result<Option<bool>> {
    let wanted = label(kind);
    let jobs = launchctl(&["list"])?;
    for line in jobs.lines() {
        let mut columns = line.split_whitespace();
        let pid = columns.next();
        let _exit_status = columns.next();
        if columns.next() == Some(wanted.as_str()) {
            return Ok(Some(pid.is_some_and(|s| s.parse::<u32>().is_ok())));
        }
    }
    Ok(None)
}

pub fn status(kind: Kind) -> Result<ServiceStatus> {
    Ok(match loaded(kind)? {
        Some(true)
            if fs::read(storage::status_path(kind)).unwrap_or_default()
                == [LoginMarker::Rejected as u8] =>
        {
            ServiceStatus::LoginRejected
        }
        Some(true) => ServiceStatus::Running,
        // A job can stay registered with launchd while it has no running process.
        Some(false) => ServiceStatus::Stopped,
        None if agent_path(kind).try_exists()? => ServiceStatus::Stopped,
        None => ServiceStatus::Missing,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Agent<'a> {
    label: String,
    program_arguments: [&'a str; 3],
    run_at_load: bool,
    keep_alive: bool,
    throttle_interval: u32,
    process_type: &'static str,
}

fn definition(kind: Kind, path: &str) -> Result<Vec<u8>> {
    ensure!(!path.chars().any(char::is_control), "error.invalidPath");
    let agent = Agent {
        label: label(kind),
        program_arguments: [path, "--service", kind.id()],
        run_at_load: true,
        keep_alive: true,
        throttle_interval: 20,
        process_type: "Background",
    };
    let mut xml = Vec::new();
    plist::to_writer_xml(&mut xml, &agent)?;
    Ok(xml)
}

fn install(kind: Kind, settings: &Settings) -> Result<()> {
    let exe = copy_program(&std::env::current_exe()?, &service_copy(kind))?;
    let plist = agent_path(kind);
    let xml = definition(kind, exe.to_str().context("error.utf8Path")?)?;
    let plist_path = plist.to_str().context("error.utf8Path")?;

    // Never put the username or password in arguments, environment or plist.
    storage::save_service(kind, settings)?;
    // A previous login rejection belongs to the old credentials.
    config::remove_file(&storage::status_path(kind))?;
    config::atomic_write(&plist, &xml)?;
    launchctl(&["bootstrap", &domain(), plist_path])?;
    Ok(())
}

fn remove(kind: Kind) -> Result<()> {
    // Unload the job first so KeepAlive cannot restart it during cleanup.
    if loaded(kind)?.is_some() {
        launchctl(&["bootout", &format!("{}/{}", domain(), label(kind))])?;
    }
    // Keep the registration file until cleanup succeeds so a failed delete
    // can be retried from the GUI even after the agent has been unloaded.
    storage::remove_service(kind)?;
    remove_program(&service_copy(kind))?;
    config::remove_file(&agent_path(kind))
}

pub fn change(action: Action, kind: Kind, settings: &Settings, _label: &str) -> Result<()> {
    let dir = super::user_dir();
    if action == Action::Reset && std::env::current_exe()?.starts_with(&dir) {
        bail!("dialog.resetFromDataDirectory");
    }
    fs::create_dir_all(&dir)?;
    ensure!(
        !fs::symlink_metadata(&dir)?.is_symlink(),
        "error.invalidPath"
    );
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    // Hold the lock through rollback so cleanup cannot remove a concurrent install.
    let lock = fs::File::open(&dir)?;
    if lock.try_lock().is_err() {
        bail!("service.busy");
    }
    match action {
        Action::Create => {
            ensure!(
                status(kind)? == ServiceStatus::Missing,
                "service.alreadyExists"
            );
            settings.validate(kind)?;
            if let Err(error) = install(kind, settings) {
                if let Err(cleanup) = remove(kind) {
                    bail!("service.cleanupFailed\n{error}\n{cleanup}");
                }
                return Err(error);
            }
        }
        Action::Delete => remove(kind)?,
        Action::Reset => {
            for kind in Kind::ALL {
                remove(kind)?;
            }
            storage::reset_user()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a signed dist/macos/UESTCLink.app from build-macos.sh"]
    fn service_copy_preserves_bundle_signature() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join(Kind::Wired.service_stem());
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("dist/macos/UESTCLink.app")
            .join(BUNDLE_EXE);
        let exe = copy_program(&source, &dest).unwrap();
        assert!(
            Command::new("/usr/bin/codesign")
                .args(["--verify", "--strict", "--all-architectures"])
                .arg(&exe)
                .status()
                .unwrap()
                .success()
        );
        remove_program(&dest).unwrap();
        assert!(!dest.exists());
    }

    #[test]
    fn remove_legacy_service_file() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join(Kind::Wifi.service_stem());
        fs::write(&dest, b"old service").unwrap();
        remove_program(&dest).unwrap();
        assert!(!dest.exists());
        remove_program(&dest).unwrap();
    }

    // Only serialize data. This does not contact launchd or the login keychain.
    #[test]
    fn agent_keeps_paths_and_arguments_separate() {
        for (kind, expected_label) in [
            (Kind::Wired, "uestclink.wired"),
            (Kind::Wifi, "uestclink.wifi"),
        ] {
            let path = format!(
                "/Users/Demo & Test/Library/Application Support/UESTCLink/{}",
                kind.service_stem()
            );
            let data = definition(kind, &path).unwrap();
            let value: plist::Value = plist::from_bytes(&data).unwrap();
            let job = value.as_dictionary().unwrap();
            let args = job["ProgramArguments"].as_array().unwrap();
            assert_eq!(args.len(), 3);
            assert_eq!(args[0].as_string(), Some(path.as_str()));
            assert_eq!(args[1].as_string(), Some("--service"));
            assert_eq!(args[2].as_string(), Some(kind.id()));
            assert_eq!(job["Label"].as_string(), Some(expected_label));
            assert_eq!(job["KeepAlive"].as_boolean(), Some(true));
            assert_eq!(job["RunAtLoad"].as_boolean(), Some(true));
        }
    }
}
