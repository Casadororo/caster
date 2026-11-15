//! The cockpit: the orchestrator on the left at full height (its state, what it needs, its conversation), and a rail
//! on the right with what needs you, the work, and the budget. Zooms read one part whole: a question, the
//! conversation, the work map. Nothing reaches the orchestrator without the owner: every action asks y/n, then pastes
//! its text into Claude's input in the embedded pane and leaves Enter to the owner. No timer sends anything. The owner
//! keys (architecture §14): `g` pastes the go word, `a` an answer `Q<n>: …`, `s` a sign-off `signoff <gate>`; `H`
//! writes a hold itself, with provenance `cockpit_key`. Under agent markers every owner key is refused.

mod canvas;
mod convo;
mod draw;
mod embed;
mod orch;
mod rail;
mod theme;
mod zoom;

use crate::collect::{self, Command};
use crate::config::Config;
use crate::derive::{AskKind, Cockpit};
use crate::model::{Snapshot, Stage};
use chrono::{DateTime, Utc};
use embed::Embed;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// The parts focus moves through, in screen order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pane {
    Orch,
    Needs,
    Work,
    Budget,
}

impl Pane {
    pub const ALL: [Pane; 4] = [Pane::Orch, Pane::Needs, Pane::Work, Pane::Budget];
    fn index(self) -> usize {
        Pane::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }
}

/// A part read whole, over the body.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Zoom {
    /// The conversation, full screen.
    Convo,
    /// The focused ask whole: a question's full text, the go message, a sign-off.
    Reader,
    /// The work map: every slice as a tile, by area.
    Map,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Overlay {
    Help,
    Notes,
}

/// The command line.
#[derive(Clone, Debug, PartialEq)]
pub enum Mode {
    Normal,
    /// Typing after ":", or answering a question (`answer`): number keys pick its options.
    Typing {
        buf: String,
        answer: Option<u32>,
        picks: Vec<String>,
    },
    /// y or n before `text` is pasted into Claude's input.
    Confirm {
        text: String,
    },
    /// y or n before a hold is written to the ledger (`H`, `:hold`).
    ConfirmHold {
        reason: Option<String>,
    },
}

/// Where a confirmed paste goes: Claude's input in the embedded pane, or, in tests, a record of the bytes the pane
/// would get (so no test starts a Claude process).
enum Sink {
    Pane,
    #[cfg(test)]
    Record(Vec<String>),
}

/// Text waiting for the Claude pane to draw before it is pasted.
struct Pending {
    text: String,
    since: Instant,
}

pub struct App {
    pub cfg: Config,
    pub snap: Snapshot,
    pub cock: Cockpit,
    /// Slice IDs, short and full, that the conversation colours.
    pub known: HashSet<String>,
    pub known_sig: u64,
    pub focus: Pane,
    pub zoom: Option<Zoom>,
    pub overlay: Option<Overlay>,
    pub need_sel: usize,
    /// The selected open slice in WORK.
    pub work_sel: usize,
    /// The selected tile on the map (its slice ID).
    pub map_sel: Option<String>,
    /// Conversation lines scrolled up from the newest (0 follows it), and its height at the last draw.
    pub orch_scroll: usize,
    pub orch_page: usize,
    pub reader_scroll: usize,
    pub notes_scroll: usize,
    /// Every tool call shown, not folded.
    pub tools: bool,
    pub mode: Mode,
    pub status: String,
    pub embed: Option<Embed>,
    pending: Option<Pending>,
    sink: Sink,
    /// The wrapped conversation and what it was wrapped for.
    pub convo: Option<(ConvoKey, Vec<convo::CLine>)>,
    /// The time the frame is drawn for (now, or the snapshot's time in `--frame`).
    pub now: DateTime<Utc>,
    /// Spinner and pulse clock, in milliseconds.
    pub tick: u64,
    quit: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ConvoKey {
    len: usize,
    last: Option<DateTime<Utc>>,
    last_len: usize,
    width: usize,
    tools: bool,
    /// A fingerprint of the known slice IDs the conversation highlights.
    known: u64,
}

const PART2: &str = "coming in part 2";

impl App {
    pub fn new(cfg: Config) -> Self {
        let status = cfg.notice.clone().unwrap_or_else(|| "reading…".into());
        Self {
            cfg,
            snap: Snapshot::default(),
            cock: Cockpit::default(),
            known: HashSet::new(),
            known_sig: 0,
            focus: Pane::Needs,
            zoom: None,
            overlay: None,
            need_sel: 0,
            work_sel: 0,
            map_sel: None,
            orch_scroll: 0,
            orch_page: 20,
            reader_scroll: 0,
            notes_scroll: 0,
            tools: false,
            mode: Mode::Normal,
            status,
            embed: None,
            pending: None,
            sink: Sink::Pane,
            convo: None,
            now: Utc::now(),
            tick: 0,
            quit: false,
        }
    }

    fn on_snapshot(&mut self, s: Snapshot) {
        self.cock = Cockpit::build(&s, &self.cfg);
        self.known = self
            .cock
            .tiles
            .iter()
            .flat_map(|t| [t.id.clone(), t.short().to_string()])
            .collect();
        self.known_sig = {
            use std::hash::{Hash, Hasher};
            let mut ids: Vec<&String> = self.known.iter().collect();
            ids.sort();
            let mut h = std::collections::hash_map::DefaultHasher::new();
            ids.hash(&mut h);
            h.finish()
        };
        self.snap = s;
        self.need_sel = self.need_sel.min(self.cock.asks.len().saturating_sub(1));
        self.work_sel = self.work_sel.min(self.open_slices().len().saturating_sub(1));
    }

