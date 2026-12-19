//! Starts the UESTCLink desktop app or the background login service.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod config;
mod gui;
mod i18n;
mod net;
mod platform;
mod portal;
mod service;
mod status;

use anyhow::{Result, bail};
use config::Kind;

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [mode, id] if mode == "--service" => platform::run_service(
            Kind::parse(id).ok_or_else(|| anyhow::anyhow!("error.unknownConnection"))?,
        ),
        [] => {
            #[cfg(windows)]
            if platform::elevate()? {
                return Ok(());
            }
            gui::run()
        }
        _ => bail!("error.usage"),
    }
}

fn main() {
    if let Err(e) = run() {
        // A service may run under a different account. Use its system locale.
        let mode = if std::env::args().nth(1).as_deref() == Some("--service") {
            0
        } else {
            i18n::TEXTS.saved_mode(&platform::user_dir())
        };
        let message = i18n::TEXTS.error(mode, &e);
        eprintln!("{message}");
        #[cfg(windows)]
        if std::env::args().len() == 1 {
            use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
            let text: Vec<_> = message.encode_utf16().chain([0]).collect();
            let title: Vec<_> = i18n::TEXTS
                .get(mode, "app.title")
                .encode_utf16()
                .chain([0])
                .collect();
            // SAFETY: Both UTF-16 strings are NUL-terminated and live until MessageBoxW returns.
            unsafe {
                MessageBoxW(
                    std::ptr::null_mut(),
                    text.as_ptr(),
                    title.as_ptr(),
                    MB_ICONERROR,
                );
            }
        }
        std::process::exit(1)
    }
}
