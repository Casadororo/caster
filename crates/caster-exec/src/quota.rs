//! The Kimi Code quota (R-CRED-01), the Kimi half of the cockpit's quota reader with its behaviour kept.
//!
//! - The token is read only at fetch time, from the CLI's own store in the executor home
//!   (`<home>/credentials/*.json`, fields `access_token` and `expires_at`); every other field is skipped by the
//!   parser, never held. It is wrapped in a [`Secret`] at once.
//! - The base URL is the vendor config's `base_url` ending in `/coding/v1`, else the default. Config may choose
//!   among the pinned hosts ([`PINNED_HOSTS`]), never supply one: an unpinned host, plain http, another port,
//!   user info or a path not ending in `/coding/v1` is refused before any request.
//! - The client is https only, follows no redirects, uses no proxy and has a global timeout.
//! - Errors are fixed strings (`no credentials`, `bad credentials`, `no access token`, `token expired …`,
//!   `request failed: timeout|network|error`, `http <n>`, `bad json`); a [`Usage`] holds numbers only.
//! - A local test endpoint exists only with the non-default feature `canary-endpoint`.

use caster_contracts::economy::{Usage, Window};
use caster_contracts::secret::Secret;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::QuotaSource;
use chrono::Utc;
use serde::Deserialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The hosts the Kimi quota may reach: the vendor's documented coding endpoint host, and the one the origin's
/// reader used by default.
pub const PINNED_HOSTS: &[&str] = &["api.kimi.com", "api.kimi.ai"];

/// The base URL when the vendor config names none.
pub const DEFAULT_BASE_URL: &str = "https://api.kimi.ai/coding/v1";

/// The path every base URL ends in.
pub const BASE_PATH: &str = "/coding/v1";

/// The CLI version the request identifies as (the vendor's endpoint expects its own client headers).
const CLIENT_VERSION: &str = "2.3.3";
const TIMEOUT: Duration = Duration::from_secs(15);
/// The largest usage body read; the real one is a few hundred bytes.
const BODY_LIMIT: u64 = 1024 * 1024;

/// The marker of the local test endpoint, in the messages of its constructor, so that it exists only in builds
/// with `canary-endpoint` (`xtask guard-scan` proves it absent from release builds).
#[cfg(feature = "canary-endpoint")]
const CANARY_ENDPOINT: &str = "caster-canary-endpoint";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum Endpoint {
    /// The vendor config's base URL (checked against the pinned hosts), else [`DEFAULT_BASE_URL`].
    #[default]
    Pinned,
    /// A loopback test base URL (`canary-endpoint` only).
    #[cfg(feature = "canary-endpoint")]
    Local(String),
}

/// The quota of a Kimi Code executor, read with the token its CLI keeps in the executor home.
#[derive(Debug, Clone)]
pub struct KimiQuota {
    name: String,
    home: PathBuf,
    endpoint: Endpoint,
}

impl KimiQuota {
    /// The quota of the executor `name`, whose vendor home is `home`.
    pub fn new(name: &str, home: &Path) -> Self {
        Self {
            name: name.to_string(),
            home: home.to_path_buf(),
            endpoint: Endpoint::Pinned,
        }
    }

    /// The usage URL the token would be sent to: `<base>/usages`, where the base is pinned (or, with the
    /// `canary-endpoint` feature only, a loopback test URL).
    ///
    /// ```
    /// let q = caster_exec::quota::KimiQuota::new("kimi", std::path::Path::new("no-such-home"));
    /// assert_eq!(q.usage_url().unwrap(), "https://api.kimi.ai/coding/v1/usages");
    /// ```
    ///
    /// Without the feature, the local constructor does not exist:
    ///
    #[cfg_attr(not(feature = "canary-endpoint"), doc = "```compile_fail")]
    #[cfg_attr(feature = "canary-endpoint", doc = "```")]
    /// let home = std::path::Path::new("h");
    /// let q = caster_exec::quota::KimiQuota::with_local_endpoint("kimi", home, "http://127.0.0.1:9/coding/v1").unwrap();
    /// assert_eq!(q.usage_url().unwrap(), "http://127.0.0.1:9/coding/v1/usages");
    /// ```
    pub fn usage_url(&self) -> Result<String, CasterError> {
        let base = match &self.endpoint {
            Endpoint::Pinned => {
                let base = base_url(&self.home.join("config.toml"));
                check_pinned(&base)?;
                base
            }
            #[cfg(feature = "canary-endpoint")]
            Endpoint::Local(u) => u.clone(),
        };
        Ok(format!("{}/usages", base.trim_end_matches('/')))
    }

