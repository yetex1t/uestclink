//! Embeds translations and packages Windows resources.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::PathBuf;
use std::{env, fs};

/// Generates parallel language and translation tables for offline lookup.
fn bundle_languages() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from("assets/i18n");
    println!("cargo:rerun-if-changed={}", dir.display());
    let text = fs::read_to_string(dir.join("languages.json"))?;
    let manifest: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    let languages = manifest["languages"]
        .as_array()
        .expect("languages.json: languages");
    // Index zero is the UI's "follow system" mode. Keep the manifest's menu order.
    let mut modes = vec!["system"];
    let mut source = String::from("static WORDS: &[Dict] = &[&[],\n");
    for language in languages {
        // Tags double as filenames and must be unique under case-insensitive lookup.
        let tag = language.as_str().expect("languages.json: language tag");
        assert!(
            !tag.is_empty()
                && !modes.iter().any(|other| other.eq_ignore_ascii_case(tag))
                && tag.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'),
            "invalid language tag: {tag}"
        );
        let path = dir.join(format!("{tag}.json"));
        let text = fs::read_to_string(&path)?;
        let words: BTreeMap<String, String> =
            serde_json::from_str(text.trim_start_matches('\u{feff}'))
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert!(
            words
                .get("language.name")
                .is_some_and(|name| !name.trim().is_empty()),
            "{}: language.name",
            path.display()
        );
        modes.push(tag);
        // BTreeMap gives the binary search in i18n.rs sorted keys. Debug formatting
        // of strings escapes quotes, backslashes and newlines as Rust literals.
        source.push_str("&[\n");
        for (key, value) in words {
            writeln!(source, "({key:?}, {value:?}),")?;
        }
        source.push_str("],\n");
    }
    // Resolve the fallback after inserting the system entry at index zero.
    let fallback = modes
        .iter()
        .skip(1)
        .position(|&tag| manifest["fallback"] == tag)
        .expect("languages.json fallback must be a registered language")
        + 1;
    writeln!(
        source,
        "];\nconst MODES: &[&str] = &{modes:?};\nconst FALLBACK: usize = {fallback};"
    )?;
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR for build scripts"))
        .join("translations.rs");
    // Icon and resource changes also rerun this script. Keep unchanged translations intact.
    if fs::read_to_string(&out).ok().as_deref() != Some(source.as_str()) {
        fs::write(out, source)?;
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    bundle_languages()?;
    // Build scripts run on the host. Select resources for the target OS.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/icons/logo.ico");
        winresource::WindowsResource::new()
            .set_icon("assets/icons/logo.ico")
            .set("FileDescription", env!("CARGO_PKG_DESCRIPTION"))
            .set("ProductName", "UESTCLink")
            .set("InternalName", env!("CARGO_PKG_NAME"))
            .set("OriginalFilename", "UESTCLink.exe")
            .compile()?;
    }
    Ok(())
}
