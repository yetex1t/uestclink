//! Publishes and manages service executables through the Windows Service Control Manager.

use super::storage;
use crate::config::{self, Kind, Settings};
use crate::service::{self, Action};
use crate::status::{LoginMarker, ServiceStatus};
use anyhow::{Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::{Duration, Instant};
use std::{env, fs, io, thread};
use windows_service::service::{
    Service, ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl,
    ServiceExitCode, ServiceInfo, ServiceStartType, ServiceState, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::{define_windows_service, service_dispatcher};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

fn name(kind: Kind) -> &'static str {
    match kind {
        Kind::Wifi => "UESTCLinkWifi",
        Kind::Wired => "UESTCLinkWired",
    }
}

#[test]
fn uestclink_service_names_and_directories() {
    assert_eq!(name(Kind::Wired), "UESTCLinkWired");
    assert_eq!(name(Kind::Wifi), "UESTCLinkWifi");
    assert!(super::base().ends_with(r"UESTCLink\Services"));
    assert!(super::user_dir().ends_with("UESTCLink"));
}

fn manager(access: ServiceManagerAccess) -> Result<ServiceManager> {
    Ok(ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | access,
    )?)
}

/// Returns `None` only for a missing service. Access errors must reach the UI.
fn open(kind: Kind, access: ServiceAccess) -> Result<Option<Service>> {
    match manager(ServiceManagerAccess::empty())?
        .open_service(name(kind), access | ServiceAccess::QUERY_STATUS)
    {
        Ok(service) => Ok(Some(service)),
        Err(windows_service::Error::Winapi(e)) if e.raw_os_error() == Some(1060) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn status(kind: Kind) -> Result<ServiceStatus> {
    let Some(service) = open(kind, ServiceAccess::empty())? else {
        return Ok(ServiceStatus::Missing);
    };
    Ok(match service.query_status()?.current_state {
        ServiceState::Running
            if fs::read(storage::status_path(kind))
                .is_ok_and(|v| v.first() == Some(&(LoginMarker::Rejected as u8))) =>
        {
            ServiceStatus::LoginRejected
        }
        ServiceState::Running => ServiceStatus::Running,
        ServiceState::StartPending => ServiceStatus::Starting,
        ServiceState::StopPending => ServiceStatus::Stopping,
        _ => ServiceStatus::Stopped,
    })
}

fn wait(service: &Service, wanted: ServiceState) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        let st = service.query_status()?;
        if st.current_state == wanted {
            return Ok(());
        }
        ensure!(
            Instant::now() < until && st.current_state != ServiceState::Stopped,
            "error.serviceState\n{:?} ({:?})",
            st.current_state,
            st.exit_code
        );
        thread::sleep(Duration::from_millis(150));
    }
}

fn stop(service: &Service) -> Result<()> {
    // The service accepts stop requests only after reporting Running.
    if service.query_status()?.current_state == ServiceState::StartPending {
        wait(service, ServiceState::Running)?
    }
    match service.query_status()?.current_state {
        ServiceState::Stopped => {}
        ServiceState::StopPending => wait(service, ServiceState::Stopped)?,
        _ => {
            service.stop()?;
            wait(service, ServiceState::Stopped)?
        }
    }
    service.delete()?;
    Ok(())
}

/// Rejects reparse points that could redirect privileged file operations.
fn check_dir(path: &Path) -> Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "service.invalidDirectory"
    );
    Ok(())
}

fn publish(kind: Kind) -> Result<PathBuf> {
    fs::create_dir_all(super::base())?;
    check_dir(&super::base())?;
    let bytes = fs::read(env::current_exe()?)?;
    // A running service can keep its executable locked while a new build is installed.
    let dir = super::base().join(format!("bin-{:X}", Sha256::digest(&bytes)));
    check_dir(&dir)?;
    fs::create_dir_all(&dir)?;
    check_dir(&dir)?;
    let dest = dir.join(kind.service_stem()).with_extension("exe");
    // Verify the published copy before reusing it for a new service.
    if dest.exists() {
        ensure!(fs::read(&dest)? == bytes, "error.executableMismatch");
    } else {
        config::atomic_write(&dest, &bytes)?
    }
    Ok(dest)
}

fn clean(kind: Kind) -> Result<()> {
    config::remove_file(&storage::config(kind))?;
    config::remove_file(&storage::status_path(kind))
}

