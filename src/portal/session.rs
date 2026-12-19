//! Keeps redirects, cookies and login attempts scoped to one adapter.

use super::auth::{self, LoginFields};
use super::profile::{Profile, WIFI_HOST, WIFI_IP};
use super::response::{self, GatewayCode, GatewayReply, JSONP_CALLBACK, PageField, Response};
use super::transport::{Client, HttpResponse};
use crate::config::{Kind, Settings};
use crate::net::Binding;
use crate::status::NetworkStatus as State;
use std::borrow::Cow;
use std::time::UNIX_EPOCH;
use url::Url;

fn address(base: &Url, path: &str, params: &[(&str, &str)]) -> Url {
    let mut url = base
        .join(path)
        .expect("portal paths are relative to an HTTP origin");
    url.query_pairs_mut().extend_pairs(params);
    url
}

struct Session<'a> {
    client: Client,
    profile: &'a Profile,
    origin: Url,
}

impl Session<'_> {
    /// Restricts wired requests to one origin. Wi-Fi also accepts its known host and IP.
    fn allowed(&self, url: &Url) -> bool {
        url.username().is_empty()
            && url.password().is_none()
            && (url.origin() == self.origin.origin()
                || self.profile.kind == Kind::Wifi
                    && matches!(url.scheme(), "http" | "https")
                    && url.port().is_none()
                    && matches!(url.host_str(), Some(WIFI_HOST | WIFI_IP)))
    }

    async fn send(&mut self, url: Url, page: Option<&Url>) -> Response<HttpResponse> {
        if !self.allowed(&url) {
            return Err(State::Unexpected);
        }
        self.client
            .get(&url, page)
            .await
            .map_err(|_| State::Unreachable)
    }

    /// Follows page redirects within the allowed origins and blocks HTTPS downgrades.
    async fn page(&mut self, mut url: Url) -> Response<(Url, String)> {
        let limit = if self.profile.kind == Kind::Wifi {
            5
        } else {
            2
        };
        for i in 0..limit {
            let HttpResponse { code, body, next } = self.send(url.clone(), None).await?;
            if (200..300).contains(&code) {
                return Ok((url, body));
            }
            let Some(next) = next else { break };
            if !(300..400).contains(&code)
                || !self.allowed(&next)
                || i + 1 == limit
                || (url.scheme() == "https" && next.scheme() != "https")
            {
                break;
            }
            url = next;
        }
        Ok((url, String::new()))
    }

    async fn json(&mut self, mut url: Url, page: Option<&Url>) -> Response<GatewayReply> {
        // Vary the query string to avoid cached gateway replies.
        let time = UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_millis()
            .to_string();
        url.query_pairs_mut()
            .append_pair("callback", JSONP_CALLBACK)
            .append_pair("_", &time);
        let HttpResponse { code, body, .. } = self.send(url, page).await?;
        match code {
            429 => Err(State::RateLimited),
            200..300 => response::parse_jsonp(&body),
            _ => Err(State::Unexpected),
        }
    }

    async fn run(mut self, login: Option<&Settings>) -> Response<State> {
        let wifi = self.profile.kind == Kind::Wifi;
        // Wi-Fi discovers the gateway from redirects. Wired profiles already specify the origin.
        let (gateway, mut html) = if wifi {
            self.page(self.origin.clone()).await?
        } else {
            (self.origin.clone(), String::new())
        };
        let ac = if wifi {
            if html.trim().is_empty() {
                None
            } else {
                response::access_id(&gateway, &html)
            }
        } else {
            Some(self.profile.ac.into())
        };
        // Only an explicit offline response permits a login attempt.
        let status_url = gateway
            .join("/cgi-bin/rad_user_info")
            .map_err(|_| State::Unexpected)?;
        let data = self.json(status_url.clone(), None).await?;
        let state = data.state();
        if state != State::Offline {
            return Ok(state);
        }
        // An active session can be verified even when the login page omits the AC ID.
        let ac = ac.ok_or(State::MissingAc)?;
        // A status-only probe stops before requesting a login challenge.
        let Some(settings) = login else {
            return Ok(State::Offline);
        };
        let mut page = gateway.clone();
        if !wifi {
            page = address(
                &gateway,
                "/srun_portal_pc",
                &[("ac_id", &ac), ("theme", "pro")],
            );
            html = self.page(page.clone()).await?.1;
        }
        // An explicit provider takes precedence over the profile default.
        let username = if settings.username.contains('@') {
            Cow::Borrowed(settings.username.as_str())
        } else {
            Cow::Owned(format!("{}{}", settings.username, self.profile.suffix))
        };
        // Some portal themes omit the address. Try the status reply before asking the gateway.
        let mut ip = PageField::ClientIp
            .extract(&html)
            .or_else(|| {
                [data.online_ip, data.client_ip]
                    .into_iter()
                    .flatten()
                    .find(|s| response::ip_ok(s))
            })
            .unwrap_or_default();
        let challenge = self
            .json(
                address(
                    &gateway,
                    "/cgi-bin/get_challenge",
                    &[
                        ("username", &username),
                        ("ip", if ip.is_empty() { "0.0.0.0" } else { &ip }),
                    ],
                ),
                Some(&page),
            )
            .await?;
        if challenge.state() != State::Online {
            return Ok(challenge.state());
        }
        let secret = challenge.challenge.as_deref().ok_or(State::Unexpected)?;
        // The challenge gives the gateway's latest view of the client address.
        if let Some(client_ip) = challenge.client_ip.filter(|ip| response::ip_ok(ip)) {
            ip = client_ip;
        }
        if secret.is_empty() || secret.len() > 256 || !response::ip_ok(&ip) {
            return Err(State::Unexpected);
        }
        let LoginFields {
            info,
            digest,
            checksum,
        } = auth::login_fields(&username, &settings.password, &ip, &ac, secret);
        let os = match std::env::consts::OS {
            "windows" => "Windows",
            "macos" => "Mac OS",
            _ => "Linux",
        };
        let result = self
            .json(
                address(
                    &gateway,
                    "/cgi-bin/srun_portal",
                    &[
                        ("action", "login"),
                        ("username", &username),
                        ("password", &format!("{{MD5}}{digest}")),
                        ("ac_id", &ac),
                        ("ip", &ip),
                        ("chksum", &checksum),
                        ("info", &info),
                        ("n", "200"),
                        ("type", "1"),
                        ("os", os),
                        ("name", os),
                        ("double_stack", "0"),
                    ],
                ),
                Some(&page),
            )
            .await?;
        if matches!(
            result.error,
            GatewayCode::Ok | GatewayCode::IpAlreadyOnlineError
        ) {
            // Confirm the session before reporting a successful login.
            return Ok(self.json(status_url, None).await?.state());
        }
        Ok(result.state())
    }
}

/// Checks one link in a fresh session so cookies cannot carry over between adapters.
/// Passing no credentials limits the probe to a status check.
pub async fn probe(binding: &Binding, profile: &Profile, login: Option<&Settings>) -> State {
    let Ok(client) = Client::new(binding, profile.portal_ip()) else {
        return State::Unreachable;
    };
    let origin = Url::parse(&format!("http://{}", profile.host))
        .expect("built-in profiles have valid HTTP hosts");
    Session {
        client,
        profile,
        origin,
    }
    .run(login)
    .await
    .unwrap_or_else(|s| s)
}

#[cfg(test)]
mod tests;
