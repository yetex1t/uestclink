//! Parses gateway replies and extracts login parameters from portal pages.

use crate::status::NetworkStatus as State;
use regex::Regex;
use serde::Deserialize;
use std::net::Ipv4Addr;
use std::sync::LazyLock;
use url::Url;

pub(super) const JSONP_CALLBACK: &str = "uestclink";
pub(super) type Response<T> = Result<T, State>;

// Gateway messages can vary by locale. Only protocol codes determine login state.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum GatewayCode {
    Ok,
    NotOnlineError,
    IpAlreadyOnlineError,
    SpeedLimitError,
    PasswordError,
    UserNotExist,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Deserialize)]
pub(super) struct GatewayReply {
    pub(super) error: GatewayCode,
    pub(super) online_ip: Option<String>,
    pub(super) client_ip: Option<String>,
    pub(super) challenge: Option<String>,
}

impl GatewayReply {
    pub(super) fn state(&self) -> State {
        match self.error {
            GatewayCode::Ok => State::Online,
            GatewayCode::NotOnlineError => State::Offline,
            GatewayCode::SpeedLimitError => State::RateLimited,
            GatewayCode::PasswordError | GatewayCode::UserNotExist => State::Rejected,
            // Already-online is only meaningful on login, where we recheck the session.
            GatewayCode::IpAlreadyOnlineError | GatewayCode::Unknown => State::Unknown,
        }
    }
}

/// Accepts raw JSON or a call to the callback requested by this client.
pub(super) fn parse_jsonp(text: &str) -> Response<GatewayReply> {
    let text = text.trim().trim_start_matches('\u{feff}').trim();
    let body = if text.starts_with('{') {
        text
    } else {
        text.strip_prefix(JSONP_CALLBACK)
            .and_then(|s| s.trim().strip_prefix('('))
            .and_then(|s| s.trim_end_matches(';').trim_end().strip_suffix(')'))
            .ok_or(State::Unexpected)?
    };
    serde_json::from_str(body).map_err(|_| State::Unexpected)
}

pub(super) fn ip_ok(s: &str) -> bool {
    s.parse::<Ipv4Addr>()
        .is_ok_and(|v| !v.is_unspecified() && !v.is_broadcast() && !v.is_loopback())
}

fn valid_ac(s: &str) -> bool {
    s.len() <= 8 && s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u32>().is_ok_and(|i| i > 0)
}

pub(super) enum PageField {
    AccessController,
    ClientIp,
}

struct FieldPatterns {
    key: Regex,
    inline: Regex,
    valid: fn(&str) -> bool,
}

impl PageField {
    /// Reads a validated input value, falling back to the page's inline configuration.
    pub(super) fn extract(self, html: &str) -> Option<String> {
        static CONTROLLER: LazyLock<FieldPatterns> = LazyLock::new(|| FieldPatterns {
            key: Regex::new(r#"(?i)\b(?:name|id)\s*=\s*['"](?:ac_id|acid)['"]"#)
                .expect("valid controller field pattern"),
            inline: Regex::new(
                r#"(?i)\b(?:ac_id|acid)\b['"]?\s*:\s*['"]?([0-9]{1,8})['"]?\s*(?:[,}\r\n;]|$)"#,
            )
            .expect("valid inline controller pattern"),
            valid: valid_ac,
        });
        static CLIENT_IP: LazyLock<FieldPatterns> = LazyLock::new(|| FieldPatterns {
            key: Regex::new(r#"(?i)\bid\s*=\s*['"](?:user_ip|online_ip|v46ip)['"]"#)
                .expect("valid IP field pattern"),
            inline: Regex::new(r#"(?i)\bip\b['"]?\s*:\s*['"]([0-9.]+)['"]"#)
                .expect("valid inline IP pattern"),
            valid: ip_ok,
        });
        static INPUT: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?i)<input\b[^>]*>").expect("valid input tag pattern"));
        static VALUE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?i)\bvalue\s*=\s*['"]([^'"]+)['"]"#).expect("valid input value pattern")
        });

        let patterns = match self {
            Self::AccessController => &*CONTROLLER,
            Self::ClientIp => &*CLIENT_IP,
        };
        // Match both attributes in one tag, regardless of their order.
        for tag in INPUT.find_iter(html) {
            if patterns.key.is_match(tag.as_str())
                && let Some(value) = VALUE.captures(tag.as_str())
                && (patterns.valid)(&value[1])
            {
                return Some(value[1].to_owned());
            }
        }
        // Some portal themes publish these values only in inline configuration.
        patterns
            .inline
            .captures(html)
            .filter(|value| (patterns.valid)(&value[1]))
            .map(|value| value[1].to_owned())
    }
}

/// Prefers the redirect URL's controller ID over the page template's value.
pub(super) fn access_id(page: &Url, html: &str) -> Option<String> {
    page.query_pairs()
        .find(|(k, v)| k.eq_ignore_ascii_case("ac_id") && valid_ac(v))
        .map(|(_, v)| v.into_owned())
        .or_else(|| PageField::AccessController.extract(html))
}