    /// The open slices WORK lists: not pushed, the "on go" ones first, then the newest.
    pub fn open_slices(&self) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.cock.tiles.len())
            .filter(|&i| self.cock.tiles[i].stage.is_some_and(|s| s != Stage::Pushed))
            .collect();
        v.sort_by_key(|&i| {
            let t = &self.cock.tiles[i];
            (t.on_go.unwrap_or(99), std::cmp::Reverse(t.updated))
        });
        v
    }

    pub fn cur_ask(&self) -> Option<&crate::derive::Ask> {
        self.cock.asks.get(self.need_sel)
    }

    /// The slices the focused ask touches (lit on the map), when NEEDS YOU has focus.
    pub fn lit(&self) -> Option<HashSet<String>> {
        if self.focus != Pane::Needs || !matches!(self.zoom, None | Some(Zoom::Map)) {
            return None;
        }
        self.cur_ask().map(|a| a.links.iter().cloned().collect())
    }

    /// Something moves on screen: a spinner (the orchestrator busy, an agent or an executor run at work) or the
    /// pulse of an orchestrator waiting for you.
    /// How often the screen moves on its own: spinners turn at about 10 frames a second while something works; the
    /// "waiting for you" pulse alone needs only about 2; nothing animating, no motion frames at all.
    pub fn frame_every(&self) -> Option<Duration> {
        let o = self.snap.orchestrator.as_ref();
        let spinning = o.is_some_and(|o| o.job.busy || !o.working.is_empty())
            || self.snap.runs.iter().any(|k| k.running)
            || self.snap.slices.iter().any(|s| s.active.is_some())
            || self.pending.is_some();
        if spinning {
            Some(Duration::from_millis(100))
        } else if o.is_some_and(|o| o.job.needs_input()) {
            Some(Duration::from_millis(500))
        } else {
            None
        }
    }

    fn say(&mut self, s: impl Into<String>) {
        self.status = s.into();
    }

    /// Whether the owner keys work here; when they do not, the status line says why.
    fn owner_keys(&mut self) -> bool {
        match self.cfg.owner_refusal() {
            Some(r) => {
                self.say(r);
                false
            }
            None => true,
        }
    }

    fn open_orchestrator(&mut self, rows: u16, cols: u16) {
        if self.embed.is_some() || !self.owner_keys() {
            return;
        }
        let Some(job) = self.snap.orchestrator.as_ref().map(|o| o.job.clone()) else {
            self.say(no_session(&self.cfg.orchestrator));
            return;
        };
        let title = format!("claude attach {}", job.short);
        let cwd: std::path::PathBuf = if job.cwd.is_empty() {
            self.cfg.repo()
        } else {
            job.cwd.clone().into()
        };
        let cwd = if cwd.is_dir() { cwd } else { self.cfg.repo() };
        match Embed::spawn(title, "claude", &["attach", &job.short], &cwd, rows, cols) {
            Ok(e) => self.embed = Some(e),
            Err(e) => self.say(format!("attach failed: {e}")),
        }
    }

    fn open_new(&mut self, rows: u16, cols: u16) {
        if !self.owner_keys() {
            return;
        }
        let cwd = self.cfg.repo();
        let title = format!("claude (new) in {}", cwd.display());
        match Embed::spawn(title, "claude", &[], &cwd, rows, cols) {
            Ok(e) => self.embed = Some(e),
            Err(e) => self.say(format!("claude failed: {e}")),
        }
    }

    /// After a y: open the session and paste `text` into its input once the pane has drawn. Enter stays the owner's.
    fn paste(&mut self, text: String, pane: (u16, u16)) {
        if !self.owner_keys() {
            return;
        }
        match &mut self.sink {
            Sink::Pane => {}
            #[cfg(test)]
            Sink::Record(sent) => {
                sent.push(embed::paste_bytes(&text, true));
                self.say("pasted into Claude's input, not sent");
                return;
            }
        }
        self.open_orchestrator(pane.0, pane.1);
        if self.embed.is_some() {
            self.pending = Some(Pending {
                text,
                since: Instant::now(),
            });
            self.say("opening the session; the text goes into Claude's input once the pane has drawn");
        }
    }

    /// Pastes waiting text once the pane has drawn (called every loop).
    fn deliver(&mut self) {
        let Some(p) = &self.pending else { return };
        let Some(e) = self.embed.as_mut() else {
            self.pending = None;
            return;
        };
        if e.drawn() {
            e.send_text(&p.text);
            self.pending = None;
            self.say("pasted into Claude's input, not sent: Enter there sends it · Ctrl+] comes back");
        } else if p.since.elapsed() > Duration::from_secs(20) {
            self.pending = None;
            self.say("the Claude pane did not draw; nothing was pasted");
        }
    }

    fn ask_confirm(&mut self, text: String) {
        if self.owner_keys() {
            self.mode = Mode::Confirm { text };
        }
    }

    /// `H` and `:hold`: asks y/n before the hold is written; an active hold is said, not written again.
    fn confirm_hold(&mut self, reason: Option<String>) {
        if !self.owner_keys() {
            return;
        }
        let hold = &self.snap.status.card.hold;
        if hold.active {
            let since = hold
                .since
                .map(|t| format!(" for {}", draw::dur((self.now - t).num_seconds())))
                .unwrap_or_default();
            let word = self.cfg.go_word.clone();
            self.say(format!(
                "the work is on hold already{since}; g pastes {word:?} to lift it"
            ));
            return;
        }
        self.mode = Mode::ConfirmHold { reason };
    }

    /// After a y: the hold goes into the ledger with provenance `cockpit_key`, and the state is read again.
    fn write_hold(&mut self, reason: Option<String>, cmd: &std::sync::mpsc::Sender<Command>) {
        match crate::owner::write_hold(&self.cfg, Utc::now(), reason.as_deref()) {
            Ok(_) => {
                let _ = cmd.send(Command::Refresh);
                self.say("hold written (cockpit key); g pastes the go word that lifts it");
            }
            Err(e) => self.say(e),
        }
    }

    /// `s` on the focused ask: `signoff <gate>` for an owner gate waiting.
    fn signoff(&mut self) {
        let gate = self
            .cur_ask()
            .filter(|a| a.kind == AskKind::SignOff)
            .and_then(|a| a.gate.clone());
        match gate.as_deref().and_then(crate::owner::signoff_text) {
            Some(t) => self.ask_confirm(t),
            None => self.say("s signs off an owner gate: focus one in needs you"),
        }
    }

    /// The text that takes a question's defaults: "Q22: b", or "Q22: I take the defaults: 1 sim, 2 só arte."
    fn defaults_text(&self, n: u32) -> Option<String> {
        self.cock.question(n)?.defaults_reply()
    }

    /// A typed answer, picked options spelled out: "Q21: 1 (Ponto fraco tem prioridade dentro do mesmo golpe)".
    fn answer_text(&self, n: u32, picks: &[String], free: &str) -> Option<String> {
        let q = self.cock.question(n);
        let mut parts: Vec<String> = picks
            .iter()
            .map(|k| match q.and_then(|q| q.parsed.items.iter().find(|i| &i.k == k)) {
                Some(i) => format!("{k} ({})", i.short),
                None => k.clone(),
            })
            .collect();
        if !free.trim().is_empty() {
            parts.push(free.trim().to_string());
        }
        crate::owner::answer_text(n, &parts.join("; "))
    }

    /// `:reply <text>`, `:go`, `:stop`, `:answer N <text>`, `:signoff <gate>`, `:hold [reason]`; plain text is a
    /// reply.
    fn command(&mut self, line: &str) {
        let line = line.trim().trim_start_matches(':').trim();
        let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
        let rest = rest.trim();
        match cmd {
            "" => {}
            "go" if rest.is_empty() => self.ask_confirm(crate::owner::go_text(&self.cfg)),
            "signoff" => match crate::owner::signoff_text(rest) {
                Some(t) => self.ask_confirm(t),
                None => self.say(":signoff <gate>"),
            },
            "hold" => self.confirm_hold(Some(rest.to_string()).filter(|r| !r.is_empty())),
            "stop" if rest.is_empty() => self.ask_confirm("stop".into()),
            "reply" if !rest.is_empty() => self.ask_confirm(rest.into()),
            "reply" => self.say(":reply <text>"),
            "answer" => {
                let (n, text) = rest.split_once(' ').unwrap_or((rest, ""));
                match n.trim_start_matches(['Q', 'q']).parse::<u32>() {
                    Ok(n) if !text.trim().is_empty() => {
                        if let Some(t) = self.answer_text(n, &[], text) {
                            self.ask_confirm(t);
                        }
                    }
                    _ => self.say(":answer N <text>"),
                }
            }
            "map" => self.zoom = Some(Zoom::Map),
            "open" | "flow" => self.say(format!(":{cmd}: {PART2}")),
            _ => self.ask_confirm(line.to_string()),
        }
    }

    fn move_need(&mut self, d: i64) {
        let n = self.cock.asks.len() as i64;
        if n > 0 {
            self.need_sel = (self.need_sel as i64 + d).clamp(0, n - 1) as usize;
            self.reader_scroll = 0;
        }
    }

    fn scroll_orch(&mut self, d: i64) {
        self.orch_scroll = (self.orch_scroll as i64 - d).max(0) as usize;
    }

    /// Moves the map selection: ←→ along the areas in order, ↑↓ to the area above or below.
    fn move_map(&mut self, dx: i64, dy: i64) {
        let rows: Vec<Vec<usize>> = self.cock.areas.iter().map(|a| a.tiles.clone()).collect();
        if rows.is_empty() {
            return;
        }
        let cur = self.map_tile();
        let pick = if dy != 0 {
            let (r, c) = rows
                .iter()
                .enumerate()
                .find_map(|(ri, row)| row.iter().position(|&t| Some(t) == cur).map(|ci| (ri as i64, ci)))
                .unwrap_or((0, 0));
            let r = (r + dy).clamp(0, rows.len() as i64 - 1) as usize;
            rows[r][c.min(rows[r].len() - 1)]
        } else {
            let flat: Vec<usize> = rows.iter().flatten().copied().collect();
            let pos = flat.iter().position(|&t| Some(t) == cur).unwrap_or(0) as i64;
            flat[(pos + dx).clamp(0, flat.len() as i64 - 1) as usize]
        };
        self.map_sel = Some(self.cock.tiles[pick].id.clone());
    }

    /// The selected map tile: the chosen one, else the first in flight, else the first.
    pub fn map_tile(&self) -> Option<usize> {
        let all: Vec<usize> = self.cock.areas.iter().flat_map(|a| a.tiles.iter().copied()).collect();
        self.map_sel
            .as_ref()
            .and_then(|id| all.iter().copied().find(|&i| &self.cock.tiles[i].id == id))
            .or_else(|| {
                all.iter()
                    .copied()
                    .find(|&i| self.cock.tiles[i].stage.is_some_and(|s| s != Stage::Pushed))
            })
            .or_else(|| all.first().copied())
    }

    fn open_map(&mut self) {
        if self.focus == Pane::Work
            && let Some(&t) = self.open_slices().get(self.work_sel)
        {
            self.map_sel = Some(self.cock.tiles[t].id.clone());
        }
        self.zoom = Some(Zoom::Map);
    }

    /// z on the focused part.
    fn zoom_in(&mut self) {
        match self.focus {
            Pane::Orch => self.zoom = Some(Zoom::Convo),
            Pane::Needs if !self.cock.asks.is_empty() => {
                self.zoom = Some(Zoom::Reader);
                self.reader_scroll = 0;
            }
            Pane::Needs => {}
            Pane::Work => self.open_map(),
            Pane::Budget => self.say(format!("the budget charts: {PART2}")),
        }
    }

    pub(crate) fn on_key(&mut self, k: KeyEvent, cmd: &std::sync::mpsc::Sender<Command>, pane: (u16, u16)) {
        if let Some(e) = self.embed.as_mut() {
            if embed::is_detach(&k) {
                e.close();
                self.embed = None;
                self.pending = None;
                self.say("left the Claude pane (the session keeps running)");
            } else {
                e.send_key(k);
            }
            return;
        }
        if k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        match std::mem::replace(&mut self.mode, Mode::Normal) {
            Mode::Confirm { text } => {
                match k.code {
                    KeyCode::Char('y') | KeyCode::Char('Y') => self.paste(text, pane),
                    _ => self.say("not sent"),
                }
                return;
            }
            Mode::ConfirmHold { reason } => {
                match k.code {
                    KeyCode::Char('y') | KeyCode::Char('Y') => self.write_hold(reason, cmd),
                    _ => self.say("no hold written"),
                }
                return;
            }
            Mode::Typing { buf, answer, picks } => {
                self.on_typing(k, buf, answer, picks);
                return;
            }
            Mode::Normal => {}
        }
        if let Some(o) = self.overlay {
            match (o, k.code) {
                (Overlay::Notes, KeyCode::Down | KeyCode::Char('j')) => self.notes_scroll += 1,
                (Overlay::Notes, KeyCode::Up | KeyCode::Char('k')) => {
                    self.notes_scroll = self.notes_scroll.saturating_sub(1)
                }
                _ => self.overlay = None,
            }
            return;
        }
        if self.shared_key(k, cmd, pane) {
            return;
        }
        match self.zoom {
            Some(z) => self.zoom_key(z, k, pane),
            None => self.main_key(k, pane),
        }
    }

    fn on_typing(&mut self, k: KeyEvent, mut buf: String, answer: Option<u32>, mut picks: Vec<String>) {
        match k.code {
            KeyCode::Esc => self.say(""),
            KeyCode::Enter => match answer {
                Some(n) => match self.answer_text(n, &picks, &buf) {
                    Some(t) => self.ask_confirm(t),
                    None => self.say("nothing to answer"),
                },
                None => self.command(&buf),
            },
            KeyCode::Backspace => {
                if buf.pop().is_none() {
                    picks.pop();
                }
                self.mode = Mode::Typing { buf, answer, picks };
            }
            KeyCode::Char(c) => {
                let s = c.to_string();
                let option = answer
                    .and_then(|n| self.cock.question(n))
                    .is_some_and(|q| q.parsed.items.iter().any(|i| i.k == s));
                if buf.is_empty() && option {
                    match picks.iter().position(|p| *p == s) {
                        Some(i) => {
                            picks.remove(i);
                        }
                        None => picks.push(s),
                    }
                } else {
                    buf.push(c);
                }
                self.mode = Mode::Typing { buf, answer, picks };
            }
            _ => self.mode = Mode::Typing { buf, answer, picks },
        }
    }

    /// Keys every view shares; true when handled.
    fn shared_key(&mut self, k: KeyEvent, cmd: &std::sync::mpsc::Sender<Command>, pane: (u16, u16)) -> bool {
        match k.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('?') => self.overlay = Some(Overlay::Help),
            KeyCode::Char('i') => {
                self.overlay = Some(Overlay::Notes);
                self.notes_scroll = 0;
            }
            KeyCode::Char('r') => {
                let _ = cmd.send(Command::Refresh);
                self.say("refreshing");
            }
            KeyCode::Char('u') => {
                let _ = cmd.send(Command::RefreshQuotas);
                self.say("reading the quotas");
            }
            KeyCode::Char('t') => self.tools = !self.tools,
            KeyCode::Char('n') => self.open_new(pane.0, pane.1),
            KeyCode::Char('o') => self.open_orchestrator(pane.0, pane.1),
            KeyCode::Char('g') => self.ask_confirm(crate::owner::go_text(&self.cfg)),
            KeyCode::Char('S') => self.ask_confirm("stop".into()),
            KeyCode::Char('H') => self.confirm_hold(None),
            KeyCode::Char('s') if self.focus == Pane::Needs || self.zoom == Some(Zoom::Reader) => self.signoff(),
            KeyCode::Char(':') => {
                self.mode = Mode::Typing {
                    buf: String::new(),
                    answer: None,
                    picks: vec![],
                }
            }
            KeyCode::Char(c @ ('a' | 'd')) if self.focus == Pane::Needs || self.zoom == Some(Zoom::Reader) => {
                match self.cur_ask().map(|a| a.kind) {
                    Some(AskKind::Question(n)) if c == 'a' => {
                        self.mode = Mode::Typing {
                            buf: String::new(),
                            answer: Some(n),
                            picks: vec![],
                        }
                    }
                    Some(AskKind::Question(n)) => match self.defaults_text(n) {
                        Some(t) => self.ask_confirm(t),
                        None => self.say(format!("question {n} has no defaults")),
                    },
                    _ => self.say("a and d work on a question"),
                }
            }
            _ => return false,
        }
        true
    }

    fn zoom_key(&mut self, z: Zoom, k: KeyEvent, pane: (u16, u16)) {
        let page = self.orch_page.max(1) as i64;
        match (z, k.code) {
            (Zoom::Map, KeyCode::Esc | KeyCode::Char('z') | KeyCode::Char('m')) => self.zoom = None,
            (_, KeyCode::Esc | KeyCode::Char('z')) => self.zoom = None,
            (Zoom::Convo, KeyCode::Up | KeyCode::Char('k')) => self.scroll_orch(-1),
            (Zoom::Convo, KeyCode::Down | KeyCode::Char('j')) => self.scroll_orch(1),
            (Zoom::Convo, KeyCode::PageUp) => self.scroll_orch(-page),
            (Zoom::Convo, KeyCode::PageDown) => self.scroll_orch(page),
            (Zoom::Convo, KeyCode::Home) => self.scroll_orch(-1_000_000),
            (Zoom::Convo, KeyCode::End) => self.orch_scroll = 0,
            (Zoom::Convo | Zoom::Reader, KeyCode::Enter) => self.open_orchestrator(pane.0, pane.1),
            (Zoom::Reader, KeyCode::Up | KeyCode::Char('k')) => {
                self.reader_scroll = self.reader_scroll.saturating_sub(1)
            }
            (Zoom::Reader, KeyCode::Down | KeyCode::Char('j')) => self.reader_scroll += 1,
            (Zoom::Reader, KeyCode::PageUp) => self.reader_scroll = self.reader_scroll.saturating_sub(10),
            (Zoom::Reader, KeyCode::PageDown) => self.reader_scroll += 10,
            (Zoom::Reader, KeyCode::Left | KeyCode::Char('h')) => self.move_need(-1),
            (Zoom::Reader, KeyCode::Right | KeyCode::Char('l')) => self.move_need(1),
            (Zoom::Map, KeyCode::Left | KeyCode::Char('h')) => self.move_map(-1, 0),
            (Zoom::Map, KeyCode::Right | KeyCode::Char('l')) => self.move_map(1, 0),
            (Zoom::Map, KeyCode::Up | KeyCode::Char('k')) => self.move_map(0, -1),
            (Zoom::Map, KeyCode::Down | KeyCode::Char('j')) => self.move_map(0, 1),
            (Zoom::Map, KeyCode::Enter) => self.say(format!("a slice's flight: {PART2}")),
            _ => {}
        }
    }

    fn main_key(&mut self, k: KeyEvent, pane: (u16, u16)) {
        let page = self.orch_page.max(1) as i64;
        let up = matches!(
            k.code,
            KeyCode::Up | KeyCode::Char('k') | KeyCode::PageUp | KeyCode::Home
        );
        match k.code {
            KeyCode::Esc => self.say(""),
            KeyCode::Char(c @ '1'..='4') => self.focus = Pane::ALL[(c as u8 - b'1') as usize],
            KeyCode::Tab => self.focus = Pane::ALL[(self.focus.index() + 1) % 4],
            KeyCode::BackTab => self.focus = Pane::ALL[(self.focus.index() + 3) % 4],
            KeyCode::Char('z') => self.zoom_in(),
            KeyCode::Char('m') => self.open_map(),
            KeyCode::Up | KeyCode::Char('k') | KeyCode::Down | KeyCode::Char('j') => {
                let d = if up { -1 } else { 1 };
                match self.focus {
                    Pane::Orch => self.scroll_orch(d),
                    Pane::Needs => self.move_need(d),
                    Pane::Work => {
                        let n = self.open_slices().len() as i64;
                        if n > 0 {
                            self.work_sel = (self.work_sel as i64 + d).clamp(0, n - 1) as usize;
                        }
                    }
                    Pane::Budget => {}
                }
            }
            KeyCode::PageUp | KeyCode::PageDown | KeyCode::Home | KeyCode::End => match (self.focus, k.code) {
                (Pane::Orch, KeyCode::PageUp) => self.scroll_orch(-page),
                (Pane::Orch, KeyCode::PageDown) => self.scroll_orch(page),
                (Pane::Orch, KeyCode::Home) => self.scroll_orch(-1_000_000),
                (Pane::Orch, _) => self.orch_scroll = 0,
                (Pane::Needs, _) => self.move_need(if up { -1000 } else { 1000 }),
                _ => {}
            },
            KeyCode::Enter => match self.focus {
                Pane::Orch => self.open_orchestrator(pane.0, pane.1),
                Pane::Needs => match self.cur_ask().map(|a| a.kind) {
                    Some(AskKind::Question(_) | AskKind::Later) => self.zoom_in(),
                    Some(_) => self.open_orchestrator(pane.0, pane.1),
                    None => {}
                },
                Pane::Work => self.open_map(),
                Pane::Budget => self.say(format!("the budget charts: {PART2}")),
            },
            _ => {}
        }
    }
}

