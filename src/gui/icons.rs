//! Embedded SVGs for GPUI controls.

use anyhow::Result;
use gpui::{AssetSource, SharedString};
use std::borrow::Cow;

const CHECK: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="14" height="10" viewBox="0 0 14 10"><path d="M1 5 L5 9 L13 1" fill="none" stroke="black" stroke-width="1.7"/></svg>
"#;

const CLOSE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 12 12"><path d="M1 1 L11 11 M11 1 L1 11" fill="none" stroke="black" stroke-width="1.5"/></svg>
"#;

const DOWN: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="8" viewBox="0 0 12 8"><path d="M1 1 L6 6 L11 1" fill="none" stroke="black" stroke-width="1.65"/></svg>
"#;

const EYE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="14" viewBox="0 0 20 14"><path d="M0 7 C6 -2 14 -2 20 7 C14 16 6 16 0 7 Z M7 7 A3 3 0 1 0 13 7 A3 3 0 1 0 7 7" fill="none" stroke="black" stroke-width="1.5"/></svg>
"#;

const HIDE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="14" viewBox="0 0 20 14"><path d="M0 7 C6 -2 14 -2 20 7 C14 16 6 16 0 7 Z M7 7 A3 3 0 1 0 13 7 A3 3 0 1 0 7 7 M1 14 L19 0" fill="none" stroke="black" stroke-width="1.5"/></svg>
"#;

const LANG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><path d="M1 4.5 H10.4 M5.7 2 V4.5 M8.6 4.5 C8.2 7.8 5.7 10.8 1.8 12.3 M3.5 6.5 C4.4 8.8 6.3 10.3 8 11.1 M8.6 14.5 L12.2 6.7 L15.7 14.5 M9.8 11.9 H14.5" fill="none" stroke="black" stroke-width="1.25"/></svg>
"#;

const MIN: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 12 12"><path d="M0 6 H12" fill="none" stroke="black" stroke-width="1.5"/></svg>
"#;

const RESET: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><path d="M11.2 12.6 A5.6 5.6 0 1 1 13.2 5.6 M13.2 1.6 L13.2 5.6 L9.2 5.6" fill="none" stroke="black" stroke-width="1.25"/></svg>
"#;

pub(super) struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let data: &'static [u8] = match path {
            "eye.svg" => EYE,
            "lang.svg" => LANG,
            "reset.svg" => RESET,
            "down.svg" => DOWN,
            "check.svg" => CHECK,
            "close.svg" => CLOSE,
            "min.svg" => MIN,
            "hide.svg" => HIDE,
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(data)))
    }

    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(vec![])
    }
}
