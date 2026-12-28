//! A message Claude Code puts back in its prompt.
//!
//! Stopped before it answered anything, a message is taken out of the
//! conversation and stands in the prompt again, for the person at the terminal
//! to change. The Chat keeps it as sent, and would type the next one behind it:
//! Claude would read the two as one, or the shell would run them.
//!
//! What stands there after an Escape (2.1.339 and 2.1.358, the same):
//!
//! - The message, when nothing of the answer was drawn: no token yet, thinking
//!   (over or not), or a call whose input was still coming. It is back in a
//!   tenth of a second to more than one, and the transcript says nothing. So is
//!   a `!` command that was not over, still for the shell.
//! - Nothing, once Claude wrote some text or a call ran. The transcript says
//!   `[Request interrupted by user]`.
//! - What the person was writing there, alone: the message stays in the
//!   conversation, and the transcript says so in the same way.
//! - Messages sent into the turn run next, and a second Escape puts them back
//!   together, a line each.
//!
//! One paste of four lines or more, or of 800 characters, is back as
//! `[Pasted text #2 +5 lines]`. A `/name` whose arguments were a paste of their
//! own, and a `!` command, are back written out.
//!
//! So what goes is decided by what the prompt shows: only the Chat's message,
//! whole and nothing else. The person's words, also beside it, stay.

use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

use crate::cli::chat::user_text;
use crate::cli::pane::{Pane, draws};
use crate::cli::sess::Sess;
use crate::cli::util::{now_ms, sleep_ms};
use crate::cli::worker::Worker;

/// How long the transcript may take to say that Claude Code kept a message.
const LINE_MS: u64 = 300;
/// How long after an Escape the message may take to be back.
const BACK_MS: u64 = 5_000;

/// What the Chat typed last, until the transcript shows that Claude Code goes
/// on from it, and won't put it back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Typed {
    /// One, or the messages sent into a turn that Claude Code ran after it.
    pub texts: Vec<String>,
    /// The transcript has it: what is written next there is about it.
    #[serde(default)]
    pub read: bool,
    /// When a Stop in the Chat pressed Escape for it.
    #[serde(default)]
    pub stopped: Option<u64>,
}

impl Typed {
    pub fn new(text: &str) -> Self {
        Typed {
            texts: vec![text.to_string()],
            read: false,
            stopped: None,
        }
    }

    /// It, when the shell runs it.
    pub fn command(&self) -> Option<&str> {
        let [text] = &self.texts[..] else { return None };
        Some(text.as_str()).filter(|text| text.starts_with('!'))
    }
}

/// Notes in [`Sess::typed`] what `entry`, a line of the transcript, says of it.
pub(crate) fn follow(s: &mut Sess, entry: &Value) {
    if entry["isSidechain"] == true || s.typed.is_none() && s.steers.is_empty() {
        return;
    }
    let read = s.typed.as_ref().is_some_and(|typed| typed.read);
    let over = match entry["type"].as_str() {
        Some("assistant") => true,
        Some("system") => matches!(
            entry["subtype"].as_str(),
            Some("turn_duration" | "local_command")
        ),
        Some("user") if entry["isMeta"] != true && entry["isCompactSummary"] != true => {
            return follow_prompt(s, entry, read);
        }
        _ => false,
    };
    if over && read {
        s.typed = None;
    }
}

fn follow_prompt(s: &mut Sess, entry: &Value, read: bool) {
    let text = user_text(&entry["message"]["content"]);
    let text = text.trim();
    if text.is_empty() || text.starts_with("<bash-std") {
        return;
    }
    if text.starts_with("[Request interrupted by user") || text.starts_with("<local-command-std") {
        if read {
            s.typed = None;
        }
        return;
    }
    // A run of its own, while the message may stand in the prompt.
    if text.starts_with("<task-notification") || crate::cli::peer::origin(entry).is_some() {
        if let Some(typed) = &mut s.typed {
            typed.read = false;
        }
        return;
    }
    let ours = s.typed.as_ref().is_some_and(|typed| {
        if text.starts_with("<bash-input>") {
            return typed
                .command()
                .is_some_and(|command| crate::cli::shell::ran(text, command));
        }
        if text.starts_with("<command-") {
            return !read && typed.texts[0].trim_start().starts_with('/');
        }
        crate::cli::steer::says(text, &typed.texts.join("\n"))
    });
    if ours {
        if let Some(typed) = &mut s.typed {
            typed.read = true;
        }
    } else if let Some(text) = crate::cli::steer::sent_into_the_turn(&s.steers, text) {
        // Several run one after the other, with nothing between them.
        let mut texts = s.typed.take().filter(|_| read).map_or(vec![], |t| t.texts);
        texts.push(text);
        s.typed = Some(Typed {
            texts,
            read: true,
            stopped: None,
        });
    } else if read || s.typed.as_ref().is_some_and(|t| t.stopped.is_some()) {
        // The person's: they sent what stood in the prompt, or wrote over it.
        // Before the message was read, a prompt that waited is ahead of it.
        s.typed = None;
    }
}

