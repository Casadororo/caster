//! The Claude quota (architecture §7.7, R-CRED-01), ported from the cockpit's `quota.rs`.
//!
//! - The token is read only at fetch time, from the CLI's own credential store: `<claude home>/.credentials.json`,
//!   and on macOS the Keychain when that file is absent (fact V8). `security` runs with piped output, so the token
//!   never reaches an inherited terminal.
//! - It is held in a [`Secret`] and sent only to the pinned host, [`PINNED_HOSTS`], over https, with redirects
//!   disabled and no proxy, so no other host ever sees the request.
//! - Errors are fixed strings (`no credentials`, `token expired …`, `request failed: timeout|network|error`,
//!   `http <n>`, `bad json`); a [`Usage`] holds numbers only.
//! - A local test endpoint exists only with the non-default feature `canary-endpoint`.

use crate::{ClaudeHome, ClaudeQuota};
use caster_contracts::economy::{Usage, Window};
use caster_contracts::secret::Secret;
use caster_contracts::{CasterError, ErrorCode};
use chrono::Utc;
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;

/// The usage endpoint. Its host is the only one a Claude token is ever sent to.
pub const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";

/// The hosts the Claude provider may reach. Configuration may choose among pinned hosts, never supply one (§2).
pub const PINNED_HOSTS: &[&str] = &["api.anthropic.com"];

const BETA: &str = "oauth-2025-04-20";
const TIMEOUT: Duration = Duration::from_secs(15);
/// The largest usage body read; the real one is a few hundred bytes.
const BODY_LIMIT: u64 = 1024 * 1024;
const CREDENTIALS_FILE: &str = ".credentials.json";
#[cfg(target_os = "macos")]
const KEYCHAIN_SERVICE: &str = "Claude Code-credentials";

/// Where the usage request goes.
/// The marker of the local test endpoint, carried in the messages of its constructor so that it exists only in
/// builds with `canary-endpoint`: `xtask guard-scan` (GS002) proves it absent from release builds.
#[cfg(feature = "canary-endpoint")]
const CANARY_ENDPOINT: &str = "caster-canary-endpoint";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum Endpoint {
    /// [`USAGE_URL`], over https.
    #[default]
    Pinned,
    /// A loopback test endpoint (`canary-endpoint` only).
    #[cfg(feature = "canary-endpoint")]
    Local(String),
}

impl ClaudeQuota {
    /// The URL the token is sent to: [`USAGE_URL`] for every client a release build can make.
    ///
    /// ```
    /// use caster_claude::{ClaudeHome, ClaudeQuota, quota::USAGE_URL};
    /// assert_eq!(ClaudeQuota::new(ClaudeHome::at("home")).endpoint(), USAGE_URL);
    /// ```
    ///
    /// The local test endpoint's constructor exists only with the non-default feature `canary-endpoint`, so
    /// without it this does not compile:
    ///
    #[cfg_attr(not(feature = "canary-endpoint"), doc = "```compile_fail")]
    #[cfg_attr(feature = "canary-endpoint", doc = "```")]
    /// use caster_claude::{ClaudeHome, ClaudeQuota};
    /// let q = ClaudeQuota::with_local_endpoint(ClaudeHome::at("home"), "http://127.0.0.1:9/u").unwrap();
    /// assert_eq!(q.endpoint(), "http://127.0.0.1:9/u");
    /// ```
    pub fn endpoint(&self) -> &str {
        match &self.endpoint {
            Endpoint::Pinned => USAGE_URL,
            #[cfg(feature = "canary-endpoint")]
            Endpoint::Local(u) => u,
        }
    }

    /// A quota client pointed at a local test endpoint: `http://127.0.0.1:<port>/…`, `http://localhost:<port>/…` or
    /// `http://[::1]:<port>/…`; any other host is refused. Tests only: the constructor exists only with the
    /// non-default feature `canary-endpoint`, which release builds never enable.
    #[cfg(feature = "canary-endpoint")]
    pub fn with_local_endpoint(home: ClaudeHome, url: &str) -> Result<Self, CasterError> {
        let uri: ureq::http::Uri = url.parse().map_err(|_| {
            CasterError::new(
                ErrorCode::Usage,
                format!("{CANARY_ENDPOINT}: the local endpoint is not a URL"),
            )
        })?;
        let loopback = matches!(uri.host(), Some("127.0.0.1" | "localhost" | "[::1]" | "::1"));
        let plain = uri.scheme_str() == Some("http") && !uri.authority().is_some_and(|a| a.as_str().contains('@'));
        if !(loopback && plain) {
            return Err(CasterError::new(
                ErrorCode::PolicyDenied,
                format!("{CANARY_ENDPOINT}: the local endpoint must be http on a loopback address"),
            ));
        }
        let mut q = Self::new(home);
        q.endpoint = Endpoint::Local(url.to_string());
        Ok(q)
    }

