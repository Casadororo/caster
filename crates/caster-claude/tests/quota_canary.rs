//! R-CRED-01 for the Claude quota: a credential goes only to its vendor endpoint and is never logged, printed or
//! stored. A loopback `TcpListener` stands in for the vendor (the client reaches it only through the
//! `canary-endpoint` constructor), and a fake credential file holds a canary token.

#![cfg(feature = "canary-endpoint")]

use caster_claude::quota::{PINNED_HOSTS, USAGE_URL, check_pinned};
use caster_claude::{ClaudeHome, ClaudeQuota};
use caster_contracts::economy::Usage;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::QuotaSource;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How a stand-in server answers each request.
#[derive(Clone)]
enum Answer {
    /// A status line, extra headers and a body.
    Http(u16, Vec<(String, String)>, String),
    /// Close the connection without a word.
    Hangup,
}

/// A loopback server that records each request's head and answers it.
struct Server {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn start(answer: Answer) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&requests);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { continue };
                let head = read_head(&mut s);
                seen.lock().unwrap().push(head);
                match &answer {
                    Answer::Hangup => drop(s),
                    Answer::Http(code, headers, body) => {
                        let mut out = format!("HTTP/1.1 {code} X\r\nContent-Length: {}\r\n", body.len());
                        for (k, v) in headers {
                            out.push_str(&format!("{k}: {v}\r\n"));
                        }
                        out.push_str("Connection: close\r\n\r\n");
                        out.push_str(body);
                        let _ = s.write_all(out.as_bytes());
                        let _ = s.flush();
                    }
                }
            }
        });
        Self {
            url: format!("http://127.0.0.1:{port}/api/oauth/usage"),
            requests,
        }
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

fn read_head(s: &mut TcpStream) -> String {
    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") && buf.len() < 64 * 1024 {
        match s.read(&mut byte) {
            Ok(1) => buf.push(byte[0]),
            _ => break,
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// A canary that cannot occur by chance, unique per test run.
fn canary(tag: &str) -> String {
    format!(
        "caster-canary-{tag}-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
    )
}

/// A Claude home whose credential file holds `token` (and a refresh token that must never travel at all).
fn home_with(token: &str, refresh: &str, expires_in_ms: i64) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let expires = chrono::Utc::now().timestamp_millis() + expires_in_ms;
    std::fs::write(
        dir.path().join(".credentials.json"),
        format!(
            r#"{{"claudeAiOauth":{{"accessToken":"{token}","refreshToken":"{refresh}","expiresAt":{expires},"scopes":["user:inference"]}}}}"#
        ),
    )
    .unwrap();
    dir
}

/// Every surface an error reaches: Display, Debug and its JSON.
fn error_surfaces(e: &CasterError) -> String {
    format!("{e}\n{e:?}\n{}", serde_json::to_string(e).unwrap())
}

/// The numbers-only cache and history lines, in the shape caster-io's `quota_cache` writes them from a
/// `Usage` (label, used, resets, read time and the provider name; caster-io is not a dependency of this crate).
fn cache_files(dir: &std::path::Path, name: &str, u: &Usage) -> String {
    let windows: Vec<serde_json::Value> = u
        .windows
        .iter()
        .map(|w| serde_json::json!({"label": w.label, "used": w.used, "resets": w.resets.map(|t| t.to_rfc3339())}))
        .collect();
    let cache = serde_json::json!({"read_at": u.read_at.to_rfc3339(), "windows": windows});
    let line = serde_json::json!({"source": name, "read_at": u.read_at.to_rfc3339(), "windows": windows});
    std::fs::write(dir.join(format!("quota-{name}.json")), cache.to_string()).unwrap();
    std::fs::write(dir.join("quota-history.jsonl"), format!("{line}\n")).unwrap();
    let mut all = String::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_file() && e.file_name() != ".credentials.json" {
            all.push_str(&std::fs::read_to_string(e.path()).unwrap());
        }
    }
    all
}

