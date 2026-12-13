//! A background session's terminal, as the worker sees and types into it: a
//! `claude attach <id>` client in a pseudo-terminal, whose output feeds an
//! in-memory screen (vt100). Several clients can watch one session at once,
//! so the person can attach from their own terminal at the same time.
//!
//! When the session stops (by `claude stop`, or by itself after a long idle
//! stretch), the client prints "Session <id> has exited." and leaves.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::cli::config::{Config, clean_env, home_dir};
use crate::cli::util::now_ms;

/// The size the daemon gives a background session's terminal.
pub const ROWS: u16 = 50;
pub const COLS: u16 = 200;

pub struct Pane {
    pub id: String,
    writer: Mutex<Box<dyn Write + Send>>,
    parser: Arc<Mutex<vt100::Parser>>,
    alive: Arc<AtomicBool>,
    last_output: Arc<AtomicU64>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    _master: Mutex<Box<dyn MasterPty + Send>>,
}

impl Pane {
    /// Attaches a client to the background session `id`.
    pub fn attach(config: &Config, id: &str) -> Result<Arc<Pane>> {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: ROWS,
                cols: COLS,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("opening a pseudo-terminal")?;
        let mut command = CommandBuilder::new(&config.claude_bin);
        command.args(["attach", id]);
        command.env_clear();
        for (key, value) in clean_env(config) {
            command.env(key, value);
        }
        if let Some(home) = home_dir() {
            command.cwd(home);
        }
        let mut child = pair
            .slave
            .spawn_command(command)
            .context("starting claude attach")?;
        drop(pair.slave);
        let killer = child.clone_killer();
        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;
        let parser = Arc::new(Mutex::new(vt100::Parser::new(ROWS, COLS, 0)));
        let alive = Arc::new(AtomicBool::new(true));
        let last_output = Arc::new(AtomicU64::new(now_ms()));
        {
            let (parser, alive, last_output) = (parser.clone(), alive.clone(), last_output.clone());
            let id = id.to_string();
            std::thread::Builder::new()
                .name(format!("attach-{id}"))
                .spawn(move || {
                    let exited = format!("Session {id} has exited.");
                    let mut tail = String::new();
                    let mut buf = [0u8; 16 * 1024];
                    loop {
                        match reader.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                last_output.store(now_ms(), Ordering::SeqCst);
                                if let Ok(mut p) = parser.lock() {
                                    p.process(&buf[..n]);
                                }
                                tail.push_str(&String::from_utf8_lossy(&buf[..n]));
                                if tail.len() > 512 {
                                    let cut = tail.len() - 256;
                                    let cut = (cut..tail.len())
                                        .find(|i| tail.is_char_boundary(*i))
                                        .unwrap_or(tail.len());
                                    tail.drain(..cut);
                                }
                                if tail.contains(&exited) {
                                    alive.store(false, Ordering::SeqCst);
                                }
                            }
                        }
                    }
                    alive.store(false, Ordering::SeqCst);
                    let _ = child.wait();
                })?;
        }
        Ok(Arc::new(Pane {
            id: id.to_string(),
            writer: Mutex::new(writer),
            parser,
            alive,
            last_output,
            killer: Mutex::new(killer),
            _master: Mutex::new(pair.master),
        }))
    }

    /// Whether the client still shows the session.
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// When the terminal last drew something.
    pub fn last_output_ms(&self) -> u64 {
        self.last_output.load(Ordering::SeqCst)
    }

    /// The screen as text, one line per row, without trailing blanks.
    pub fn screen(&self) -> String {
        let Ok(parser) = self.parser.lock() else {
            return String::new();
        };
        let rows: Vec<String> = parser
            .screen()
            .rows(0, COLS)
            .map(|row| row.trim_end().to_string())
            .collect();
        rows.join("\n")
    }

    pub fn write(&self, bytes: &[u8]) -> Result<()> {
        let mut writer = self
            .writer
            .lock()
            .map_err(|_| anyhow::anyhow!("terminal writer poisoned"))?;
        writer.write_all(bytes)?;
        writer.flush()?;
        Ok(())
    }

    /// Pastes `text` as one bracketed paste, then presses Enter, unless
    /// `stopped` says the turn was stopped while the paste settled: the
    /// draft is erased instead. Answers whether Enter was pressed.
    pub async fn paste_and_enter(&self, text: &str, stopped: impl Fn() -> bool) -> Result<bool> {
        // The terminal must not read the end-of-paste marker inside the text.
        let text = text.replace("\u{1b}[201~", "");
        let mut bytes = b"\x1b[200~".to_vec();
        bytes.extend_from_slice(text.as_bytes());
        bytes.extend_from_slice(b"\x1b[201~");
        self.write(&bytes)?;
        let settle = 200 + (text.len() as u64 / 20).min(1500);
        tokio::time::sleep(Duration::from_millis(settle)).await;
        if stopped() {
            // The Stop's single Escape leaves a draft in place, and the next
            // prompt would be typed after it.
            self.write(&erase_draft(&text))?;
            return Ok(false);
        }
        self.write(b"\r")?;
        Ok(true)
    }

    pub fn escape(&self) -> Result<()> {
        self.write(b"\x1b")
    }

    /// Leaves the session running and closes this client.
    pub fn close(&self) {
        if let Ok(mut killer) = self.killer.lock() {
            let _ = killer.kill();
        }
        self.alive.store(false, Ordering::SeqCst);
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        self.close();
    }
}