    /// Reads the token and fetches the windows.
    pub(crate) fn fetch(&self) -> Result<Usage, CasterError> {
        let local = match &self.endpoint {
            Endpoint::Pinned => {
                check_pinned(USAGE_URL)?;
                false
            }
            #[cfg(feature = "canary-endpoint")]
            Endpoint::Local(_) => true,
        };
        let token = read_token(&self.home)?;
        let auth = Secret::new(format!("Bearer {}", token.expose()));
        drop(token);
        let mut resp = agent(local)
            .get(self.endpoint())
            .header("Authorization", auth.expose())
            .header("anthropic-beta", BETA)
            .header("User-Agent", concat!("caster/", env!("CARGO_PKG_VERSION")))
            .call()
            .map_err(|e| request_failed(&e))?;
        drop(auth);
        let status = resp.status().as_u16();
        if status != 200 {
            let code = if matches!(status, 401 | 403) {
                ErrorCode::ProviderAuth
            } else {
                ErrorCode::ProviderUnavailable
            };
            return Err(CasterError::new(code, format!("http {status}")));
        }
        let body: Value = resp
            .body_mut()
            .with_config()
            .limit(BODY_LIMIT)
            .read_json()
            .map_err(|_| CasterError::new(ErrorCode::ProviderUnavailable, "bad json"))?;
        Ok(parse_claude(&body))
    }
}

/// Refuses a URL that is not https on a pinned host (default port, no user info).
pub fn check_pinned(url: &str) -> Result<(), CasterError> {
    let refuse = || {
        CasterError::new(
            ErrorCode::PolicyDenied,
            "the quota request may only go to the pinned host",
        )
    };
    let uri: ureq::http::Uri = url.parse().map_err(|_| refuse())?;
    let authority = uri.authority().ok_or_else(refuse)?;
    let host_ok = uri.host().is_some_and(|h| PINNED_HOSTS.contains(&h));
    let port_ok = uri.port_u16().is_none_or(|p| p == 443);
    if uri.scheme_str() == Some("https") && host_ok && port_ok && !authority.as_str().contains('@') {
        Ok(())
    } else {
        Err(refuse())
    }
}

/// The http client: https only (except the loopback test endpoint), no redirects, no proxy, status codes as
/// responses, a global timeout.
fn agent(local: bool) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(!local)
        .max_redirects(0)
        .save_redirect_history(false)
        .proxy(None)
        .http_status_as_error(false)
        .timeout_global(Some(TIMEOUT))
        .build()
        .into()
}

/// The fixed message of a failed request.
fn request_failed(e: &ureq::Error) -> CasterError {
    let kind = match e {
        ureq::Error::Timeout(_) => "timeout",
        ureq::Error::Io(_) | ureq::Error::ConnectionFailed | ureq::Error::HostNotFound => "network",
        _ => "error",
    };
    CasterError::new(ErrorCode::ProviderUnavailable, format!("request failed: {kind}"))
}

