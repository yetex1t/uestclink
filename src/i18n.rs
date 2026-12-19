//! Resolves the user's language and looks up text in the embedded translations.

use std::fs;
use std::path::Path;
use std::sync::LazyLock;

type Dict = &'static [(&'static str, &'static str)];
include!(concat!(env!("OUT_DIR"), "/translations.rs"));

pub struct Catalog {
    system: usize,
}

pub static TEXTS: LazyLock<Catalog> =
    LazyLock::new(|| Catalog::load(&sys_locale::get_locale().unwrap_or_default()));

impl Catalog {
    fn load(locale: &str) -> Self {
        // Normalize locale names such as zh_CN.UTF-8 before matching language tags.
        let locale = locale
            .split(['.', '@'])
            .next()
            .unwrap_or_default()
            .replace('_', "-");
        fn primary(tag: &str) -> &str {
            tag.split('-').next().unwrap_or_default()
        }
        // For a shared primary language, manifest order breaks ties after exact matches.
        let system = MODES[1..]
            .iter()
            .position(|id| id.eq_ignore_ascii_case(&locale))
            .or_else(|| {
                MODES[1..]
                    .iter()
                    .position(|id| primary(id).eq_ignore_ascii_case(primary(&locale)))
            })
            .map_or(FALLBACK, |index| index + 1);
        Self { system }
    }

    pub fn modes(&self) -> &'static [&'static str] {
        MODES
    }

    pub fn saved_mode(&self, dir: &Path) -> i32 {
        // Language tags survive menu reordering across builds.
        let value = fs::read_to_string(dir.join("language.txt")).unwrap_or_default();
        let tag = value.trim_start_matches('\u{feff}').trim();
        MODES
            .iter()
            .position(|id| id.eq_ignore_ascii_case(tag))
            .unwrap_or(0) as i32
    }

    /// Tries the selected language, then the fallback, then the key itself.
    pub fn get<'a>(&self, mode: i32, key: &'a str) -> &'a str {
        let index = mode as usize;
        let current = if (1..WORDS.len()).contains(&index) {
            index
        } else {
            self.system
        };
        let lookup = |dict: Dict| {
            dict.binary_search_by(|(name, _)| name.cmp(&key))
                .ok()
                .map(|i| dict[i].1)
        };
        lookup(WORDS[current])
            .or_else(|| lookup(WORDS[FALLBACK]))
            .unwrap_or(key)
    }

    /// Translates application keys while preserving system diagnostics on separate lines.
    pub fn error(&self, mode: i32, error: &anyhow::Error) -> String {
        error
            .chain()
            .map(|cause| {
                cause
                    .to_string()
                    .lines()
                    .map(|line| self.get(mode, line))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_languages() {
        let catalog = Catalog::load("");
        assert_eq!(MODES.len(), WORDS.len());
        assert_eq!(catalog.system, FALLBACK);
        for (index, dict) in WORDS.iter().enumerate().skip(1) {
            let tag = MODES[index];
            assert_eq!(dict.len(), WORDS[FALLBACK].len(), "{tag}");
            for (&(key, value), &(expected, _)) in dict.iter().zip(WORDS[FALLBACK]) {
                assert_eq!(key, expected, "{tag}");
                assert!(!value.trim().is_empty(), "{tag}: {key}");
                assert_eq!(catalog.get(index as i32, key), value);
            }
        }
    }

    #[test]
    fn package_descriptions_match_about() {
        let en = Catalog::load("en-US").get(0, "about.description");
        let zh = Catalog::load("zh-CN").get(0, "about.description");
        assert_eq!(env!("CARGO_PKG_DESCRIPTION"), en);

        let nfpm = include_str!("../packaging/linux/nfpm.yaml");
        let desktop = include_str!("../packaging/linux/uestclink.desktop");
        for (file, prefix, text) in [
            (nfpm, "description: ", en),
            (desktop, "Comment=", en),
            (desktop, "Comment[zh_CN]=", zh),
        ] {
            assert_eq!(
                file.lines().find_map(|s| s.strip_prefix(prefix)),
                Some(text)
            );
        }

        let plist = include_str!("../packaging/macos/Info.plist");
        let (_, usage) = plist
            .split_once("<key>NSLocalNetworkUsageDescription</key>")
            .unwrap();
        assert!(
            usage
                .trim_start()
                .starts_with(&format!("<string>{en}</string>"))
        );
        let english = include_str!("../packaging/macos/en.lproj/InfoPlist.strings");
        let chinese = include_str!("../packaging/macos/zh-Hans.lproj/InfoPlist.strings");
        for (strings, text) in [(english, en), (chinese, zh)] {
            let line = format!(r#""NSLocalNetworkUsageDescription" = "{text}";"#);
            assert!(strings.lines().any(|s| s.trim() == line));
        }
    }

    #[test]
    fn system_locale_and_saved_selection() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("language.txt");
        let catalog = Catalog::load("unknown");
        assert_eq!(catalog.saved_mode(temp.path()), 0);
        assert_eq!(catalog.get(0, "unknown"), "unknown");
        for (index, tag) in MODES.iter().enumerate().skip(1) {
            let locale = format!("{}.UTF-8", tag.replace('-', "_").to_ascii_uppercase());
            assert_eq!(Catalog::load(&locale).system, index);
            fs::write(&path, format!("\u{feff}{tag}\n")).unwrap();
            assert_eq!(catalog.saved_mode(temp.path()), index as i32);
        }
        fs::write(path, "unknown").unwrap();
        assert_eq!(catalog.saved_mode(temp.path()), 0);
    }
}
