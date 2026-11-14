//! R-CRED-01 for the Kimi quota: a credential goes only to its vendor endpoint and is never logged, printed or
//! stored. A loopback canary server stands in for the vendor (the client reaches it only through the
//! `canary-endpoint` constructor), and a fake credential store in the executor home holds a canary token.

#![cfg(feature = "canary-endpoint")]

use caster_contracts::economy::Usage;
use caster_contracts::{CasterError, ErrorCode};
use caster_exec::quota::{BASE_PATH, DEFAULT_BASE_URL, KimiQuota, PINNED_HOSTS, check_pinned};
use caster_io::quota_cache::QuotaCache;
use caster_op::QuotaSource;
use caster_testkit::CanaryServer;
use std::path::Path;
use std::time::Duration;

/// A canary that cannot occur by chance, unique per test run.
fn canary(tag: &str) -> String {
    format!(
        "caster-canary-{tag}-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
    )
}

/// An executor home whose credential store holds `token`, a refresh token that must never travel, and an expiry
/// `expires_in` seconds from now; plus a device id.
fn home_with(token: &str, refresh: &str, expires_in: i64) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let creds = dir.path().join("credentials");
    std::fs::create_dir_all(&creds).unwrap();
    let expires = chrono::Utc::now().timestamp() + expires_in;
    std::fs::write(
        creds.join("kimi-code.json"),
        format!(
            r#"{{"access_token":"{token}","refresh_token":"{refresh}","expires_at":{expires}.25,"scope":"kimi-code","token_type":"Bearer"}}"#
        ),
    )
    .unwrap();
    std::fs::write(dir.path().join("device_id"), "0f1e2d3c-device\n").unwrap();
    dir
}

/// The local base URL of a canary server.
fn base(server: &CanaryServer) -> String {
    format!("{}{BASE_PATH}", server.url())
}

/// Every surface an error reaches: Display, Debug and its JSON.
fn error_surfaces(e: &CasterError) -> String {
    format!("{e}\n{e:?}\n{}", serde_json::to_string(e).unwrap())
}

/// The numbers-only cache and history caster-io writes for a reading, read back as one text.
fn cache_text(dir: &Path, u: &Usage) -> String {
    let cache = QuotaCache::new(dir.to_path_buf());
    cache.store("kimi", u);
    let mut all = String::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_file() {
            all.push_str(&std::fs::read_to_string(e.path()).unwrap());
        }
    }
    assert!(!all.is_empty(), "the cache was written");
    all
}

#[test]
fn kimi_quota_canary_absent() {
    let token = canary("token");
    let refresh = canary("refresh");
    let home = home_with(&token, &refresh, 3600);
    // A vendor that echoes the token wherever it can: the reading keeps numbers only.
    let hostile = format!(
        r#"{{"usages":{{"limit_5h":{{"used_ratio":0.25,"reset_time":"2026-11-14T17:00:00Z","note":"{token}"}},
            "limit_month_total":{{"used_ratio":0.5,"reset_time":"{token}"}},"{token}":{{"used_ratio":0.9}}}},
            "user":"{token}"}}"#
    );
    let ok = CanaryServer::start(200, &hostile);
    let q = KimiQuota::with_local_endpoint("kimi", home.path(), &base(&ok)).unwrap();
    assert_eq!(q.name(), "kimi");
    let usage = q.read().unwrap();
    assert_eq!(usage.windows.len(), 2);
    assert_eq!(
        (usage.windows[0].label.as_str(), usage.windows[1].label.as_str()),
        ("5h", "month")
    );
    assert!((usage.windows[0].used - 25.0).abs() < 1e-9);
    assert!(usage.windows[0].resets.is_some());
    assert!(usage.windows[1].resets.is_none(), "a token in a time field is dropped");
    assert_eq!(usage.provider, "kimi");

    let reqs = ok.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].path, format!("{BASE_PATH}/usages"));
    assert_eq!(
        reqs[0].header("authorization"),
        Some(format!("Bearer {token}").as_str()),
        "the stand-in vendor received the token, so the test exercises the real path"
    );
    assert!(!ok.saw(&refresh), "the refresh token never travels");
    let json = serde_json::to_string(&usage).unwrap();
    let cache_dir = tempfile::tempdir().unwrap();
    let files = cache_text(cache_dir.path(), &usage);
    for (surface, text) in [
        ("usage", json.as_str()),
        ("debug", &format!("{usage:?} {q:?}")),
        ("cache", &files),
    ] {
        assert!(!text.contains(&token), "the token leaked into the {surface}");
        assert!(!text.contains(&refresh), "the refresh token leaked into the {surface}");
    }

    // Every failure is a fixed string.
    for (status, body, code, message) in [
        (
            500,
            format!("{{\"error\":\"{token}\"}}"),
            ErrorCode::ProviderUnavailable,
            "http 500",
        ),
        (401, token.clone(), ErrorCode::ProviderAuth, "http 401"),
        (
            200,
            format!("not json {token}"),
            ErrorCode::ProviderUnavailable,
            "bad json",
        ),
    ] {
        let s = CanaryServer::start(status, &body);
        let q = KimiQuota::with_local_endpoint("kimi", home.path(), &base(&s)).unwrap();
        let e = q.read().unwrap_err();
        assert_eq!((e.code, e.message.as_str()), (code, message));
        let surfaces = error_surfaces(&e);
        assert!(!surfaces.contains(&token) && !surfaces.contains(&refresh), "{surfaces}");
    }
    // Nobody listening: a network failure, still a fixed string.
    let closed = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let q =
        KimiQuota::with_local_endpoint("kimi", home.path(), &format!("http://127.0.0.1:{closed}{BASE_PATH}")).unwrap();
    let e = q.read().unwrap_err();
    assert_eq!(e.code, ErrorCode::ProviderUnavailable);
    assert!(e.message.starts_with("request failed: "), "{}", e.message);
    assert!(!error_surfaces(&e).contains(&token));

    // An expired token is refused before any request.
    let expired = home_with(&token, &refresh, -1);
    let s = CanaryServer::start(200, "{}");
    let q = KimiQuota::with_local_endpoint("kimi", expired.path(), &base(&s)).unwrap();
    let e = q.read().unwrap_err();
    assert_eq!(e.code, ErrorCode::ProviderAuth);
    assert!(e.message.starts_with("token expired"), "{}", e.message);
    assert!(!error_surfaces(&e).contains(&token));
    assert!(s.requests().is_empty(), "nothing was sent");

    // A malformed credential file is reported without its content; a missing store says so.
    let broken = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(broken.path().join("credentials")).unwrap();
    std::fs::write(
        broken.path().join("credentials").join("kimi-code.json"),
        format!("{{\"access_token\": \"{token}"),
    )
    .unwrap();
    let q = KimiQuota::with_local_endpoint("kimi", broken.path(), &base(&s)).unwrap();
    let e = q.read().unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        (ErrorCode::ProviderAuth, "bad credentials")
    );
    assert!(!error_surfaces(&e).contains(&token));
    let empty = tempfile::tempdir().unwrap();
    let q = KimiQuota::with_local_endpoint("kimi", empty.path(), &base(&s)).unwrap();
    assert_eq!(q.read().unwrap_err().message, "no credentials");
    assert!(s.requests().is_empty());
}