/// A Stop in the Chat pressed Escape: what was typed last may be back.
pub(crate) fn stopped(s: &mut Sess) {
    if let Some(typed) = &mut s.typed {
        typed.stopped = Some(now_ms());
    }
}

/// What stands in Claude Code's prompt.
#[derive(Debug, PartialEq)]
pub(crate) struct Draft {
    /// The characters that show, behind a `!` when it is for the shell. No
    /// spaces and no ends of lines: the prompt wraps, and trims.
    text: String,
    /// It is taller than the prompt, and `text` is its end.
    cut: bool,
    /// The cursor is not at its end: somebody is changing it.
    moved: bool,
}

/// The characters of `text` that show, as [`Draft`] has them.
fn solid(text: &str) -> String {
    text.nfc()
        .filter(|c| !c.is_whitespace() && draws(*c))
        .collect()
}

/// The end of `shown` as Claude Code draws a long `text` it took in one paste:
/// what is before it.
fn before_paste<'a>(shown: &'a str, text: &str) -> Option<&'a str> {
    static PASTE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[Pastedtext#\d+(?:\+(\d+)lines?)?\]$").unwrap());
    let paste = PASTE.captures(shown)?;
    let more: usize = paste.get(1).map_or(Some(0), |n| n.as_str().parse().ok())?;
    let ends = |text: &str| text.matches('\n').count();
    let long = more >= 3 || text.encode_utf16().count() >= 800;
    (long && (more == ends(text) || more == ends(text.trim())))
        .then(|| &shown[..paste.get(0).unwrap().start()])
}

impl Draft {
    /// Reads the prompt: between the two rules at the bottom, its first line
    /// behind `❯`, or `!` for the shell, and the others under it. None when it
    /// isn't there, under a dialog say.
    pub(crate) fn read(screen: &vt100::Screen) -> Option<Draft> {
        static MORE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^─+ [↑↓] \d+ more ─").unwrap());
        let rows: Vec<Row> = (0..screen.size().0)
            .map(|row| Row::read(screen, row))
            .collect();
        let rule = |row: &usize| {
            let row = rows[*row].drawn.trim_end();
            row.starts_with("───") && row.ends_with('─')
        };
        let bottom = (0..rows.len()).rev().find(rule)?;
        let top = (0..bottom).rev().find(rule)?;
        let cut = MORE.is_match(&rows[top].drawn);
        let (mut text, mut cursor) = (String::new(), None);
        for (at, row) in rows[top + 1..bottom].iter().enumerate() {
            match row.drawn.chars().next()? {
                ' ' if cut || at > 0 => {}
                '❯' if at == 0 => {}
                '!' if at == 0 => text.push('!'),
                _ => return None,
            }
            cursor = row.cursor.map(|at| text.len() + at).or(cursor);
            text.push_str(&row.typed);
        }
        // With more under it, the cursor is somewhere above its end.
        let moved = MORE.is_match(&rows[bottom].drawn)
            || cursor.is_some_and(|at| !solid(&text[at..]).is_empty());
        Some(Draft {
            moved,
            text: solid(&text),
            cut,
        })
    }

    /// The Backspaces that erase it, when `texts`, one behind the other, are
    /// all of it. More than it takes, never fewer: on an empty prompt they do
    /// nothing.
    fn keys(&self, texts: &[String]) -> Option<usize> {
        // An emoji made of several is drawn over, and may show in part.
        static EMOJI: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"[\p{Emoji}\p{Emoji_Component}&&[^0-9#*]]").unwrap());
        let whole = |text: &str| text.to_string();
        let without = |text: &str| EMOJI.replace_all(text, "").into_owned();
        self.keys_as(texts, whole).or_else(|| {
            let any = texts.iter().any(|text| EMOJI.is_match(text));
            any.then(|| self.keys_as(texts, without)).flatten()
        })
    }

    /// [`Self::keys`], the characters compared as `read` has them.
    fn keys_as(&self, texts: &[String], read: impl Fn(&str) -> String) -> Option<usize> {
        let shown = read(&self.text);
        if self.moved || shown.is_empty() {
            return None;
        }
        let mut left = shown.as_str();
        let mut keys = 0;
        for text in texts.iter().rev() {
            let typed = read(&solid(text));
            if let Some(before) = before_paste(left, text) {
                left = before;
                keys += 2;
                continue;
            }
            left = match left.strip_suffix(typed.as_str()) {
                Some(before) => before,
                None if self.cut && typed.ends_with(left) => "",
                None => return None,
            };
            keys += 1 + backspaces(text);
        }
        left.is_empty().then_some(keys)
    }

    /// The Backspaces that erase `text`, just pasted at its end.
    pub(crate) fn keys_behind(&self, text: &str) -> usize {
        match before_paste(&self.text, text) {
            Some(_) => 1,
            None => backspaces(text),
        }
    }
}

/// The Backspaces that erase `text` where it is written out: one for each
/// character, eight for a tab (which may be drawn as spaces).
pub(crate) fn backspaces(text: &str) -> usize {
    text.chars().map(|c| if c == '\t' { 8 } else { 1 }).sum()
}

