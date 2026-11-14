//! `caster up`, an owner act: start the orchestrator as a background session through
//! `ctx.providers.launcher` (architecture §8.3).
//!
//! It writes a one-time token, `<ops>/up-token.json` (`{nonce, created, expires}`, 10 minutes), then starts
//! `claude --bg "/caster:orchestrate <nonce>"` with `CASTER_ROLE=orchestrator` and `CASTER_UP_TOKEN=<nonce>` in
//! the session's environment. The SessionStart (or, as the fallback of fact V12, UserPromptSubmit) hook
//! registers the session as orchestrator only when it presents that nonce, and consumes the token. The nonce is
//! never printed: the output carries the job's short ID and the token's expiry only.

use caster_contracts::CasterError;
use caster_contracts::adopt::UpOutput;
use caster_contracts::input::UpInput;
use caster_contracts::session::LaunchRequest;
use caster_io::opsfs;
use caster_op::Ctx;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};

/// The token file in the ops dir.
pub const UP_TOKEN_FILE: &str = "up-token.json";

/// How long the token stays valid.
pub const UP_TOKEN_TTL_MIN: i64 = 10;

/// The skill the session starts with.
pub const ORCHESTRATE_PROMPT: &str = "/caster:orchestrate";

/// `<ops>/up-token.json`.
// CR: caster-contracts::adopt::UpToken — the hooks (slice A4) read and consume this file; a shared contract type
// would keep the two sides in step. Until it lands, this is the format both follow.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpToken {
    pub nonce: String,
    pub created: Option<DateTime<Utc>>,
    pub expires: Option<DateTime<Utc>>,
}

/// A fresh nonce: 32 hex digits from the operating system's random keys (`RandomState`), the time and the
/// process ID, hashed. Nothing a model could read or predict.
pub fn new_nonce(now: DateTime<Utc>) -> String {
    let mut h = Sha256::new();
    for i in 0..4u64 {
        let mut s = RandomState::new().build_hasher();
        s.write_u64(i);
        h.update(s.finish().to_le_bytes());
    }
    h.update(now.timestamp_nanos_opt().unwrap_or_default().to_le_bytes());
    h.update(std::process::id().to_le_bytes());
    let addr = &h as *const Sha256 as usize;
    h.update(addr.to_le_bytes());
    hex::encode(h.finalize())[..32].to_string()
}

/// `caster up`.
pub(crate) fn run(ctx: &Ctx, input: UpInput) -> Result<UpOutput, CasterError> {
    let p = ctx.project()?;
    let now = ctx.now();
    let expires = now + Duration::minutes(UP_TOKEN_TTL_MIN);
    let mut out = UpOutput::default();
    out.token_expires = Some(expires);
    if ctx.opts.plan {
        return Ok(out);
    }
    let token = UpToken {
        nonce: new_nonce(now),
        created: Some(now),
        expires: Some(expires),
    };
    let file = p.ops_dir.join(UP_TOKEN_FILE);
    {
        let _lock = opsfs::lock(&p.ops_dir)?;
        opsfs::write_json(&file, &token)?;
    }
    let mut env = BTreeMap::new();
    env.insert("CASTER_ROLE".to_string(), "orchestrator".to_string());
    env.insert("CASTER_UP_TOKEN".to_string(), token.nonce.clone());
    let mut req = LaunchRequest::default();
    req.cwd = p.main_root.to_string_lossy().into_owned();
    req.prompt = format!("{ORCHESTRATE_PROMPT} {}", token.nonce);
    req.env = env;
    req.name = input.name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    match ctx.providers.launcher.up(&req) {
        Ok(session) => {
            out.session = session;
            Ok(out)
        }
        Err(e) => {
            // A launch that failed leaves no live token behind.
            if let Ok(_lock) = opsfs::lock(&p.ops_dir) {
                let _ = std::fs::remove_file(&file);
            }
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adopt_nonces_differ_and_are_hex() {
        let now = Utc::now();
        let a = new_nonce(now);
        let b = new_nonce(now);
        assert_ne!(a, b);
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
