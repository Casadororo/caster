//! The Claude sessions the engine reads, cached (docs/design/engine.md §2). Every context the engine builds reads
//! sessions through [`CachedSessions`]: the status the tick computes lists them, and `claude agents --json` is a
//! process, so the engine spawns it at most once per [`SESSIONS_TTL`] instead of on every 2 s tick. A read that
//! fails is kept as long, so a failing CLI is not spawned on every tick either. A read never blocks a tick for
//! longer than its own timeout (the provider's, 20 s for `claude agents`). Subagents come from Claude Code's
//! state files, not from a process, and are not cached.

use caster_contracts::CasterError;
use caster_contracts::session::{SessionInfo, SubagentInfo};
use caster_op::{Ctx, SessionSource};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long one read of the Claude sessions serves the engine.
pub const SESSIONS_TTL: Duration = Duration::from_secs(60);

type Read = (Instant, Result<Vec<SessionInfo>, CasterError>);

/// The last reads, live sessions and all sessions apart; shared by every context of one engine.
#[derive(Debug, Default)]
pub struct SessionsMemo {
    reads: [Option<Read>; 2],
}

/// A session source that answers from the engine's [`SessionsMemo`] while its read is fresh.
pub struct CachedSessions {
    inner: Arc<dyn SessionSource>,
    memo: Arc<Mutex<SessionsMemo>>,
    ttl: Duration,
}

impl CachedSessions {
    pub fn new(inner: Arc<dyn SessionSource>, memo: Arc<Mutex<SessionsMemo>>, ttl: Duration) -> Self {
        Self { inner, memo, ttl }
    }

    /// `ctx` with its session source behind `memo`.
    pub fn wrap(mut ctx: Ctx, memo: &Arc<Mutex<SessionsMemo>>, ttl: Duration) -> Ctx {
        let inner = Arc::clone(&ctx.providers.sessions);
        ctx.providers.sessions = Arc::new(Self::new(inner, Arc::clone(memo), ttl));
        ctx
    }
}

impl SessionSource for CachedSessions {
    fn sessions(&self, all: bool) -> Result<Vec<SessionInfo>, CasterError> {
        // The memo stays locked during a read: two reads at once still spawn one process.
        let mut memo = self.memo.lock().unwrap_or_else(|p| p.into_inner());
        let slot = &mut memo.reads[usize::from(all)];
        if let Some((at, read)) = slot.as_ref()
            && at.elapsed() < self.ttl
        {
            return read.clone();
        }
        let read = self.inner.sessions(all);
        *slot = Some((Instant::now(), read.clone()));
        read
    }

    fn subagents(&self, session_id: &str) -> Result<Vec<SubagentInfo>, CasterError> {
        self.inner.subagents(session_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::ErrorCode;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[derive(Default)]
    struct Counting {
        calls: AtomicU32,
        fail: bool,
    }

    impl SessionSource for Counting {
        fn sessions(&self, _all: bool) -> Result<Vec<SessionInfo>, CasterError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.fail {
                return Err(CasterError::new(ErrorCode::ProviderUnavailable, "claude agents failed"));
            }
            Ok(vec![SessionInfo::default()])
        }

        fn subagents(&self, _: &str) -> Result<Vec<SubagentInfo>, CasterError> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn engine_sessions_are_read_at_most_once_per_ttl() {
        let memo = Arc::new(Mutex::new(SessionsMemo::default()));
        let counting = Arc::new(Counting::default());
        // A new source per tick, as each tick builds its context, over one memo. The ticks that must hit the memo
        // read it with the engine's TTL, which no loaded machine stretches these calls past; the stale read, with a
        // TTL shorter than the sleep before it.
        let tick = |ttl| CachedSessions::new(counting.clone(), Arc::clone(&memo), ttl);
        for _ in 0..5 {
            assert_eq!(tick(SESSIONS_TTL).sessions(false).unwrap().len(), 1);
        }
        assert_eq!(counting.calls.load(Ordering::SeqCst), 1, "one read for five ticks");
        tick(SESSIONS_TTL).sessions(true).unwrap();
        assert_eq!(
            counting.calls.load(Ordering::SeqCst),
            2,
            "all sessions are a read of their own"
        );
        std::thread::sleep(Duration::from_millis(50));
        tick(Duration::from_millis(20)).sessions(false).unwrap();
        assert_eq!(counting.calls.load(Ordering::SeqCst), 3, "a stale read is read again");

        // A failing read is kept as long: the CLI is not spawned again on each tick.
        let memo = Arc::new(Mutex::new(SessionsMemo::default()));
        let failing = Arc::new(Counting {
            calls: AtomicU32::new(0),
            fail: true,
        });
        for _ in 0..3 {
            let source = CachedSessions::new(failing.clone(), Arc::clone(&memo), SESSIONS_TTL);
            assert_eq!(source.sessions(false).unwrap_err().code, ErrorCode::ProviderUnavailable);
        }
        assert_eq!(failing.calls.load(Ordering::SeqCst), 1);
    }
}