/// The main states drawn once as plain text (`caster cockpit --frame`): the cockpit, a question focused, the work
/// map, the question reader and the conversation zoom.
pub fn frames(cfg: Config, snap: Snapshot, w: u16, h: u16) -> anyhow::Result<String> {
    let mut out = String::new();
    for (name, buf) in states(cfg, snap, w, h)? {
        out.push_str(&format!(
            "── {name} {}\n",
            "─".repeat((w as usize).saturating_sub(name.len() + 4))
        ));
        for y in 0..h {
            let mut row = String::new();
            for x in 0..w {
                row.push_str(buf[(x, y)].symbol());
            }
            out.push_str(row.trim_end());
            out.push('\n');
        }
        out.push('\n');
    }
    Ok(out)
}

/// The main states drawn once, each as its ratatui buffer: `(name, buffer)` in the order of [`frames`].
pub fn states(
    cfg: Config,
    snap: Snapshot,
    w: u16,
    h: u16,
) -> anyhow::Result<Vec<(&'static str, ratatui::buffer::Buffer)>> {
    use ratatui::{Terminal, backend::TestBackend};
    let mut term = Terminal::new(TestBackend::new(w, h))?;
    let mut app = App::new(cfg);
    app.now = snap.taken.unwrap_or_else(Utc::now);
    app.on_snapshot(snap);
    app.status.clear();
    let q = app
        .cock
        .asks
        .iter()
        .position(|a| matches!(a.kind, AskKind::Question(_)));
    let states: [(&str, Pane, Option<Zoom>, Option<usize>); 5] = [
        ("main", Pane::Needs, None, Some(0)),
        ("a question focused", Pane::Needs, None, q),
        ("the work map", Pane::Needs, Some(Zoom::Map), q),
        ("the question reader", Pane::Needs, Some(Zoom::Reader), q),
        ("the conversation", Pane::Orch, Some(Zoom::Convo), Some(0)),
    ];
    let mut out = Vec::new();
    for (name, focus, zoom, sel) in states {
        let Some(sel) = sel else { continue };
        app.focus = focus;
        app.zoom = zoom;
        app.need_sel = sel;
        term.draw(|f| {
            draw::draw(f, &mut app);
        })?;
        out.push((name, term.backend().buffer().clone()));
    }
    Ok(out)
}