    /// A quota client pointed at a local test base URL: `http://127.0.0.1:<port>/…`, `http://localhost:<port>/…`
    /// or `http://[::1]:<port>/…`; any other host is refused. Tests only: the constructor exists only with the
    /// non-default feature `canary-endpoint`, which release builds never enable.
    #[cfg(feature = "canary-endpoint")]
    pub fn with_local_endpoint(name: &str, home: &Path, base: &str) -> Result<Self, CasterError> {
        let uri: ureq::http::Uri = base.parse().map_err(|_| {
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
        let mut q = Self::new(name, home);
        q.endpoint = Endpoint::Local(base.to_string());
        Ok(q)
    }

    /// Reads the token and fetches the windows.
    fn fetch(&self) -> Result<Usage, CasterError> {
        let local = !matches!(self.endpoint, Endpoint::Pinned);
        let url = self.usage_url()?;
        let token = read_token(&self.home)?;
        let auth = Secret::new(format!("Bearer {}", token.expose()));
        drop(token);
        let device = std::fs::read_to_string(self.home.join("device_id")).unwrap_or_default();
        let device: String = device
            .trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        let (model, os_version) = platform();
        let mut resp = agent(local)
            .get(&url)
            .header("Authorization", auth.expose())
            .header("User-Agent", &format!("kimi-code-cli/{CLIENT_VERSION}"))
            .header("X-Msh-Platform", "kimi_code_cli")
            .header("X-Msh-Version", CLIENT_VERSION)
            .header("X-Msh-Device-Name", &self.name)
            .header("X-Msh-Device-Model", model)
            .header("X-Msh-Os-Version", os_version)
            .header("X-Msh-Device-Id", &device)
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
        let mut u = parse_kimi(&body);
        u.provider = self.name.clone();
        Ok(u)
    }
}

impl QuotaSource for KimiQuota {
    fn name(&self) -> &str {
        &self.name
    }

    fn read(&self) -> Result<Usage, CasterError> {
        self.fetch()
    }
}

/// The device model and OS version headers, as the vendor CLI derives them from the platform.
fn platform() -> (&'static str, &'static str) {
    let model = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "Windows AMD64",
        ("windows", "aarch64") => "Windows ARM64",
        ("macos", "aarch64") => "Darwin arm64",
        ("macos", _) => "Darwin x86_64",
        ("linux", "aarch64") => "Linux aarch64",
        ("linux", _) => "Linux x86_64",
        _ => "Unknown",
    };
    let version = if cfg!(windows) { "10" } else { "" };
    (model, version)
}

/// The base URL of the vendor config (a `base_url = "…/coding/v1"` line), else [`DEFAULT_BASE_URL`].
fn base_url(config: &Path) -> String {
    let Ok(text) = std::fs::read_to_string(config) else {
        return DEFAULT_BASE_URL.to_string();
    };
    text.lines()
        .map(str::trim)
        .find(|l| l.starts_with("base_url") && l.ends_with(&format!("{BASE_PATH}\"")))
        .and_then(|l| l.split_once('='))
        .map(|(_, v)| v.trim().trim_matches('"').to_string())
        .unwrap_or_else(|| DEFAULT_BASE_URL.to_string())
}

/// Refuses a base URL that is not https on a pinned host (default port, no user info) with a path ending in
/// `/coding/v1`.
pub fn check_pinned(base: &str) -> Result<(), CasterError> {
    let refuse = || {
        CasterError::new(
            ErrorCode::PolicyDenied,
            "the quota request may only go to a pinned host",
        )
    };
    let uri: ureq::http::Uri = base.parse().map_err(|_| refuse())?;
    let authority = uri.authority().ok_or_else(refuse)?;
    let host_ok = uri.host().is_some_and(|h| PINNED_HOSTS.contains(&h));
    let port_ok = uri.port_u16().is_none_or(|p| p == 443);
    let path_ok = uri.path().trim_end_matches('/').ends_with(BASE_PATH) && uri.query().is_none();
    if uri.scheme_str() == Some("https") && host_ok && port_ok && path_ok && !authority.as_str().contains('@') {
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

/// The two fields kept from the credential file; every other field (the refresh token among them) is skipped.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Credential {
    access_token: Option<String>,
    expires_at: Option<f64>,
}

/// The access token, read now from the first `*.json` of `<home>/credentials/`.
fn read_token(home: &Path) -> Result<Secret, CasterError> {
    let auth = |m: &'static str| CasterError::new(ErrorCode::ProviderAuth, m);
    let folder = home.join("credentials");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&folder)
        .map_err(|_| auth("no credentials"))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json") && p.is_file())
        .collect();
    files.sort();
    let file = files.into_iter().next().ok_or_else(|| auth("no credentials"))?;
    let raw = Secret::new(std::fs::read_to_string(&file).map_err(|_| auth("bad credentials"))?);
    let cred: Credential = serde_json::from_str(raw.expose()).map_err(|_| auth("bad credentials"))?;
    drop(raw);
    let token = Secret::new(cred.access_token.unwrap_or_default());
    if token.is_empty() {
        return Err(auth("no access token"));
    }
    if cred.expires_at.unwrap_or(0.0) <= (Utc::now().timestamp() + 10) as f64 {
        return Err(auth("token expired (refreshes when the executor CLI runs)"));
    }
    Ok(token)
}

/// The windows of a usage body: `5h` and `month`, in percent.
pub fn parse_kimi(body: &Value) -> Usage {
    let u = &body["usages"];
    let mut windows = Vec::new();
    for (key, label) in [("limit_5h", "5h"), ("limit_month_total", "month")] {
        if let Some(r) = u[key]["used_ratio"].as_f64() {
            let mut w = Window::default();
            w.label = label.into();
            w.used = r * 100.0;
            w.resets = u[key]["reset_time"].as_str().and_then(caster_io::text::parse_time);
            windows.push(w);
        }
    }
    let mut out = Usage::default();
    out.provider = "kimi".into();
    out.windows = windows;
    out.read_at = Utc::now();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kimi_body_gives_percentages() {
        let body: Value = serde_json::from_str(
            r#"{"usages":{"limit_5h":{"used_ratio":0.2351,"reset_time":"2026-10-31T17:01:46Z"},
                "limit_month_total":{"used_ratio":0.1907,"reset_time":"2026-11-27T00:00:00Z"}}}"#,
        )
        .unwrap();
        let u = parse_kimi(&body);
        assert_eq!(u.windows.len(), 2);
        assert!((u.windows[0].used - 23.51).abs() < 1e-6);
        assert_eq!(u.windows[1].label, "month");
    }

    #[test]
    fn kimi_quota_client_is_https_only_without_redirects() {
        let a = agent(false);
        assert!(a.config().https_only());
        assert_eq!(a.config().max_redirects(), 0);
        assert!(a.config().proxy().is_none());
        assert!(!a.config().http_status_as_error());
    }

    #[test]
    fn kimi_quota_base_url_comes_from_the_vendor_config() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        assert_eq!(base_url(&config), DEFAULT_BASE_URL);
        std::fs::write(
            &config,
            "[providers.\"managed:kimi-code\"]\ntype = \"kimi\"\nbase_url = \"https://api.kimi.com/coding/v1\"\n",
        )
        .unwrap();
        assert_eq!(base_url(&config), "https://api.kimi.com/coding/v1");
        let q = KimiQuota::new("kimi", dir.path());
        assert_eq!(q.usage_url().unwrap(), "https://api.kimi.com/coding/v1/usages");
        // A base URL on another host is refused before any request.
        std::fs::write(&config, "base_url = \"https://example.test/coding/v1\"\n").unwrap();
        let e = q.usage_url().unwrap_err();
        assert_eq!(e.code, ErrorCode::PolicyDenied);
    }

    #[test]
    fn kimi_quota_reads_only_the_token_and_its_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let err = read_token(dir.path()).err().unwrap();
        assert_eq!(
            (err.code, err.message.as_str()),
            (ErrorCode::ProviderAuth, "no credentials")
        );
        let creds = dir.path().join("credentials");
        std::fs::create_dir_all(&creds).unwrap();
        let value = format!("value-{}", std::process::id());
        let later = Utc::now().timestamp() + 3600;
        std::fs::write(
            creds.join("kimi-code.json"),
            format!(r#"{{"access_token":"{value}","refresh_token":"r","expires_at":{later}.5}}"#),
        )
        .unwrap();
        assert_eq!(read_token(dir.path()).ok().unwrap().expose(), value);
        let earlier = Utc::now().timestamp() - 1;
        std::fs::write(
            creds.join("kimi-code.json"),
            format!(r#"{{"access_token":"{value}","expires_at":{earlier}}}"#),
        )
        .unwrap();
        let err = read_token(dir.path()).err().unwrap();
        assert!(err.message.starts_with("token expired"), "{}", err.message);
        assert!(!err.message.contains(&value));
        std::fs::write(creds.join("kimi-code.json"), "{\"access_token\": ").unwrap();
        assert_eq!(read_token(dir.path()).err().unwrap().message, "bad credentials");
    }
}