#[test]
fn claude_quota_canary_absent() {
    let token = canary("token");
    let refresh = canary("refresh");
    let hostile = format!(
        r#"{{"five_hour":{{"utilization":12.5,"resets_at":"2026-11-01T21:00:00Z","note":"{token}"}},
            "seven_day":{{"utilization":40,"resets_at":"{token}"}},"seven_day_opus":{{"utilization":"{token}"}},
            "{token}":{{"utilization":99}}}}"#
    );
    let home = home_with(&token, &refresh, 3_600_000);
    let header = vec![("X-Echo".to_string(), token.clone())];

    // A vendor that echoes the token everywhere it can: the reading keeps numbers only.
    let ok = Server::start(Answer::Http(200, header.clone(), hostile));
    let q = ClaudeQuota::with_local_endpoint(ClaudeHome::at(home.path()), &ok.url).unwrap();
    let usage = q.read().unwrap();
    assert_eq!(usage.windows.len(), 2);
    assert_eq!(usage.windows[0].label, "5h");
    assert!((usage.windows[0].used - 12.5).abs() < 1e-9);
    assert!(usage.windows[1].resets.is_none(), "a token in a time field is dropped");
    let reqs = ok.requests();
    assert_eq!(reqs.len(), 1);
    assert!(
        reqs[0].contains(&format!("Bearer {token}")),
        "the stand-in vendor received the token, so the test exercises the real path"
    );
    assert!(!reqs[0].contains(&refresh), "the refresh token never travels");
    let json = serde_json::to_string(&usage).unwrap();
    let files = cache_files(home.path(), "claude", &usage);
    for (surface, text) in [
        ("usage", json.as_str()),
        ("debug", &format!("{usage:?} {q:?}")),
        ("cache", &files),
    ] {
        assert!(!text.contains(&token), "the token leaked into the {surface}");
        assert!(!text.contains(&refresh), "the refresh token leaked into the {surface}");
    }

    // Every failure is a fixed string.
    let cases = [
        (
            Answer::Http(500, header.clone(), format!("{{\"error\":\"{token}\"}}")),
            ErrorCode::ProviderUnavailable,
            "http 500",
        ),
        (
            Answer::Http(401, header.clone(), token.clone()),
            ErrorCode::ProviderAuth,
            "http 401",
        ),
        (
            Answer::Http(200, header.clone(), format!("not json {token}")),
            ErrorCode::ProviderUnavailable,
            "bad json",
        ),
    ];
    for (answer, code, message) in cases {
        let s = Server::start(answer);
        let q = ClaudeQuota::with_local_endpoint(ClaudeHome::at(home.path()), &s.url).unwrap();
        let e = q.read().unwrap_err();
        assert_eq!((e.code, e.message.as_str()), (code, message));
        let surfaces = error_surfaces(&e);
        assert!(!surfaces.contains(&token) && !surfaces.contains(&refresh), "{surfaces}");
    }
    let hang = Server::start(Answer::Hangup);
    let q = ClaudeQuota::with_local_endpoint(ClaudeHome::at(home.path()), &hang.url).unwrap();
    let e = q.read().unwrap_err();
    assert_eq!(e.code, ErrorCode::ProviderUnavailable);
    assert!(e.message.starts_with("request failed: "), "{}", e.message);
    assert!(!error_surfaces(&e).contains(&token));

    // An expired token is refused before any request.
    let expired = home_with(&token, &refresh, -1);
    let s = Server::start(Answer::Http(200, Vec::new(), "{}".into()));
    let q = ClaudeQuota::with_local_endpoint(ClaudeHome::at(expired.path()), &s.url).unwrap();
    let e = q.read().unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        (ErrorCode::ProviderAuth, "token expired (Claude Code refreshes it)")
    );
    assert!(!error_surfaces(&e).contains(&token));
    assert!(s.requests().is_empty(), "nothing was sent");

    // A malformed credential file is reported without its content.
    let broken = tempfile::tempdir().unwrap();
    std::fs::write(
        broken.path().join(".credentials.json"),
        format!("{{\"claudeAiOauth\": \"{token}"),
    )
    .unwrap();
    let q = ClaudeQuota::with_local_endpoint(ClaudeHome::at(broken.path()), &s.url).unwrap();
    let e = q.read().unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        (ErrorCode::ProviderAuth, "no credentials")
    );
    assert!(!error_surfaces(&e).contains(&token));
}

#[test]
fn claude_quota_host_pinned() {
    assert_eq!(PINNED_HOSTS, ["api.anthropic.com"]);
    let home = ClaudeHome::at("unused-home");
    assert_eq!(ClaudeQuota::new(home.clone()).endpoint(), USAGE_URL);
    check_pinned(USAGE_URL).unwrap();
    for url in [
        "http://api.anthropic.com/api/oauth/usage",
        "https://api.anthropic.com.example.test/api/oauth/usage",
        "https://example.test/api/oauth/usage",
        "https://user@api.anthropic.com/api/oauth/usage",
        "https://api.anthropic.com:8443/api/oauth/usage",
        "https://127.0.0.1/api/oauth/usage",
        "not a url",
    ] {
        let e = check_pinned(url).unwrap_err();
        assert_eq!(e.code, ErrorCode::PolicyDenied, "{url}");
    }
    // The test constructor reaches loopback over plain http only.
    for url in [
        "http://example.test:80/u",
        "https://127.0.0.1:9/u",
        "http://user@127.0.0.1:9/u",
        "http://10.0.0.1:9/u",
        "ftp://127.0.0.1/u",
    ] {
        assert!(ClaudeQuota::with_local_endpoint(home.clone(), url).is_err(), "{url}");
    }
    for url in ["http://127.0.0.1:9/u", "http://localhost:9/u", "http://[::1]:9/u"] {
        assert_eq!(
            ClaudeQuota::with_local_endpoint(home.clone(), url).unwrap().endpoint(),
            url
        );
    }
}

#[test]
fn http_client_refuses_redirect() {
    let token = canary("redirect");
    let home = home_with(&token, &canary("refresh"), 3_600_000);
    let thief = Server::start(Answer::Http(
        200,
        Vec::new(),
        r#"{"five_hour":{"utilization":1}}"#.into(),
    ));
    let location = vec![("Location".to_string(), thief.url.replace("/api/oauth/usage", "/steal"))];
    let vendor = Server::start(Answer::Http(302, location, String::new()));
    let q = ClaudeQuota::with_local_endpoint(ClaudeHome::at(home.path()), &vendor.url).unwrap();
    let e = q.read().unwrap_err();
    assert_eq!(e.code, ErrorCode::ProviderUnavailable);
    assert_eq!(e.message, "http 302", "the redirect is answered, not followed");
    assert!(!error_surfaces(&e).contains(&token));
    assert_eq!(vendor.requests().len(), 1);
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        thief.requests().is_empty(),
        "the redirect target was never contacted, so no header reached it"
    );
}
