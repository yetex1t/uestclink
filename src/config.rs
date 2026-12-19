//! Defines UESTCLink connection settings and persists configuration files.

use crate::portal;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::path::Path;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Kind {
    Wired,
    Wifi,
}

impl Kind {
    pub const ALL: [Self; 2] = [Self::Wired, Self::Wifi];
    /// Returns the stable ID shared by service arguments and saved settings.
    pub fn id(self) -> &'static str {
        match self {
            Self::Wired => "wired",
            Self::Wifi => "wifi",
        }
    }

    pub fn service_stem(self) -> &'static str {
        match self {
            Self::Wired => "uestclink-wired",
            Self::Wifi => "uestclink-wifi",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }

    pub fn profiles(self) -> impl Iterator<Item = &'static portal::Profile> {
        portal::PROFILES.iter().filter(move |p| p.kind == self)
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Settings {
    pub profile: String,
    /// An empty ID enables automatic selection when the network changes.
    pub adapter_id: String,
    pub username: String,
    pub password: String,
    /// Controls form autofill. Installed services keep their own credentials.
    pub remember_login: bool,
}

impl Settings {
    pub fn for_kind(kind: Kind) -> Self {
        let profile = kind.profiles().next().expect("default network profile");
        Self {
            profile: profile.id.into(),
            adapter_id: String::new(),
            username: String::new(),
            password: String::new(),
            remember_login: false,
        }
    }

    /// Falls back to the first profile so older settings can still open in the UI.
    pub fn profile(&self) -> &'static portal::Profile {
        portal::PROFILES
            .iter()
            .find(|p| p.id == self.profile)
            .unwrap_or(&portal::PROFILES[0])
    }

    /// Checks the stored ID directly so an unknown profile fails validation.
    pub fn matches_kind(&self, kind: Kind) -> bool {
        kind.profiles().any(|profile| profile.id == self.profile)
    }

    pub fn validate(&self, kind: Kind) -> Result<()> {
        ensure!(self.matches_kind(kind), "error.invalidProfile");
        ensure!(
            !self.username.trim().is_empty() && !self.password.is_empty(),
            "dialog.credentialsRequired"
        );
        Ok(())
    }

    /// Keeps the network selection when the user opts out of autofill.
    pub fn without_credentials(&self) -> Self {
        Self {
            profile: self.profile.clone(),
            adapter_id: self.adapter_id.clone(),
            username: String::new(),
            password: String::new(),
            remember_login: false,
        }
    }
}

impl Drop for Settings {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.password.zeroize();
    }
}

/// Publishes a complete file so concurrent readers never see a partial write.
pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    fs::create_dir_all(dir)?;
    // Keep the temporary file on the same filesystem for atomic replacement.
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(data)?;
    file.persist(path)?;
    Ok(())
}

/// Treats a missing file as success so cleanup can resume after a failure.
pub fn remove_file(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

#[test]
fn service_program_names() {
    assert_eq!(Kind::Wired.service_stem(), "uestclink-wired");
    assert_eq!(Kind::Wifi.service_stem(), "uestclink-wifi");
}

#[test]
fn profiles_match_their_connection_and_reject_unknown_ids() {
    for kind in Kind::ALL {
        let mut settings = Settings::for_kind(kind);
        assert_eq!(settings.profile().kind, kind);
        settings.username = "student".into();
        settings.password = "dummy".into();
        for profile in &portal::PROFILES {
            settings.profile = profile.id.into();
            assert_eq!(settings.validate(kind).is_ok(), profile.kind == kind);
        }
        settings.profile = "unknown".into();
        assert!(settings.validate(kind).is_err());
    }
}

#[test]
fn settings_and_redaction() {
    let json = r#"{"Profile":"dorm-mobile","AdapterId":"","Username":"abc","Password":"dummy","RememberLogin":true}"#;
    let settings: Settings = serde_json::from_str(json).unwrap();
    assert!(settings.validate(Kind::Wired).is_ok());
    assert!(settings.validate(Kind::Wifi).is_err());
    assert!(settings.adapter_id.is_empty());
    let saved = serde_json::to_value(settings.without_credentials()).unwrap();
    assert_eq!(saved["Profile"], "dorm-mobile");
    assert_eq!(saved["Username"], "");
    assert_eq!(saved["Password"], "");
    assert_eq!(saved["RememberLogin"], false);
}