fn install(kind: Kind, settings: &Settings, label: &str) -> Result<()> {
    ensure!(
        status(kind)? == ServiceStatus::Missing,
        "service.alreadyExists"
    );
    // Keep the previous settings intact until the executable is ready.
    let path = publish(kind)?;
    clean(kind)?;
    let mut registered = None;
    let result = (|| -> Result<()> {
        storage::write_service(kind, settings)?;
        let svc = manager(ServiceManagerAccess::CREATE_SERVICE)?.create_service(
            &ServiceInfo {
                name: name(kind).into(),
                display_name: label.into(),
                service_type: ServiceType::OWN_PROCESS,
                start_type: ServiceStartType::AutoStart,
                error_control: ServiceErrorControl::Normal,
                executable_path: path,
                launch_arguments: vec!["--service".into(), kind.id().into()],
                dependencies: vec![],
                account_name: Some(r"NT AUTHORITY\LocalService".into()),
                account_password: None,
            },
            ServiceAccess::QUERY_STATUS
                | ServiceAccess::START
                | ServiceAccess::STOP
                | ServiceAccess::DELETE,
        )?;
        // Retain the handle so rollback can remove the service if startup fails.
        let service = registered.insert(svc);
        service.start::<&str>(&[])?;
        wait(service, ServiceState::Running)
    })();
    if let Err(e) = result {
        if let Some(service) = registered
            && let Err(cleanup) = stop(&service)
        {
            bail!("service.cleanupFailed\n{e:#}\n{cleanup:#}")
        }
        clean(kind)?;
        return Err(e);
    }
    Ok(())
}

fn remove(kind: Kind) -> Result<()> {
    if let Some(service) = open(kind, ServiceAccess::STOP | ServiceAccess::DELETE)? {
        stop(&service)?
    }
    clean(kind)
}

struct SetupLock(HANDLE);
impl Drop for SetupLock {
    fn drop(&mut self) {
        // SAFETY: This guard owns the mutex on the acquiring thread and closes its handle once.
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

/// Serializes changes to machine-wide services across user sessions.
fn lock() -> Result<SetupLock> {
    // SAFETY: The name lives through CreateMutexW. A successful wait transfers ownership to
    // SetupLock, and all other paths close the handle.
    unsafe {
        let h = CreateMutexW(
            ptr::null(),
            0,
            super::wide(r"Global\UESTCLink-Setup").as_ptr(),
        );
        if h.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        match WaitForSingleObject(h, 20000) {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(SetupLock(h)),
            _ => {
                CloseHandle(h);
                bail!("service.busy")
            }
        }
    }
}

pub fn change(action: Action, kind: Kind, settings: &Settings, label: &str) -> Result<()> {
    let _lock = lock()?;
    let services = super::base();
    check_dir(services.parent().expect("UESTCLink directory"))?;
    check_dir(&services)?;
    match action {
        Action::Create => install(kind, settings, label),
        Action::Delete => remove(kind),
        Action::Reset => {
            let exe = env::current_exe()?.canonicalize()?;
            let dirs = [super::user_dir(), services];
            for dir in &dirs {
                check_dir(dir)?;
                if dir.exists() {
                    ensure!(
                        !exe.starts_with(dir.canonicalize()?),
                        "dialog.resetFromDataDirectory"
                    )
                }
            }
            for kind in Kind::ALL {
                remove(kind)?
            }
            // A stopped service may briefly keep its executable open during shutdown.
            for dir in dirs {
                for attempt in 0..=5 {
                    match fs::remove_dir_all(&dir) {
                        Ok(()) => break,
                        Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                        Err(e) if attempt == 5 => return Err(e.into()),
                        _ => thread::sleep(Duration::from_millis(200)),
                    }
                }
            }
            Ok(())
        }
    }
}

define_windows_service!(entry, service_main);
pub fn run_service(kind: Kind) -> Result<()> {
    Ok(service_dispatcher::start(name(kind), entry)?)
}

fn service_main(_: Vec<OsString>) {
    let Some(kind) = Kind::parse(&env::args().nth(2).unwrap_or_default()) else {
        return;
    };
    // Remember stop requests that arrive before the monitor starts waiting.
    let (tx, rx) = tokio::sync::watch::channel(false);
    let handler = move |cmd| match cmd {
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        ServiceControl::Stop | ServiceControl::Shutdown => {
            let _ = tx.send(true);
            ServiceControlHandlerResult::NoError
        }
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let Ok(handle) = service_control_handler::register(name(kind), handler) else {
        return;
    };
    let report = |state, code| {
        handle.set_service_status(windows_service::service::ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: if state == ServiceState::Running {
                ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
            } else {
                ServiceControlAccept::empty()
            },
            exit_code: ServiceExitCode::Win32(code),
            checkpoint: 0,
            wait_hint: Duration::ZERO,
            process_id: None,
        })
    };
    let run = || -> Result<()> {
        let settings = storage::read_service(kind)?;
        settings.validate(kind)?;
        let rt = service::runtime()?;
        report(ServiceState::Running, 0)?;
        rt.block_on(service::monitor(settings, async move {
            let mut rx = rx;
            let _ = rx.wait_for(|v| *v).await;
        }));
        Ok(())
    };
    let _ = report(ServiceState::Stopped, if run().is_ok() { 0 } else { 1064 });
}
