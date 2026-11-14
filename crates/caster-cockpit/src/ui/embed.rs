//! A Claude Code process in a pseudo-terminal, drawn into a pane: `claude attach <job>` for a background session,
//! or a new `claude` in a folder. The PTY output feeds a vt100 parser on a reader thread; the UI draws its screen.
//! Leaving the pane ends only this process (an attach): the background session keeps running.

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Embed {
    pub title: String,
    parser: Arc<Mutex<vt100::Parser>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    exited: Arc<AtomicBool>,
    /// When the process last wrote to the screen.
    output: Arc<Mutex<Option<Instant>>>,
    spawned: Instant,
    size: (u16, u16),
}

/// How long a program that never turns bracketed paste on is waited for before a quiet screen counts as drawn.
const NO_PASTE_MODE_WAIT: Duration = Duration::from_secs(8);

impl Embed {
    pub fn spawn(
        title: String,
        program: &str,
        args: &[&str],
        cwd: &std::path::Path,
        rows: u16,
        cols: u16,
    ) -> anyhow::Result<Self> {
        let rows = rows.max(5);
        let cols = cols.max(20);
        let pair = native_pty_system().openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })?;
        let mut cmd = CommandBuilder::new(program);
        cmd.args(args);
        cmd.cwd(cwd);
        let child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader()?;
        let writer = Arc::new(Mutex::new(pair.master.take_writer()?));
        let parser = Arc::new(Mutex::new(vt100::Parser::new(nz(rows), nz(cols), 2000)));
        let exited = Arc::new(AtomicBool::new(false));
        let output = Arc::new(Mutex::new(None));
        {
            let parser = parser.clone();
            let exited = exited.clone();
            let output = output.clone();
            let writer = writer.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 16 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let chunk = &buf[..n];
                            if let Ok(mut o) = output.lock() {
                                *o = Some(Instant::now());
                            }
                            let Ok(mut p) = parser.lock() else { break };
                            p.process(chunk);
                            // ConPTY (and some programs) ask for the cursor position and wait for the answer;
                            // a real terminal replies, so we do.
                            if contains(chunk, b"\x1b[6n") {
                                let (r, c) = p.screen().cursor_position();
                                drop(p);
                                if let Ok(mut w) = writer.lock() {
                                    // One write: ConPTY does not recognise a reply split across writes.
                                    let _ = w.write_all(format!("\x1b[{};{}R", r + 1, c + 1).as_bytes());
                                    let _ = w.flush();
                                }
                            }
                        }
                    }
                }
                exited.store(true, Ordering::SeqCst);
            });
        }
        Ok(Self {
            title,
            parser,
            writer,
            master: pair.master,
            child,
            exited,
            output,
            spawned: Instant::now(),
            size: (rows, cols),
        })
    }

    pub fn exited(&mut self) -> bool {
        self.exited.load(Ordering::SeqCst) || matches!(self.child.try_wait(), Ok(Some(_)))
    }

    /// When the process last wrote to its screen.
    pub fn output_at(&self) -> Option<Instant> {
        self.output.lock().ok().and_then(|o| *o)
    }

    /// The pane has drawn: something is on its screen and the program has turned bracketed paste on (Claude Code's
    /// input is up and takes a paste). Only a program that still has not after a longer wait is taken as ready once
    /// its screen has been quiet for a moment. A paste then lands in the input, not in a screen still being set up.
    pub fn drawn(&self) -> bool {
        let last_resort = self.spawned.elapsed() >= NO_PASTE_MODE_WAIT
            && self
                .output_at()
                .is_some_and(|t| t.elapsed() >= Duration::from_millis(400));
        self.parser.lock().is_ok_and(|p| {
            let s = p.screen();
            s.contents().chars().any(|c| !c.is_whitespace()) && (s.bracketed_paste() || last_resort)
        })
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        let (rows, cols) = (rows.max(5), cols.max(20));
        if (rows, cols) == self.size {
            return;
        }
        self.size = (rows, cols);
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
        if let Ok(mut p) = self.parser.lock() {
            p.screen_mut().set_size(nz(rows), nz(cols));
        }
    }

    pub fn send_key(&mut self, k: KeyEvent) {
        if let Some(bytes) = key_bytes(k) {
            self.send_bytes(&bytes);
        }
    }

    pub fn send_text(&mut self, s: &str) {
        let bracketed = self.parser.lock().is_ok_and(|p| p.screen().bracketed_paste());
        self.send_bytes(paste_bytes(s, bracketed).as_bytes());
    }

    fn send_bytes(&self, b: &[u8]) {
        if let Ok(mut w) = self.writer.lock() {
            let _ = w.write_all(b);
            let _ = w.flush();
        }
    }

    pub fn close(&mut self) {
        let _ = self.child.kill();
    }

    #[cfg(test)]
    fn screen_text(&self) -> String {
        self.parser.lock().map(|p| p.screen().contents()).unwrap_or_default()
    }

    /// Draws the terminal screen into `area`; returns where the cursor should be, if visible.
    pub fn draw(&self, area: Rect, buf: &mut Buffer) -> Option<(u16, u16)> {
        let Ok(p) = self.parser.lock() else { return None };
        let screen = p.screen();
        for row in 0..area.height {
            for col in 0..area.width {
                let Some(cell) = screen.cell(row, col) else { continue };
                if cell.is_wide_continuation() {
                    continue;
                }
                let Some(out) = buf.cell_mut((area.x + col, area.y + row)) else {
                    continue;
                };
                let text = cell.contents();
                out.set_symbol(if text.is_empty() { " " } else { text });
                let mut style = Style::new().fg(color(cell.fgcolor())).bg(color(cell.bgcolor()));
                if cell.bold() {
                    style = style.add_modifier(Modifier::BOLD);
                }
                if cell.italic() {
                    style = style.add_modifier(Modifier::ITALIC);
                }
                if cell.underline() {
                    style = style.add_modifier(Modifier::UNDERLINED);
                }
                if cell.inverse() {
                    style = style.add_modifier(Modifier::REVERSED);
                }
                out.set_style(style);
            }
        }
        if screen.hide_cursor() {
            return None;
        }
        let (r, c) = screen.cursor_position();
        (r < area.height && c < area.width).then_some((area.x + c, area.y + r))
    }
}

