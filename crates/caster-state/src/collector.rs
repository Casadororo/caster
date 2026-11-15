//! The cockpit's collector (architecture §14), ported from the cockpit's `collect.rs`: a full snapshot every
//! `[cockpit] refresh_secs`, recomputed only when the state stamp moved or a minute went by; quotas on their own
//! thread every `[quota] refresh_secs`, so a slow network never stalls a refresh.

use crate::economy::{self, QuotaMode};
use crate::evidence::Readers;
use crate::snapshot::{compute, current_key};
use crate::{Collector, Command, CtxFactory};
use caster_contracts::state::StatusSnapshot;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

/// The state is computed again at least this often, even when no watched file changed.
const FULL_EVERY: Duration = Duration::from_secs(60);
/// The shortest quota period.
const QUOTA_MIN: Duration = Duration::from_secs(60);

/// What the collector keeps between rounds.
#[derive(Default)]
pub(crate) struct State {
    readers: Readers,
    last: Option<(String, Instant, StatusSnapshot)>,
}

impl State {
    /// Forgets the last snapshot, so the next round computes again.
    pub(crate) fn forget(&mut self) {
        self.last = None;
    }
}

/// One round: the last snapshot when the stamp has not moved within [`FULL_EVERY`], else a new one. A context or
/// computation that fails gives a snapshot whose `errors` say why.
pub(crate) fn round(factory: &CtxFactory, st: &mut State) -> StatusSnapshot {
    let ctx = match factory() {
        Ok(c) => c,
        Err(e) => {
            let mut s = StatusSnapshot::default();
            s.errors.push(format!("context: {}", e.message));
            return s;
        }
    };
    let key = current_key(&ctx);
    if let (Some(k), Some((last_key, at, snap))) = (&key, &st.last)
        && k == last_key
        && at.elapsed() < FULL_EVERY
    {
        let mut s = snap.clone();
        s.card.at = chrono::SubsecRound::trunc_subsecs(ctx.now(), 0);
        return s;
    }
    match compute(&ctx, &mut st.readers, QuotaMode::CacheOnly) {
        Ok(c) => {
            let snap = c.snapshot;
            st.last = Some((key.unwrap_or_default(), Instant::now(), snap.clone()));
            snap
        }
        Err(e) => {
            let mut s = st.last.as_ref().map(|(_, _, s)| s.clone()).unwrap_or_default();
            s.card.at = chrono::SubsecRound::trunc_subsecs(ctx.now(), 0);
            s.errors.push(format!("state: {}", e.message));
            s
        }
    }
}

impl Collector {
    pub(crate) fn make(ctx_factory: CtxFactory) -> Self {
        Self {
            ctx_factory,
            state: State::default(),
        }
    }

    pub(crate) fn round(&mut self) -> StatusSnapshot {
        round(&self.ctx_factory, &mut self.state)
    }

    /// Starts the snapshot thread and the quota thread.
    pub(crate) fn start(self) -> (Receiver<StatusSnapshot>, Sender<Command>) {
        let (snap_tx, snap_rx) = channel();
        let (cmd_tx, cmd_rx) = channel::<Command>();
        let factory = self.ctx_factory.clone();
        std::thread::spawn(move || {
            let mut st = self.state;
            let period = factory()
                .map(|c| Duration::from_secs(c.user.cockpit.refresh_secs.max(1)))
                .unwrap_or(Duration::from_secs(5));
            let quota_period = factory()
                .map(|c| Duration::from_secs(c.user.quota.refresh_secs).max(QUOTA_MIN))
                .unwrap_or(QUOTA_MIN);
            let (quota_tx, quota_rx) = channel::<()>();
            let quota_factory = factory.clone();
            std::thread::spawn(move || {
                loop {
                    if let Ok(ctx) = quota_factory() {
                        let _ = economy::refresh_quotas(&ctx);
                    }
                    match quota_rx.recv_timeout(quota_period) {
                        Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            });
            loop {
                let started = Instant::now();
                if snap_tx.send(round(&factory, &mut st)).is_err() {
                    return;
                }
                match cmd_rx.recv_timeout(period.saturating_sub(started.elapsed())) {
                    Ok(Command::RefreshQuotas) => {
                        let _ = quota_tx.send(());
                        st.forget();
                    }
                    Ok(_) => st.forget(),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        (snap_rx, cmd_tx)
    }
}