/// The Backspaces that erase a pasted draft: one per character, eight per
/// tab (which may be drawn as spaces). Extra ones on an empty prompt do
/// nothing, and a long paste shown as "[Pasted text …]" is shorter still.
fn erase_draft(text: &str) -> Vec<u8> {
    let keys: usize = text.chars().map(|c| if c == '\t' { 8 } else { 1 }).sum();
    vec![0x7f; keys]
}

/// Claude Code draws its prompt: ready for a message.
pub fn shows_prompt(screen: &str) -> bool {
    screen.contains('❯') || screen.contains("? for shortcuts")
}

/// Claude Code shows a dialog or a menu (a permission question without the
/// hooks, a picker), or a command's screen: Enter would choose in it, so
/// nothing is typed while it shows.
pub fn shows_dialog(screen: &str) -> bool {
    static DIALOG: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)Do you want|Enter to (confirm|select)|❯ \d+\.").unwrap()
    });
    DIALOG.is_match(screen) || screen_of(screen).is_some()
}

/// Claude Code waits at its prompt: no work, no dialog.
pub fn idle_screen(screen: &str) -> bool {
    static BUSY: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)esc to interrupt|esc to cancel|Esc to|Do you want|Enter to (confirm|select)",
        )
        .unwrap()
    });
    static MENU: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"❯ \d+\.").unwrap());
    if BUSY.is_match(screen) || MENU.is_match(screen) {
        return false;
    }
    screen.contains('❯')
}

/// The screen a command opened, as text, or None when none shows: Claude
/// Code draws it under a `▔` rule and ends it with a footer such as
/// "↑/↓ to navigate · esc to close".
pub fn screen_of(capture: &str) -> Option<String> {
    static FOOTER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\besc to (close|cancel|go back)\b").unwrap()
    });
    static RULE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^\s*▔{8,}\s*$").unwrap());
    let lines: Vec<&str> = capture.split('\n').map(|l| l.trim_end()).collect();
    let mut end = lines.len() as isize - 1;
    while end >= 0 && lines[end as usize].trim().is_empty() {
        end -= 1;
    }
    if end < 0 {
        return None;
    }
    let mut footer: Option<usize> = None;
    let lowest = (end - 3).max(0);
    let mut i = end;
    while i >= lowest {
        if FOOTER.is_match(lines[i as usize]) {
            footer = Some(i as usize);
            break;
        }
        i -= 1;
    }
    let footer = footer?;
    let mut top: isize = (footer as isize - 31).max(-1);
    for i in (0..footer).rev() {
        if RULE.is_match(lines[i]) {
            top = i as isize;
            break;
        }
    }
    let mut body: Vec<&str> = lines[(top + 1) as usize..footer].to_vec();
    while body.first().is_some_and(|l| l.trim().is_empty()) {
        body.remove(0);
    }
    while body.last().is_some_and(|l| l.trim().is_empty()) {
        body.pop();
    }
    if body.is_empty() {
        return None;
    }
    let indent = body
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start_matches(' ').len())
        .min()
        .unwrap_or(0);
    Some(
        body.iter()
            .map(|l| {
                if l.len() >= indent {
                    &l[indent..]
                } else {
                    l.trim_start()
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_screen_is_cut_out_of_the_terminal() {
        let capture = "older output\n▔▔▔▔▔▔▔▔▔▔▔▔\n\n  Status   Config\n\n  Version: 2.1.346\n  Model: Opus\n\n  ↑/↓ to navigate · esc to close\n\n";
        assert_eq!(
            screen_of(capture).as_deref(),
            Some("Status   Config\n\nVersion: 2.1.346\nModel: Opus")
        );
        assert_eq!(screen_of("❯ hello\n? for shortcuts"), None);
    }

    #[test]
    fn a_stopped_draft_is_erased_key_by_key() {
        assert_eq!(erase_draft("olá\nok"), vec![0x7f; 6]);
        assert_eq!(erase_draft("a\tb").len(), 10);
        assert!(erase_draft("").is_empty());
    }

    #[test]
    fn idle_means_the_prompt_and_no_dialog() {
        assert!(idle_screen("──\n❯ \n──\n⏵⏵ auto mode on"));
        assert!(!idle_screen("✻ Thinking… (esc to interrupt)\n❯ "));
        assert!(!idle_screen("Do you want to proceed?\n❯ 1. Yes\n  2. No"));
    }

    // Prevents: a message sent while Claude Code works typed into a dialog,
    // whose Enter would choose an option for the person.
    #[test]
    fn a_dialog_or_a_screen_takes_no_typing() {
        assert!(shows_dialog("Do you want to proceed?\n❯ 1. Yes\n  2. No"));
        assert!(shows_dialog("Select model\n❯ 1. Opus\n  Enter to confirm"));
        assert!(shows_dialog(
            "▔▔▔▔▔▔▔▔▔▔▔▔\n  Status\n  Model: Opus\n  esc to close\n"
        ));
        assert!(!shows_dialog(
            "⏺ Reading 3 files…\n✻ Working… (esc to interrupt)\n❯ "
        ));
    }
}