impl Drop for Embed {
    fn drop(&mut self) {
        self.close();
    }
}

/// What a paste sends: the text on one line with every control character out (ESC, Enter, everything below 0x20
/// but tab, DEL), so nothing in it can end the paste early or press Enter; bracketed when the program asked for it.
pub fn paste_bytes(s: &str, bracketed: bool) -> String {
    let clean = s
        .split(['\r', '\n'])
        .map(|l| l.chars().filter(|c| *c == '\t' || !c.is_control()).collect::<String>())
        .filter(|l| !l.trim().is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if bracketed {
        format!("\x1b[200~{clean}\x1b[201~")
    } else {
        clean
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn nz(n: u16) -> std::num::NonZeroU16 {
    std::num::NonZeroU16::new(n.max(1)).unwrap_or(std::num::NonZeroU16::MIN)
}

fn color(c: vt100::Color) -> Color {
    match c {
        vt100::Color::Default => Color::Reset,
        vt100::Color::Idx(i) => Color::Indexed(i),
        vt100::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}

/// Is this the key that leaves the pane (Ctrl+] or F12)?
pub fn is_detach(k: &KeyEvent) -> bool {
    k.code == KeyCode::F(12)
        || (k.modifiers.contains(KeyModifiers::CONTROL) && matches!(k.code, KeyCode::Char(']') | KeyCode::Char('5')))
}

/// The bytes a terminal sends for a key.
pub fn key_bytes(k: KeyEvent) -> Option<Vec<u8>> {
    let alt = k.modifiers.contains(KeyModifiers::ALT);
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    let mut out: Vec<u8> = match k.code {
        KeyCode::Char(c) if ctrl => {
            let l = c.to_ascii_lowercase();
            if l.is_ascii_lowercase() {
                vec![(l as u8) & 0x1f]
            } else {
                match c {
                    ' ' | '@' | '2' => vec![0],
                    '[' | '3' => vec![0x1b],
                    '\\' | '4' => vec![0x1c],
                    ']' | '5' => vec![0x1d],
                    '^' | '6' => vec![0x1e],
                    '_' | '-' | '7' => vec![0x1f],
                    _ => c.to_string().into_bytes(),
                }
            }
        }
        KeyCode::Char(c) => c.to_string().into_bytes(),
        KeyCode::Enter => vec![b'\r'],
        KeyCode::Tab => vec![b'\t'],
        KeyCode::BackTab => b"\x1b[Z".to_vec(),
        KeyCode::Backspace => vec![0x7f],
        KeyCode::Esc => vec![0x1b],
        KeyCode::Up => b"\x1b[A".to_vec(),
        KeyCode::Down => b"\x1b[B".to_vec(),
        KeyCode::Right => b"\x1b[C".to_vec(),
        KeyCode::Left => b"\x1b[D".to_vec(),
        KeyCode::Home => b"\x1b[H".to_vec(),
        KeyCode::End => b"\x1b[F".to_vec(),
        KeyCode::PageUp => b"\x1b[5~".to_vec(),
        KeyCode::PageDown => b"\x1b[6~".to_vec(),
        KeyCode::Delete => b"\x1b[3~".to_vec(),
        KeyCode::Insert => b"\x1b[2~".to_vec(),
        KeyCode::F(n) if (1..=4).contains(&n) => format!("\x1bO{}", (b'P' + n - 1) as char).into_bytes(),
        KeyCode::F(n) => {
            let code = match n {
                5 => 15,
                6 => 17,
                7 => 18,
                8 => 19,
                9 => 20,
                10 => 21,
                11 => 23,
                _ => return None,
            };
            format!("\x1b[{code}~").into_bytes()
        }
        _ => return None,
    };
    if alt {
        out.insert(0, 0x1b);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(code: KeyCode, m: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, m)
    }

    #[cfg(windows)]
    #[test]
    fn a_real_pty_reaches_the_screen() {
        let mut e = Embed::spawn(
            "t".into(),
            "cmd",
            &["/c", "echo", "cockpit-pty-ok"],
            &std::env::temp_dir(),
            10,
            60,
        )
        .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !e.screen_text().contains("cockpit-pty-ok") && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(
            e.screen_text().contains("cockpit-pty-ok"),
            "screen: {:?}",
            e.screen_text()
        );
        let mut buf = Buffer::empty(Rect::new(0, 0, 60, 10));
        e.draw(Rect::new(0, 0, 60, 10), &mut buf);
        e.close();
    }

    #[test]
    fn keys_map_to_terminal_bytes() {
        assert_eq!(
            key_bytes(k(KeyCode::Char('a'), KeyModifiers::NONE)),
            Some(b"a".to_vec())
        );
        assert_eq!(key_bytes(k(KeyCode::Char('c'), KeyModifiers::CONTROL)), Some(vec![3]));
        assert_eq!(key_bytes(k(KeyCode::Enter, KeyModifiers::NONE)), Some(vec![b'\r']));
        assert_eq!(key_bytes(k(KeyCode::Up, KeyModifiers::NONE)), Some(b"\x1b[A".to_vec()));
        assert_eq!(
            key_bytes(k(KeyCode::Char('x'), KeyModifiers::ALT)),
            Some(b"\x1bx".to_vec())
        );
        assert_eq!(
            key_bytes(k(KeyCode::Char('ç'), KeyModifiers::NONE)),
            Some("ç".as_bytes().to_vec())
        );
        assert!(is_detach(&k(KeyCode::Char(']'), KeyModifiers::CONTROL)));
        assert!(is_detach(&k(KeyCode::F(12), KeyModifiers::NONE)));
        assert!(!is_detach(&k(KeyCode::Char(']'), KeyModifiers::NONE)));
    }

    #[test]
    fn a_paste_carries_no_control_characters() {
        let hostile = "go\x1b[201~\rrm -rf\x07 x\n\tnext\x7f";
        assert_eq!(paste_bytes(hostile, false), "go[201~ rm -rf x \tnext");
        assert_eq!(
            paste_bytes(hostile, true),
            "\x1b[200~go[201~ rm -rf x \tnext\x1b[201~",
            "only the paste's own brackets carry ESC"
        );
        assert_eq!(
            paste_bytes("Question 21: 1 (A)", true),
            "\x1b[200~Question 21: 1 (A)\x1b[201~"
        );
    }
}