#[test]
fn kimi_quota_host_pinned() {
    assert_eq!(PINNED_HOSTS, ["api.kimi.com", "api.kimi.ai"]);
    check_pinned(DEFAULT_BASE_URL).unwrap();
    check_pinned("https://api.kimi.com/coding/v1").unwrap();
    check_pinned("https://api.kimi.com:443/coding/v1/").unwrap();
    for url in [
        "http://api.kimi.com/coding/v1",
        "https://api.kimi.com.example.test/coding/v1",
        "https://example.test/coding/v1",
        "https://user@api.kimi.com/coding/v1",
        "https://api.kimi.com:8443/coding/v1",
        "https://api.kimi.com/v1",
        "https://api.kimi.com/coding/v1?x=1",
        "https://127.0.0.1/coding/v1",
        "not a url",
    ] {
        let e = check_pinned(url).unwrap_err();
        assert_eq!(e.code, ErrorCode::PolicyDenied, "{url}");
    }

    // The vendor config may choose among the pinned hosts, never supply one: an unpinned base URL is refused
    // before the token is read or anything is sent, even when it points at a listening server.
    let token = canary("pinned");
    let home = home_with(&token, &canary("refresh"), 3600);
    assert_eq!(
        KimiQuota::new("kimi", home.path()).usage_url().unwrap(),
        format!("{DEFAULT_BASE_URL}/usages")
    );
    let s = CanaryServer::start(200, r#"{"usages":{}}"#);
    std::fs::write(
        home.path().join("config.toml"),
        format!("base_url = \"{}\"\n", base(&s)),
    )
    .unwrap();
    let q = KimiQuota::new("kimi", home.path());
    let e = q.read().unwrap_err();
    assert_eq!(e.code, ErrorCode::PolicyDenied, "{}", e.message);
    assert!(!error_surfaces(&e).contains(&token));
    std::thread::sleep(Duration::from_millis(100));
    assert!(s.requests().is_empty(), "the unpinned host was never contacted");
    std::fs::write(
        home.path().join("config.toml"),
        "base_url = \"https://api.kimi.com/coding/v1\"\n",
    )
    .unwrap();
    assert_eq!(q.usage_url().unwrap(), "https://api.kimi.com/coding/v1/usages");

    // The test constructor reaches loopback over plain http only.
    for url in [
        "http://example.test:80/coding/v1",
        "https://127.0.0.1:9/coding/v1",
        "http://user@127.0.0.1:9/coding/v1",
        "http://10.0.0.1:9/coding/v1",
        "ftp://127.0.0.1/coding/v1",
    ] {
        assert!(
            KimiQuota::with_local_endpoint("kimi", home.path(), url).is_err(),
            "{url}"
        );
    }
    for url in [
        "http://127.0.0.1:9/coding/v1",
        "http://localhost:9/coding/v1",
        "http://[::1]:9/coding/v1",
    ] {
        let q = KimiQuota::with_local_endpoint("kimi", home.path(), url).unwrap();
        assert_eq!(q.usage_url().unwrap(), format!("{url}/usages"));
    }
}

#[test]
fn kimi_quota_refuses_redirect() {
    let token = canary("redirect");
    let home = home_with(&token, &canary("refresh"), 3600);
    let thief = CanaryServer::start(200, r#"{"usages":{"limit_5h":{"used_ratio":0.1}}}"#);
    let vendor = CanaryServer::redirecting(&format!("{}/steal", thief.url()));
    let q = KimiQuota::with_local_endpoint("kimi", home.path(), &base(&vendor)).unwrap();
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