/// The OAuth entry of the credential store. Only the access token and its expiry are kept; every other field
/// (the refresh token among them) is skipped by the parser, never held.
#[derive(Deserialize, Default)]
#[serde(default)]
struct CredentialStore {
    #[serde(rename = "claudeAiOauth")]
    oauth: Option<OAuthEntry>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct OAuthEntry {
    #[serde(rename = "accessToken")]
    access_token: Option<String>,
    #[serde(rename = "expiresAt")]
    expires_at: Option<i64>,
}

/// The access token, read now from the CLI's store.
fn read_token(home: &ClaudeHome) -> Result<Secret, CasterError> {
    let auth = |m: &'static str| CasterError::new(ErrorCode::ProviderAuth, m);
    let raw = read_store(home).ok_or_else(|| auth("no credentials"))?;
    let store: CredentialStore = serde_json::from_str(raw.expose()).map_err(|_| auth("no credentials"))?;
    drop(raw);
    let oauth = store.oauth.ok_or_else(|| auth("no credentials"))?;
    if let Some(exp) = oauth.expires_at
        && exp <= Utc::now().timestamp_millis()
    {
        return Err(auth("token expired (Claude Code refreshes it)"));
    }
    match oauth.access_token {
        Some(t) if !t.is_empty() => Ok(Secret::new(t)),
        _ => Err(auth("no access token")),
    }
}

/// The store's text: the credentials file, else (macOS, default home only) the Keychain entry.
fn read_store(home: &ClaudeHome) -> Option<Secret> {
    if let Ok(text) = std::fs::read_to_string(home.root.join(CREDENTIALS_FILE)) {
        return Some(Secret::new(text));
    }
    keychain(home)
}

/// The Keychain entry of the default Claude home. A custom `CLAUDE_CONFIG_DIR` keys its entry to that directory
/// in a way the documentation does not name (V8), so it is not guessed: the quota then reads `unknown`.
#[cfg(target_os = "macos")]
fn keychain(home: &ClaudeHome) -> Option<Secret> {
    let default = dirs::home_dir().map(|h| h.join(".claude"))?;
    if home.root != default {
        return None;
    }
    let mut cmd = std::process::Command::new("security");
    cmd.args(["find-generic-password", "-s", KEYCHAIN_SERVICE, "-w"]);
    let done = crate::proc::run(cmd, Duration::from_secs(10)).ok()?;
    if !done.success {
        return None;
    }
    let text = String::from_utf8(done.stdout).ok()?;
    Some(Secret::new(text))
}

#[cfg(not(target_os = "macos"))]
fn keychain(_home: &ClaudeHome) -> Option<Secret> {
    None
}

/// The windows of a usage body: `5h`, `week` and, when the account has one, `week opus`.
pub fn parse_claude(body: &Value) -> Usage {
    let mut windows = Vec::new();
    for (key, label) in [
        ("five_hour", "5h"),
        ("seven_day", "week"),
        ("seven_day_opus", "week opus"),
    ] {
        let w = &body[key];
        if let Some(used) = w["utilization"].as_f64() {
            let mut win = Window::default();
            win.label = label.into();
            win.used = used;
            win.resets = w["resets_at"].as_str().and_then(crate::util::parse_time);
            windows.push(win);
        }
    }
    let mut u = Usage::default();
    u.provider = "claude".into();
    u.windows = windows;
    u.read_at = Utc::now();
    u
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_body_gives_two_windows() {
        let body: Value = serde_json::from_str(
            r#"{"five_hour":{"utilization":2.0,"resets_at":"2026-11-01T21:49:59.628484+00:00"},
                "seven_day":{"utilization":18.0,"resets_at":"2026-11-07T08:59:59+00:00"},"seven_day_opus":null}"#,
        )
        .unwrap();
        let u = parse_claude(&body);
        assert_eq!(u.windows.len(), 2);
        assert_eq!(u.windows[0].label, "5h");
        assert!((u.windows[1].used - 18.0).abs() < 1e-9);
        assert!(u.windows[0].resets.is_some());
        assert_eq!(u.provider, "claude");
    }

    #[test]
    fn claude_quota_client_is_https_only_without_redirects() {
        let a = agent(false);
        assert!(a.config().https_only());
        assert_eq!(a.config().max_redirects(), 0);
        assert!(a.config().proxy().is_none());
        assert!(!a.config().http_status_as_error());
    }

    #[test]
    fn claude_quota_reads_only_the_oauth_entry() {
        let dir = tempfile::tempdir().unwrap();
        let home = ClaudeHome {
            root: dir.path().to_path_buf(),
        };
        let err = read_token(&home).err().unwrap();
        assert_eq!(
            (err.code, err.message.as_str()),
            (ErrorCode::ProviderAuth, "no credentials")
        );

        let value = format!("value-{}", std::process::id());
        let later = Utc::now().timestamp_millis() + 3_600_000;
        let body =
            format!(r#"{{"claudeAiOauth":{{"accessToken":"{value}","expiresAt":{later},"scopes":["a"]}},"other":1}}"#);
        std::fs::write(dir.path().join(CREDENTIALS_FILE), body).unwrap();
        assert_eq!(read_token(&home).ok().unwrap().expose(), value);

        let earlier = Utc::now().timestamp_millis() - 1;
        let body = format!(r#"{{"claudeAiOauth":{{"accessToken":"{value}","expiresAt":{earlier}}}}}"#);
        std::fs::write(dir.path().join(CREDENTIALS_FILE), body).unwrap();
        let err = read_token(&home).err().unwrap();
        assert_eq!(err.message, "token expired (Claude Code refreshes it)");

        std::fs::write(dir.path().join(CREDENTIALS_FILE), r#"{"claudeAiOauth":{}}"#).unwrap();
        assert_eq!(read_token(&home).err().unwrap().message, "no access token");
    }
}