/// What the status line says when no orchestrator session is found.
pub fn no_session(orchestrator: &str) -> String {
    let name = orchestrator.trim();
    if name.is_empty() || name == "auto" {
        "no session found working in the repository".into()
    } else {
        format!("no session named {name:?}")
    }
}

pub fn run(factory: caster_state::CtxFactory, cfg: Config) -> anyhow::Result<()> {
    let (snaps, cmd) = collect::spawn(factory, cfg.clone());
    let mut app = App::new(cfg);
    let mut terminal = ratatui::init();
    let started = Instant::now();
    let result = (|| -> anyhow::Result<()> {
        let mut pane = (24u16, 80u16);
        let mut dirty = true;
        let mut last_draw = Instant::now();
        let mut last_sec = Utc::now().timestamp();
        let mut last_out = None;
        while !app.quit {
            while let Ok(s) = snaps.try_recv() {
                if app.status == "reading…" || app.status == "refreshing" {
                    app.status.clear();
                }
                app.on_snapshot(s);
                dirty = true;
            }
            if let Some(e) = app.embed.as_mut() {
                if e.exited() {
                    app.embed = None;
                    app.pending = None;
                    app.say("the Claude process ended");
                    dirty = true;
                } else if e.output_at() != last_out {
                    last_out = e.output_at();
                    dirty = true;
                }
            }
            if app.pending.is_some() {
                app.deliver();
                dirty = true;
            }
            let now = Utc::now();
            if now.timestamp() != last_sec {
                last_sec = now.timestamp();
                dirty = true;
            }
            // The motion tick, only while something animates.
            if app.frame_every().is_some_and(|every| last_draw.elapsed() >= every) {
                dirty = true;
            }
            if dirty {
                app.now = now;
                app.tick = started.elapsed().as_millis() as u64;
                terminal.draw(|f| pane = draw::draw(f, &mut app))?;
                if let Some(e) = app.embed.as_mut() {
                    e.resize(pane.0, pane.1);
                }
                dirty = false;
                last_draw = Instant::now();
            }
            let wait = if app.embed.is_some() { 16 } else { 100 };
            if event::poll(Duration::from_millis(wait))? {
                match event::read()? {
                    Event::Key(k) if k.kind != KeyEventKind::Release => app.on_key(k, &cmd, pane),
                    Event::Paste(s) => {
                        if let Some(e) = app.embed.as_mut() {
                            e.send_text(&s);
                        }
                    }
                    _ => {}
                }
                dirty = true;
            }
        }
        Ok(())
    })();
    ratatui::restore();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    use caster_contracts::config::OwnerGate;
    use caster_contracts::owner::Question as OwnerQuestion;
    use caster_contracts::state::{ActionKind, NextAction};
    use chrono::{Duration as D, Utc};
    use ratatui::{Terminal, backend::TestBackend};

    fn window(label: &str, used: f64, resets: chrono::DateTime<Utc>) -> Window {
        let mut w = Window::default();
        w.label = label.into();
        w.used = used;
        w.resets = Some(resets);
        w
    }

    fn typed_question(n: u32, title: &str, blocks: &[&str], default: Option<&str>) -> OwnerQuestion {
        let mut q = OwnerQuestion::default();
        q.n = n;
        q.title = title.into();
        q.question = format!("{title}?");
        q.blocks = blocks.iter().map(|b| (*b).to_string()).collect();
        q.default = default.map(String::from);
        q
    }

    /// The sample snapshot, every time relative to `at`: the orchestrator blocked with its conversation (the legacy
    /// prose reading) and the typed state that says the same (a hold, three questions, an owner gate waiting, the
    /// next actions, a push owed).
    fn sample_at(at: chrono::DateTime<Utc>) -> Snapshot {
        let now = Some(at);
        let ago = |m: i64| Some(at - D::minutes(m));
        let item = |m: i64, kind: Feed, text: &str| FeedItem::new(ago(m), kind, text);
        let lane = Agent {
            id: "a1".into(),
            job: "0f3c9a1d".into(),
            description: "Merge G21-S2 with review fixes and a very long description that must be cut".into(),
            model: "claude-opus-5-5".into(),
            status: AgentStatus::Running,
            cwd: "C:/wt".into(),
            branch: "lane/G21-S2".into(),
            started: ago(40),
            last: ago(1),
            context: 457_000,
            turns: 120,
            activity: "→ Bash: Run the drills".into(),
            ..Agent::default()
        };
        let step = |sha: &str, subject: &str| Step {
            sha: sha.into(),
            subject: subject.into(),
            when: ago(30),
        };
        let mut claude = Usage::default();
        claude.provider = "claude".into();
        claude.windows = vec![
            window("5h", 72.0, at + D::hours(2)),
            window("week", 18.0, at + D::days(5)),
        ];
        claude.read_at = at;
        let mut exec = Usage::default();
        exec.provider = "exec".into();
        exec.read_at = at;
        exec.note = Some("token expired".into());
        let mut s = Snapshot {
            taken: now,
            claude: Some(claude),
            exec: Some(exec),
            history: (0..12)
                .map(|i| {
                    let mut p = QuotaPoint::default();
                    p.source = "claude".into();
                    p.at = at - D::minutes(5 * (12 - i));
                    p.windows = vec![("5h".into(), 60.0 + i as f64), ("week".into(), 15.0 + i as f64 / 4.0)];
                    p
                })
                .collect(),
            integration: Some(Integration {
                branch: "main".into(),
                head: "74a8868".into(),
                subject: "G30-W3 merged: the pump room".into(),
                ahead: 1,
                behind: 0,
                dirty: 2,
                recent: vec![Commit {
                    sha: "74a8868".into(),
                    when: ago(25),
                    subject: "G30-W3 merged: the pump room".into(),
                    pushed: false,
                }],
            }),
            orchestrator: Some(Orchestrator {
                job: Job {
                    short: "0f3c9a1d".into(),
                    name: "acme".into(),
                    state: "blocked".into(),
                    detail: "agents stopped; awaiting go".into(),
                    needs: "reply go to resume; answer questions 21, 22, 23; provide W2 palette".into(),
                    cwd: "C:/x".into(),
                    session_id: "s".into(),
                    updated: ago(20),
                    tokens: 6_958_157,
                    tasks: 1,
                    live: true,
                    busy: false,
                    ..Job::default()
                },
                feed: vec![
                    item(
                        60,
                        Feed::Said,
                        "Waiting on you: questions 21 and 22.\n- 22: the plan. The W5 lane waits for this.",
                    ),
                    item(50, Feed::You, "hoje não é para puxar trabalho"),
                    item(
                        45,
                        Feed::Said,
                        "Understood: nothing today.\n\nI'm stopping the two agents I just started, then checking that the integration tree is clean, with a line long enough to wrap twice at eighty columns.\n\nThe queue for when you say go is in queue.md:\n1. finish the S2 merge;\n2. write the W5 brief.",
                    ),
                    item(44, Feed::Tool, "→ TaskStop"),
                    item(43, Feed::Notice, "Agent \"Merge E6B, E3C, K2\" was stopped by Claude"),
                    item(30, Feed::Said, "Your palette sign-off for W2 is still open, as before."),
                    item(29, Feed::TurnEnd, "5m"),
                    item(20, Feed::Error, "You've hit your 5-hour limit"),
                ],
                recap: "O objetivo é entregar o alpha 0.1.".into(),
                recap_at: ago(15),
                model: "claude-opus-5-5".into(),
                context: 294_000,
                last: ago(1),
                turn_since: None,
                working: vec![lane.clone()],
                ..Orchestrator::default()
            }),
            agents: vec![lane],
            runs: vec![ExecRun {
                executor: "exec".into(),
                slice: "G29-K2".into(),
                running: true,
                ..ExecRun::default()
            }],
            slices: vec![
                Slice {
                    id: "G21-S2".into(),
                    stage: Stage::Reviewed,
                    flags: vec![],
                    who: "claude".into(),
                    brief: Some(step("b1", "Agents: G21-S2 (bodies) brief")),
                    lane: Some(step("7638a06", "G21-S2: mesh importer")),
                    review: Some(("g21-s2.json".into(), ago(10))),
                    merge: None,
                    active: Some("merge".into()),
                    updated: ago(10),
                },
                Slice {
                    id: "G30-W1".into(),
                    stage: Stage::Pushed,
                    flags: vec![],
                    who: "claude".into(),
                    brief: None,
                    lane: Some(step("479ba1e", "G30-W1: levels study, option B slices W3-W6")),
                    review: None,
                    merge: Some(step("110e738", "G30-W1 merged: the study")),
                    active: None,
                    updated: ago(30),
                },
            ],
            questions: vec![
                Question {
                    number: "21".into(),
                    title: "Golpe (Bastion) — 10-31".into(),
                    open: 1,
                    total: 1,
                    body: "Contexto.\n\n1. (recomendo) Ponto fraco primeiro\n2. Só um flag\n\nResposta:\n".into(),
                },
                Question {
                    number: "22".into(),
                    title: "Planta (W3) — OK antes do W5".into(),
                    open: 2,
                    total: 2,
                    body: "0. OK?  Resposta:\n1. Descida? (padrão: sim)  Resposta:\n".into(),
                },
                Question {
                    number: "9".into(),
                    title: "Munição".into(),
                    open: 1,
                    total: 1,
                    body: "**Resposta:**\n".into(),
                },
            ],
            errors: vec!["git: test".into()],
            ..Snapshot::default()
        };
        let card = &mut s.status.card;
        card.hold.active = true;
        card.hold.since = ago(50);
        card.hold.reason = Some("hoje não".into());
        card.owner.gates_waiting = vec!["w2-palette".into()];
        let mut merge = NextAction::default();
        merge.kind = ActionKind::Merge;
        merge.id = Some("G21-S2".into());
        merge.why = "reviewed, 3/3 decided".into();
        let mut brief = NextAction::default();
        brief.kind = ActionKind::Brief;
        brief.id = Some("G30-W5".into());
        brief.why = "planned".into();
        card.next = vec![merge, brief];
        s.status.questions = vec![
            typed_question(21, "Golpe (Bastion) — 10-31", &["G21-S2"], None),
            typed_question(22, "Planta (W3) — OK antes do W5", &["G30-W5"], Some("sim")),
            typed_question(9, "Munição", &[], Some("b")),
        ];
        s.asked.insert(21, at - D::minutes(60));
        s
    }

    fn sample() -> Snapshot {
        sample_at(Utc::now())
    }

    /// The test settings: the legacy question markers of the sample, and its owner gate.
    fn cfg() -> Config {
        let mut gate = OwnerGate::default();
        gate.name = "w2-palette".into();
        gate.covers = vec!["G30-W2".into(), "G30-W1".into()];
        Config {
            locale: caster_core::locale::preset("legacy"),
            owner_gates: vec![gate],
            ..Config::default()
        }
    }

    fn key(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    /// An app whose confirmed pastes are recorded, not sent to a Claude pane.
    fn recording(cfg: Config) -> App {
        let mut app = App::new(cfg);
        app.sink = Sink::Record(Vec::new());
        app
    }

    fn sent(app: &App) -> Vec<String> {
        match &app.sink {
            Sink::Record(v) => v.clone(),
            Sink::Pane => Vec::new(),
        }
    }

    fn select(app: &mut App, pred: impl Fn(&crate::derive::Ask) -> bool) -> bool {
        match app.cock.asks.iter().position(pred) {
            Some(i) => {
                app.focus = Pane::Needs;
                app.zoom = None;
                app.need_sel = i;
                true
            }
            None => false,
        }
    }

    #[test]
    fn every_state_draws_at_any_size() {
        let sizes = [
            (160, 45),
            (120, 36),
            (200, 60),
            (140, 40),
            (100, 30),
            (80, 24),
            (40, 10),
            (12, 4),
            (1, 1),
        ];
        for (w, h) in sizes {
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            for snap in [Snapshot::default(), sample()] {
                let mut app = App::new(cfg());
                app.on_snapshot(snap);
                for focus in Pane::ALL {
                    for zoom in [None, Some(Zoom::Convo), Some(Zoom::Reader), Some(Zoom::Map)] {
                        for sel in 0..app.cock.asks.len().max(1) {
                            app.focus = focus;
                            app.zoom = zoom;
                            app.need_sel = sel;
                            app.orch_scroll = 3;
                            app.tools = sel % 2 == 1;
                            term.draw(|f| {
                                draw::draw(f, &mut app);
                            })
                            .unwrap();
                        }
                    }
                }
                app.zoom = None;
                for overlay in [Overlay::Help, Overlay::Notes] {
                    app.overlay = Some(overlay);
                    term.draw(|f| {
                        draw::draw(f, &mut app);
                    })
                    .unwrap();
                }
                app.overlay = None;
                for mode in [
                    Mode::Confirm { text: "go".into() },
                    Mode::ConfirmHold {
                        reason: Some("a long reason for the hold".into()),
                    },
                    Mode::Typing {
                        buf: "hello".into(),
                        answer: Some(21),
                        picks: vec!["1".into()],
                    },
                ] {
                    app.mode = mode;
                    term.draw(|f| {
                        draw::draw(f, &mut app);
                    })
                    .unwrap();
                }
            }
        }
    }

    #[test]
    fn actions_ask_first_and_never_send() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(cfg());
        app.on_snapshot(sample());
        app.on_key(key(KeyCode::Char('g')), &tx, (20, 80));
        assert_eq!(app.mode, Mode::Confirm { text: "go".into() });
        app.on_key(key(KeyCode::Char('n')), &tx, (20, 80));
        assert_eq!(app.mode, Mode::Normal);
        assert!(app.embed.is_none() && app.pending.is_none(), "n sends nothing");
        app.on_key(key(KeyCode::Char('S')), &tx, (20, 80));
        assert_eq!(app.mode, Mode::Confirm { text: "stop".into() });
        app.on_key(key(KeyCode::Esc), &tx, (20, 80));
        assert_eq!(app.mode, Mode::Normal);
        assert!(app.embed.is_none() && app.pending.is_none());
    }

    #[test]
    fn answering_picks_options_and_defaults() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(cfg());
        app.on_snapshot(sample());
        assert!(
            select(&mut app, |a| a.kind == AskKind::Question(21)),
            "{:?}",
            app.cock.asks
        );
        app.on_key(key(KeyCode::Char('a')), &tx, (20, 80));
        app.on_key(key(KeyCode::Char('1')), &tx, (20, 80));
        app.on_key(key(KeyCode::Enter), &tx, (20, 80));
        assert_eq!(
            app.mode,
            Mode::Confirm {
                text: "Q21: 1 (Ponto fraco primeiro)".into()
            }
        );
        app.mode = Mode::Normal;
        app.on_key(key(KeyCode::Char('d')), &tx, (20, 80));
        assert_eq!(
            app.mode,
            Mode::Confirm {
                text: "Q21: I take the defaults: 1 (Ponto fraco primeiro, recommended).".into()
            }
        );
        app.mode = Mode::Normal;
        app.command(":answer 22 0 sim, 1 sim");
        assert_eq!(
            app.mode,
            Mode::Confirm {
                text: "Q22: 0 sim, 1 sim".into()
            }
        );
        app.mode = Mode::Normal;
        app.command(":reply carry on");
        assert_eq!(
            app.mode,
            Mode::Confirm {
                text: "carry on".into()
            }
        );
        app.mode = Mode::Normal;
        app.command(":go");
        assert_eq!(app.mode, Mode::Confirm { text: "go".into() });
        app.mode = Mode::Normal;
        app.command(":signoff w2-palette");
        assert_eq!(
            app.mode,
            Mode::Confirm {
                text: "signoff w2-palette".into()
            }
        );
    }

    /// R-SEND-01: whatever an owner key pastes reaches Claude's input as one bracketed line with no carriage return
    /// or line feed, so nothing is sent before the owner presses Enter there.
    #[test]
    fn cockpit_paste_has_no_cr() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = recording(cfg());
        app.on_snapshot(sample());
        let y = |app: &mut App| app.on_key(key(KeyCode::Char('y')), &tx, (20, 80));
        // g: the go word.
        app.on_key(key(KeyCode::Char('g')), &tx, (20, 80));
        y(&mut app);
        // a: an answer with a picked option and typed text.
        assert!(select(&mut app, |a| a.kind == AskKind::Question(21)));
        app.on_key(key(KeyCode::Char('a')), &tx, (20, 80));
        app.on_key(key(KeyCode::Char('1')), &tx, (20, 80));
        for c in "and the rest".chars() {
            app.on_key(key(KeyCode::Char(c)), &tx, (20, 80));
        }
        app.on_key(key(KeyCode::Enter), &tx, (20, 80));
        y(&mut app);
        // d: the defaults.
        assert!(select(&mut app, |a| a.kind == AskKind::Question(21)));
        app.on_key(key(KeyCode::Char('d')), &tx, (20, 80));
        y(&mut app);
        // s: a sign-off, where the asks carry an owner gate (typed state).
        let gated = select(&mut app, |a| a.gate.is_some());
        if gated {
            app.on_key(key(KeyCode::Char('s')), &tx, (20, 80));
            y(&mut app);
        }
        // The : line, with text that tries to end the paste and press Enter.
        app.command(":reply one\rtwo\n\x1b[201~three\r\n");
        y(&mut app);
        let pasted = sent(&app);
        let mut expected = vec![
            "go".to_string(),
            "Q21: 1 (Ponto fraco primeiro); and the rest".to_string(),
            "Q21: I take the defaults: 1 (Ponto fraco primeiro, recommended).".to_string(),
        ];
        if gated {
            expected.push("signoff w2-palette".into());
        }
        expected.push("one two [201~three".into());
        let inner: Vec<String> = pasted
            .iter()
            .map(|p| {
                p.strip_prefix("\x1b[200~")
                    .and_then(|p| p.strip_suffix("\x1b[201~"))
                    .unwrap_or_else(|| panic!("one bracketed paste: {p:?}"))
                    .to_string()
            })
            .collect();
        assert_eq!(inner, expected);
        for p in &pasted {
            assert!(!p.contains(['\r', '\n']), "no CR or LF: {p:?}");
            assert_eq!(
                p.matches('\x1b').count(),
                2,
                "only the paste's own brackets carry ESC: {p:?}"
            );
        }
        assert!(
            app.embed.is_none() && app.pending.is_none(),
            "nothing was sent anywhere else"
        );

        // Any text at all: the paste bytes never carry CR or LF, bracketed or not.
        use proptest::prelude::*;
        let mut runner = proptest::test_runner::TestRunner::default();
        runner
            .run(
                &(proptest::collection::vec(any::<char>(), 0..80), any::<bool>()),
                |(chars, bracketed)| {
                    let text: String = chars.into_iter().collect();
                    let out = embed::paste_bytes(&text, bracketed);
                    prop_assert!(!out.contains(['\r', '\n']), "{out:?}");
                    let body = if bracketed {
                        out.strip_prefix("\x1b[200~")
                            .and_then(|o| o.strip_suffix("\x1b[201~"))
                            .unwrap_or("\x1b")
                            .to_string()
                    } else {
                        out.clone()
                    };
                    prop_assert!(!body.chars().any(|c| c.is_control() && c != '\t'), "{out:?}");
                    Ok(())
                },
            )
            .unwrap();
    }

    #[test]
    fn cockpit_owner_keys_refused_under_agent_markers() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut c = cfg();
        c.agent_markers = vec!["CLAUDECODE".into()];
        let tmp = tempfile::tempdir().unwrap();
        c.ops_dir = tmp.path().join("ops");
        let mut app = recording(c);
        app.on_snapshot(sample());
        for k in ['g', 'S', 'H', 'o', 'n'] {
            app.on_key(key(KeyCode::Char(k)), &tx, (20, 80));
            assert_eq!(app.mode, Mode::Normal, "{k} is refused");
            assert!(app.status.contains("agent markers (CLAUDECODE)"), "{k}: {}", app.status);
            app.status.clear();
        }
        assert!(select(&mut app, |a| a.kind == AskKind::Question(21)));
        app.on_key(key(KeyCode::Char('d')), &tx, (20, 80));
        assert_eq!(app.mode, Mode::Normal, "d is refused");
        app.command(":hold now");
        assert_eq!(app.mode, Mode::Normal, ":hold is refused");
        assert!(
            sent(&app).is_empty() && app.embed.is_none(),
            "nothing pasted, no session opened"
        );
        assert!(!tmp.path().join("ops").exists(), "no hold written");
    }

    #[test]
    fn cockpit_hold_key_writes_after_y() {
        let (tx, rx) = std::sync::mpsc::channel();
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path().join("ops");
        let mut c = cfg();
        c.ops_dir = ops.clone();
        let mut app = recording(c);
        let mut s = sample();
        app.on_snapshot(s.clone());
        app.on_key(key(KeyCode::Char('H')), &tx, (20, 80));
        assert_eq!(app.mode, Mode::Normal, "a hold is already active");
        assert!(app.status.contains("on hold already"), "{}", app.status);
        s.status.card.hold = Default::default();
        app.on_snapshot(s);
        app.on_key(key(KeyCode::Char('H')), &tx, (20, 80));
        assert_eq!(app.mode, Mode::ConfirmHold { reason: None });
        app.on_key(key(KeyCode::Char('n')), &tx, (20, 80));
        assert!(!ops.join("ledger.jsonl").exists(), "n writes nothing");
        app.command(":hold waiting for the review");
        assert_eq!(
            app.mode,
            Mode::ConfirmHold {
                reason: Some("waiting for the review".into())
            }
        );
        app.on_key(key(KeyCode::Char('y')), &tx, (20, 80));
        assert!(app.status.contains("hold written"), "{}", app.status);
        assert_eq!(rx.try_recv().ok(), Some(Command::Refresh), "the state is read again");
        let lines = caster_io::ledger::Ledger::open(&ops)
            .unwrap()
            .read(&Default::default())
            .unwrap();
        let hold = caster_core::owner::hold_state(&lines);
        assert!(hold.active);
        assert_eq!(hold.reason.as_deref(), Some("waiting for the review"));
        assert!(sent(&app).is_empty(), "a hold is written, never pasted");
    }

    #[cfg(not(feature = "legacy-prose"))]
    #[test]
    fn cockpit_signoff_key_names_the_gate() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = recording(cfg());
        app.on_snapshot(sample());
        assert!(select(&mut app, |a| a.kind == AskKind::SignOff));
        assert_eq!(
            app.cur_ask().unwrap().links,
            ["G30-W1"],
            "the gate's covered slices light up"
        );
        app.on_key(key(KeyCode::Char('s')), &tx, (20, 80));
        assert_eq!(
            app.mode,
            Mode::Confirm {
                text: "signoff w2-palette".into()
            }
        );
        app.mode = Mode::Normal;
        assert!(select(&mut app, |a| a.kind == AskKind::Push));
        app.on_key(key(KeyCode::Char('s')), &tx, (20, 80));
        assert_eq!(app.mode, Mode::Normal, "s works on a sign-off only");
        assert!(app.status.contains("owner gate"), "{}", app.status);
    }

    #[test]
    fn only_spinners_run_at_ten_frames() {
        let mut app = App::new(cfg());
        let mut s = sample();
        app.on_snapshot(s.clone());
        assert_eq!(app.frame_every(), Some(Duration::from_millis(100)), "a lane works");
        let o = s.orchestrator.as_mut().unwrap();
        o.working.clear();
        o.job.busy = false;
        s.runs.iter_mut().for_each(|k| k.running = false);
        s.slices.iter_mut().for_each(|x| x.active = None);
        app.on_snapshot(s.clone());
        assert_eq!(
            app.frame_every(),
            Some(Duration::from_millis(500)),
            "the waiting pulse alone"
        );
        s.orchestrator.as_mut().unwrap().job.state = "idle".into();
        app.on_snapshot(s);
        assert_eq!(app.frame_every(), None, "nothing moves");
    }

    #[test]
    fn focus_scroll_and_zoom_keys() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(cfg());
        app.on_snapshot(sample());
        app.on_key(key(KeyCode::Char('1')), &tx, (20, 80));
        assert_eq!(app.focus, Pane::Orch);
        app.on_key(key(KeyCode::Up), &tx, (20, 80));
        app.on_key(key(KeyCode::Up), &tx, (20, 80));
        assert_eq!(app.orch_scroll, 2, "up scrolls the conversation back");
        app.on_key(key(KeyCode::End), &tx, (20, 80));
        assert_eq!(app.orch_scroll, 0, "End follows it again");
        app.on_key(key(KeyCode::Tab), &tx, (20, 80));
        assert_eq!(app.focus, Pane::Needs);
        app.on_key(key(KeyCode::Down), &tx, (20, 80));
        assert_eq!(app.need_sel, 1);
        app.on_key(key(KeyCode::Char('m')), &tx, (20, 80));
        assert_eq!(app.zoom, Some(Zoom::Map));
        app.on_key(key(KeyCode::Esc), &tx, (20, 80));
        assert_eq!(app.zoom, None);
        app.on_key(key(KeyCode::Char('4')), &tx, (20, 80));
        app.on_key(key(KeyCode::Char('z')), &tx, (20, 80));
        assert_eq!(app.zoom, None);
        assert!(app.status.contains("part 2"));
        app.on_key(key(KeyCode::Char('3')), &tx, (20, 80));
        app.on_key(key(KeyCode::Char('z')), &tx, (20, 80));
        assert_eq!(app.zoom, Some(Zoom::Map));
        assert_eq!(
            app.map_sel.as_deref(),
            Some("G21-S2"),
            "z on work opens the map on the selected slice"
        );
        app.on_key(key(KeyCode::Right), &tx, (20, 80));
        assert_ne!(app.map_sel.as_deref(), Some("G21-S2"), "arrows move on the map");
    }

    /// The frames as text with the wall-clock times masked: the conversation and the gauges show local times, which
    /// depend on the machine's time zone.
    #[cfg(not(feature = "legacy-prose"))]
    fn masked(text: &str) -> String {
        let clock = regex::Regex::new(r"\b\d{2}:\d{2}\b").unwrap();
        let day = regex::Regex::new(r"\b(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun)\b").unwrap();
        let date = regex::Regex::new(r"\b\d{2} (?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)\b").unwrap();
        let t = clock.replace_all(text, "hh:mm");
        let t = date.replace_all(&t, "DD Mmm");
        day.replace_all(&t, "Ddd").into_owned()
    }

    /// The TestBackend goldens of architecture §14: the main frames at the two designed sizes.
    #[cfg(not(feature = "legacy-prose"))]
    #[test]
    fn cockpit_frames_160x45() {
        use chrono::TimeZone;
        let at = Utc.with_ymd_and_hms(2026, 11, 14, 15, 0, 0).unwrap();
        let text = frames(cfg(), sample_at(at), 160, 45).unwrap();
        insta::assert_snapshot!("frames_160x45", masked(&text));
    }

    #[cfg(not(feature = "legacy-prose"))]
    #[test]
    fn cockpit_frames_120x36() {
        use chrono::TimeZone;
        let at = Utc.with_ymd_and_hms(2026, 11, 14, 15, 0, 0).unwrap();
        let text = frames(cfg(), sample_at(at), 120, 36).unwrap();
        insta::assert_snapshot!("frames_120x36", masked(&text));
    }
}
