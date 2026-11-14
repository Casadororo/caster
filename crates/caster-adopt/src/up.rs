//! `caster up`, an owner act: start the orchestrator as a background session through
//! `ctx.providers.launcher` (architecture §8.3).
//!
//! It writes a one-time token, `<ops>/up-token.json` (`{nonce, created, expires}`, 10 minutes), then starts
//! `claude --bg "/caster:orchestrate <nonce>"` with `CASTER_ROLE=orchestrator` and `CASTER_UP_TOKEN=<nonce>` in
//! the session's environment. The SessionStart (or, as the fallback of fact V12, UserPromptSubmit) hook
//! registers the session as orchestrator only when it presents that nonce, and consumes the token. The nonce is
//! never printed: the output carries the job's short ID and the token's expiry only.

use caster_contracts::adopt::{UpOutput, UpToken};
use caster_contracts::input::UpInput;
use caster_contracts::session::LaunchRequest;
use caster_contracts::{CasterError, ErrorCode};
use caster_io::opsfs;
use caster_op::Ctx;
use chrono::{DateTime, Duration, Utc};
use std::collections::BTreeMap;

/// The token file in the ops dir.
pub const UP_TOKEN_FILE: &str = "up-token.json";

/// How long the token stays valid.
pub const UP_TOKEN_TTL_MIN: i64 = 10;

/// The skill the session starts with.
pub const ORCHESTRATE_PROMPT: &str = "/caster:orchestrate";

/// A fresh nonce: 32 hex digits from the operating system's CSPRNG. Nothing a model could read or predict.
pub fn try_nonce() -> Result<String, CasterError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| {
        CasterError::new(
            ErrorCode::Internal,
            "the operating system gave no random bytes for the up token",
        )
    })?;
    Ok(hex::encode(bytes))
}

/// [`try_nonce`] for callers with no error channel.
///
/// # Panics
///
/// When the operating system's random source fails: a predictable nonce would be worse than none.
pub fn new_nonce(_now: DateTime<Utc>) -> String {
    try_nonce().expect("the operating system's random source failed")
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
    let mut token = UpToken::default();
    token.nonce = try_nonce()?;
    token.created = Some(now);
    token.expires = Some(expires);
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
