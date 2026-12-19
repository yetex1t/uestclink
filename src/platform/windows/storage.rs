//! Protects user and service settings with Windows DPAPI and stores login status.

use crate::config::{self, Kind, Settings};
use crate::status::LoginMarker;
use anyhow::{Result, ensure};
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::windows::io::FromRawHandle;
use std::path::{Path, PathBuf};
use std::ptr;
use windows_sys::Win32::Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_LOCAL_MACHINE, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    CryptUnprotectData,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL};
use zeroize::Zeroizing;

pub fn config(kind: Kind) -> PathBuf {
    super::base().join(format!("service-{}.dat", kind.id()))
}

pub fn status_path(kind: Kind) -> PathBuf {
    super::base().join(format!("login-status-{}.dat", kind.id()))
}

fn user_path(kind: Option<Kind>) -> PathBuf {
    super::user_dir().join(
        kind.map(|kind| format!("last-login-{}.dat", kind.id()))
            .unwrap_or_else(|| "last-login.dat".into()),
    )
}

enum Protection {
    EncryptUser,
    EncryptMachine,
    Decrypt,
}

fn dpapi(input: &[u8], protection: Protection) -> Result<Zeroizing<Vec<u8>>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into()?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // The background service cannot respond to interactive DPAPI prompts.
    let mut flags = CRYPTPROTECT_UI_FORBIDDEN;
    if matches!(protection, Protection::EncryptMachine) {
        flags |= CRYPTPROTECT_LOCAL_MACHINE;
    }
    // SAFETY: The input slice covers cbData bytes. DPAPI returns an owned buffer on success
    // which we copy and wipe before releasing it with LocalFree.
    unsafe {
        let ok = match protection {
            Protection::EncryptUser | Protection::EncryptMachine => CryptProtectData(
                &input,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                flags,
                &mut out,
            ),
            Protection::Decrypt => CryptUnprotectData(
                &input,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            ),
        };
        if ok == 0 {
            return Err(io::Error::last_os_error().into());
        }
        ensure!(!out.pbData.is_null(), "error.invalidSettings");
        // The DPAPI buffer may contain plaintext. Wipe it before calling LocalFree.
        let buf = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let copy = Zeroizing::new(buf.to_vec());
        zeroize::Zeroize::zeroize(buf);
        LocalFree(out.pbData.cast());
        Ok(copy)
    }
}

fn read(path: &Path) -> Result<Settings> {
    let bytes = fs::read(path)?;
    ensure!(
        !bytes.is_empty() && bytes.len() < 1024 * 1024,
        "error.invalidSettings"
    );
    Ok(serde_json::from_slice(&dpapi(
        &bytes,
        Protection::Decrypt,
    )?)?)
}

pub fn read_user(kind: Option<Kind>) -> Result<Settings> {
    read(&user_path(kind))
}

pub fn write_user(kind: Option<Kind>, settings: &Settings) -> Result<()> {
    let bytes = Zeroizing::new(serde_json::to_vec(settings)?);
    config::atomic_write(&user_path(kind), &dpapi(&bytes, Protection::EncryptUser)?)
}

pub fn read_service(kind: Kind) -> Result<Settings> {
    read(&config(kind))
}

enum ServiceAccess {
    ReadOnly,
    ReadWrite,
}

fn create_private(path: &Path, access: ServiceAccess, data: &[u8]) -> Result<()> {
    // Protected DACL is attached at creation, before machine-scope ciphertext is written.
    // LocalService may update the status marker but only read the credentials.
    let rights = match access {
        ServiceAccess::ReadOnly => "GR",
        ServiceAccess::ReadWrite => "GRGW",
    };
    let desc = super::wide(format!("D:P(A;;FA;;;BA)(A;;FA;;;SY)(A;;{rights};;;LS)"));
    let name = super::wide(path);
    let mut sd = ptr::null_mut();
    // SAFETY: Both UTF-16 strings are NUL-terminated. The descriptor lives through CreateFileW,
    // and only a valid, owned handle is transferred to File.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            desc.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let handle = CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            0,
            &sa,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            ptr::null_mut(),
        );
        // Save CreateFileW's error before LocalFree can overwrite it.
        let err = io::Error::last_os_error();
        LocalFree(sd);
        if handle == INVALID_HANDLE_VALUE {
            return Err(err.into());
        }
        File::from_raw_handle(handle).write_all(data)?;
    }
    Ok(())
}

pub fn write_service(kind: Kind, settings: &Settings) -> Result<()> {
    // Machine scope lets LocalService decrypt settings written by the installing user.
    let bytes = Zeroizing::new(serde_json::to_vec(settings)?);
    create_private(
        &config(kind),
        ServiceAccess::ReadOnly,
        &dpapi(&bytes, Protection::EncryptMachine)?,
    )?;
    create_private(
        &status_path(kind),
        ServiceAccess::ReadWrite,
        &[LoginMarker::Clear as u8],
    )
}

/// Updates the existing marker in place to preserve its LocalService permissions.
pub fn mark(kind: Kind, marker: LoginMarker) {
    if let Ok(mut file) = File::options().write(true).open(status_path(kind)) {
        let _ = file.write_all(&[marker as u8]);
    }
}

#[test]
fn user_roundtrip() {
    let plain = b"local-only dpapi test";
    let blob = dpapi(plain, Protection::EncryptUser).unwrap();
    assert_ne!(blob.as_slice(), plain);
    assert_eq!(dpapi(&blob, Protection::Decrypt).unwrap().as_slice(), plain);
}