/// A row of the terminal.
struct Row {
    drawn: String,
    /// What was typed of it, behind the prompt's mark. What Claude Code shows
    /// in grey where nothing was is blank: "Press up to edit queued messages",
    /// whose first letter is under the cursor, or the arguments a command takes.
    typed: String,
    /// Where the cursor is in `typed`: Claude Code draws its own.
    cursor: Option<usize>,
}

impl Row {
    fn read(screen: &vt100::Screen, row: u16) -> Row {
        let grey = |cell: &vt100::Cell| {
            let color = match cell.fgcolor() {
                vt100::Color::Idx(n) => n == 8 || n >= 232,
                vt100::Color::Rgb(r, g, b) => r == g && g == b && (64..=208).contains(&r),
                vt100::Color::Default => false,
            };
            cell.has_contents() && (cell.dim() || color)
        };
        let cells: Vec<&vt100::Cell> = (0..screen.size().1)
            .filter_map(|column| screen.cell(row, column))
            .filter(|cell| !cell.is_wide_continuation())
            .collect();
        let contents = |cell: &vt100::Cell| match cell.contents() {
            "" => " ".to_string(),
            contents => contents.to_string(),
        };
        let (mut typed, mut cursor) = (String::new(), None);
        for (at, cell) in cells.iter().enumerate().skip(1) {
            if cell.inverse() {
                cursor = Some(typed.len());
            }
            let next = cells.get(at + 1);
            let hint = grey(cell) || cell.inverse() && next.is_some_and(|next| grey(next));
            typed.push_str(&if hint { " ".into() } else { contents(cell) });
        }
        Row {
            drawn: cells.iter().map(|cell| contents(cell)).collect(),
            typed,
            cursor,
        }
    }
}

impl Pane {
    /// What stands in the prompt; None while it isn't drawn.
    pub(crate) fn draft(&self) -> Option<Draft> {
        self.with_screen(Draft::read).flatten()
    }

    /// The Backspaces that erase `texts`, typed here, where they are all that
    /// stands in the prompt.
    pub(crate) fn keys(&self, texts: &[String]) -> Option<usize> {
        self.draft()?.keys(texts)
    }
}

impl Worker {
    /// Erases what Claude Code put back in the prompt of `pane`, when it is
    /// all that stands there. True when it was. `stopped`: only after a Stop in
    /// the Chat. Whoever pressed Escape in the terminal wants it there, until
    /// the Chat sends another.
    pub(crate) async fn take_back(self: &Arc<Self>, id: &str, pane: &Pane, stopped: bool) -> bool {
        let back = |s: &Sess| {
            let typed = s.typed.as_ref();
            let due = typed.filter(|typed| typed.stopped.is_some() || !stopped)?;
            pane.keys(&due.texts)
        };
        if self.with(id, |s| back(s)).flatten().is_none() {
            return false;
        }
        // Kept after all: what stands there only reads like it.
        sleep_ms(LINE_MS).await;
        self.catch_up(id).await;
        let erased = pane.erase(|| {
            let keys = self.with(id, |s| back(s).inspect(|_| s.typed = None));
            keys.flatten()
        });
        if !matches!(erased, Ok(true)) {
            return false;
        }
        tracing::info!(session = %id, "erased a stopped message that Claude Code put back in its prompt");
        self.save_state();
        true
    }

    /// Makes the prompt of `pane` ready for the next message, once no held
    /// message's dialog is over it: what Claude Code put back goes, also when
    /// the Stop was a moment ago and it is not there yet. `given_up`: the next
    /// message is not typed after all.
    pub(crate) async fn clear_prompt(
        self: &Arc<Self>,
        id: &str,
        pane: &Pane,
        given_up: impl Fn() -> bool,
    ) {
        if !matches!(pane.held_message_gone(&given_up).await, Ok(true)) {
            return;
        }
        while !self.take_back(id, pane, false).await {
            let settles = self.with(id, |s| {
                let stopped = s.typed.as_ref().and_then(|typed| typed.stopped);
                stopped.is_some_and(|at| now_ms().saturating_sub(at) < BACK_MS)
            });
            if settles != Some(true) || given_up() {
                return;
            }
            sleep_ms(100).await;
            self.catch_up(id).await;
        }
    }

    /// At the start, before the transcript is skipped to its end: what it says
    /// of the message typed last, from while the worker was away.
    pub(crate) fn typed_while_away(&self, id: &str, end: u64) {
        let waits = self.with(id, |s| {
            (s.typed.is_some() || !s.steers.is_empty()).then_some(s.offset)
        });
        let Some(offset) = waits.flatten().filter(|offset| end > *offset) else {
            return;
        };
        let Some(file) = self.jsonl_path(id) else {
            return;
        };
        let Ok(lines) = crate::cli::mirror::read_at(&file, offset, end - offset) else {
            return;
        };
        self.with(id, |s| {
            for line in String::from_utf8_lossy(&lines).lines() {
                if let Ok(entry) = serde_json::from_str(line) {
                    follow(s, &entry);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests;
