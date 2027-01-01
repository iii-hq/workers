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
//! `[Pasted text #2 +5 lines]`, with the number after the last one's. A `/name`
//! whose arguments were a paste of their own, and a `!` command, are back
//! written out; one taller than the prompt shows its end.
//!
//! So what goes is decided by what the prompt shows: only the Chat's message,
//! whole and nothing else. The person's words, also beside it, stay. Where the
//! prompt doesn't show enough to tell, it goes only right after a Stop in the
//! Chat, before anybody could change it.

use std::ops::Range;
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

use crate::cli::chat::user_text;
use crate::cli::pane::{Pane, arguments_at, draws};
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
    /// Another for each time it is typed, also of the same text.
    pub id: String,
    /// One, or the messages sent into a turn that Claude Code ran after it.
    pub texts: Vec<String>,
    /// The transcript has it: what is written next there is about it.
    #[serde(default)]
    pub read: bool,
    /// When a Stop in the Chat pressed Escape for it.
    #[serde(default)]
    pub stopped: Option<u64>,
    /// The entry of the person's message, when it is a turn's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
}

impl Typed {
    pub fn new(text: &str) -> Self {
        Typed {
            id: uuid::Uuid::new_v4().to_string(),
            texts: vec![text.to_string()],
            read: false,
            stopped: None,
            entry: None,
        }
    }

    /// A Stop in the Chat was a moment ago: it may not be back yet, and nobody
    /// had the time to change it.
    fn just_stopped(&self) -> bool {
        self.stopped
            .is_some_and(|at| now_ms().saturating_sub(at) < BACK_MS)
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
        kept(s);
    }
}

/// The message typed last stays in the conversation, and so does what it
/// brought.
fn kept(s: &mut Sess) {
    s.typed = None;
    crate::cli::earlier::arrived(s);
}

fn follow_prompt(s: &mut Sess, entry: &Value, read: bool) {
    let text = user_text(&entry["message"]["content"]);
    let text = text.trim();
    if text.is_empty() || text.starts_with("<bash-std") {
        return;
    }
    if text.starts_with("[Request interrupted by user") || text.starts_with("<local-command-std") {
        if read {
            kept(s);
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
    let sent = crate::cli::steer::sent_into_the_turn(&s.steers, text);
    // The same words again are the next message, once the first was read.
    let next = read && sent.is_some();
    let ours = s.typed.as_ref().filter(|_| !next).is_some_and(|typed| {
        if text.starts_with("<bash-input>") {
            return typed
                .command()
                .is_some_and(|command| crate::cli::shell::ran(text, command));
        }
        if text.starts_with("<command-") {
            return !read && typed.texts[0].trim_start().starts_with('/');
        }
        // Its words may be others there: a picture's path is `[Image #1]`.
        let brings = crate::cli::earlier::brings;
        crate::cli::steer::says(text, &typed.texts.join("\n"))
            || brings(text) && typed.texts.iter().any(|text| brings(text))
    });
    if ours {
        if let Some(typed) = &mut s.typed {
            typed.read = true;
        }
    } else if let Some(sent) = sent {
        // Several run one after the other, with nothing between them.
        let mut texts = s.typed.take().filter(|_| read).map_or(vec![], |t| t.texts);
        texts.extend(sent);
        s.typed = Some(Typed {
            texts,
            read: true,
            ..Typed::new("")
        });
        // Whether the first of them is still there, nothing says: rather twice
        // what came before than never.
        crate::cli::earlier::not_sent(s);
    } else if read || s.typed.as_ref().is_some_and(|t| t.stopped.is_some()) {
        // The person's: they sent what stood in the prompt, or wrote over it.
        // Before the message was read, a prompt that waited is ahead of it.
        s.typed = None;
        crate::cli::earlier::not_sent(s);
    }
}

/// A Stop in the Chat pressed Escape: what was typed last may be back.
pub(crate) fn stopped(s: &mut Sess) {
    if let Some(typed) = &mut s.typed {
        typed.stopped = Some(now_ms());
    }
}

/// Claude Code took `typed` out of the conversation after a Stop in the Chat, and
/// it is erased: Claude doesn't have it. Going on hands it over again, and the
/// next message of the person's goes alone. A `!` command ran, if not to its end.
fn give_back(s: &mut Sess, typed: Typed) {
    if typed.stopped.is_none() {
        return;
    }
    if let Some(turn) = s.turn.as_mut().filter(|turn| turn.stopping) {
        turn.taken_back = true;
    }
    if typed.texts[0].starts_with('!') {
        return;
    }
    // Handed over again, it is no message Claude Code has.
    s.typed_entry
        .take_if(|entry| typed.entry.as_ref() == Some(entry));
    match &mut s.turn {
        // Its end says so (`undelivered`), and the harness has it, files too.
        Some(turn) if turn.entry.is_some() && turn.entry == typed.entry && !turn.borrowed => {
            turn.untyped = true;
        }
        // Another message is on its way.
        Some(turn) if turn.untyped => {}
        // The harness has no message for it to hand over: sent into a turn, one
        // that waited behind a card, or its turn is over. A retry types it.
        _ => s.put_aside = Some(typed.texts.join("\n")),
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

/// `text`, typed, as the terminal here shows it: an emoji made of several
/// (👩‍🚀, 👍🏽) takes the room of one in Claude Code, which draws over the others.
fn drawn(text: &str) -> String {
    static OVER: LazyLock<Regex> = LazyLock::new(|| {
        let joined = r"\u{200d}\p{Extended_Pictographic}\p{Emoji_Modifier}?";
        let tone = r"(\p{Emoji_Modifier_Base})\p{Emoji_Modifier}";
        Regex::new(&format!("{joined}|{tone}")).unwrap()
    });
    solid(&OVER.replace_all(text, "$1"))
}

/// The end of `shown` as Claude Code draws a long `text` it took in one paste:
/// what is before it, and the number Claude Code gave the paste.
fn before_paste<'a>(shown: &'a str, text: &str) -> Option<(&'a str, u32)> {
    static PASTE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[Pastedtext#(\d+)(?:\+(\d+)lines?)?\]$").unwrap());
    let paste = PASTE.captures(shown)?;
    let more: usize = paste.get(2).map_or(Some(0), |n| n.as_str().parse().ok())?;
    let ends = |text: &str| text.matches('\n').count();
    // A new line right behind a command's name is not in this paste.
    let last = &text[name_before(text).len()..];
    if !long(text) || ![text, text.trim(), last].map(ends).contains(&more) {
        return None;
    }
    let before = &shown[..paste.get(0)?.start()];
    Some((before, paste[1].parse().ok()?))
}

/// What of `text` was typed in a paste of its own before the last one: a
/// command's `/name ` ([`Pane::paste_command_and_enter`]).
fn name_before(text: &str) -> &str {
    &text[..arguments_at(text).unwrap_or(0)]
}

/// Whether Claude Code draws `text`, one paste, as `[Pasted text …]`.
pub(crate) fn long(text: &str) -> bool {
    text.matches('\n').count() >= 3 || text.encode_utf16().count() >= 800
}

/// The Chat's messages where they are all that stands in the prompt.
#[derive(Debug, PartialEq)]
pub(crate) struct Found {
    /// The Backspaces that erase them. More than it takes, never fewer: on an
    /// empty prompt they do nothing.
    pub(crate) keys: usize,
    /// The prompt shows that they are the Chat's. Else it doesn't show all of
    /// them, or a paste whose number says nothing here.
    pub(crate) sure: bool,
}

/// The prompt's rule where there is more of it than it shows.
static MORE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^─+ [↑↓] \d+ more ─").unwrap());

/// Where the prompt is in the `rows` of a screen: between the two rules at the
/// bottom, its first line behind `❯`, or `!` for the shell, and the others
/// under it. None when it isn't there, under a dialog say.
pub(crate) fn prompt_rows(rows: &[&str]) -> Option<Range<usize>> {
    let rule = |row: &usize| {
        let row = rows[*row].trim_end();
        row.starts_with("───") && row.ends_with('─')
    };
    let bottom = (0..rows.len()).rev().find(rule)?;
    let top = (0..bottom).rev().find(rule)?;
    let cut = MORE.is_match(rows[top]);
    let typed = |at: usize| match rows[at].chars().next() {
        None | Some(' ') => cut || at > top + 1,
        Some('❯' | '!') => at == top + 1,
        _ => false,
    };
    (top + 1..bottom).all(typed).then_some(top + 1..bottom)
}

impl Draft {
    /// Reads the prompt, where [`prompt_rows`] finds it.
    pub(crate) fn read(screen: &vt100::Screen) -> Option<Draft> {
        let rows: Vec<Row> = (0..screen.size().0)
            .map(|row| Row::read(screen, row))
            .collect();
        let drawn: Vec<&str> = rows.iter().map(|row| row.drawn.as_str()).collect();
        let prompt = prompt_rows(&drawn)?;
        let cut = MORE.is_match(drawn[prompt.start - 1]);
        let (mut text, mut cursor) = (String::new(), None);
        for row in &rows[prompt.clone()] {
            if row.drawn.starts_with('!') {
                text.push('!');
            }
            cursor = row.cursor.map(|at| text.len() + at).or(cursor);
            text.push_str(&row.typed);
        }
        // With more under it, the cursor is somewhere above its end.
        let moved = MORE.is_match(drawn[prompt.end])
            || cursor.is_some_and(|at| !solid(&text[at..]).is_empty());
        Some(Draft {
            moved,
            text: solid(&text),
            cut,
        })
    }

    /// `texts`, one behind the other, when they are all of it. `pasted`: the
    /// number of the last long one as it was typed, and the numbers go on from
    /// there when it is back; another is a paste of the person's.
    fn find(&self, texts: &[String], pasted: Option<u32>) -> Option<Found> {
        if self.moved || self.text.is_empty() {
            return None;
        }
        let mut left = self.text.as_str();
        let (mut keys, mut sure) = (0, true);
        let mut pastes = texts.iter().filter(|text| long(text)).count() as u32;
        for text in texts.iter().rev() {
            if let Some((before, number)) = before_paste(left, text) {
                if pasted.is_some_and(|last| number != last + pastes) {
                    return None;
                }
                sure &= pasted.is_some();
                pastes -= 1;
                keys += 2;
                let name = name_before(text);
                left = match before.strip_suffix(drawn(name).as_str()) {
                    Some(before) => {
                        keys += backspaces(name);
                        before
                    }
                    None => before,
                };
                continue;
            }
            let typed = drawn(text);
            left = match left.strip_suffix(typed.as_str()) {
                Some(before) => before,
                None if self.cut && typed.ends_with(left) => "",
                None => return None,
            };
            keys += 1 + backspaces(text);
        }
        sure &= !self.cut;
        left.is_empty().then_some(Found { keys, sure })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Whether words stand there that are not what it `shown` with `text` in
    /// it. Where it was not seen then: that don't end in `text`.
    pub(crate) fn is_others(&self, text: &str, shown: Option<&Draft>) -> bool {
        let ours = match shown {
            Some(shown) => self.text == shown.text,
            None => self.ends_in(text),
        };
        !self.is_empty() && !ours && !(self.cut && drawn(text).ends_with(&self.text))
    }

    /// Whether `text` is at its end, as its paste or written out.
    pub(crate) fn ends_in(&self, text: &str) -> bool {
        self.number_of(text).is_some() || self.text.ends_with(&drawn(text))
    }

    /// The Backspaces that erase `text`, just pasted at its end: one for a
    /// paste drawn as one, and those for the command's name before it.
    pub(crate) fn keys_behind(&self, text: &str) -> usize {
        let name = name_before(text);
        match before_paste(&self.text, text) {
            Some((before, _)) if before.ends_with(drawn(name).as_str()) => 1 + backspaces(name),
            Some(_) => 1,
            None => backspaces(text),
        }
    }

    /// The number Claude Code gave `text`, just pasted at its end.
    pub(crate) fn number_of(&self, text: &str) -> Option<u32> {
        before_paste(&self.text, text).map(|(_, number)| number)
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

    /// `texts`, typed here, where they are all that stands in the prompt
    /// ([`Draft::find`]).
    pub(crate) fn find(&self, texts: &[String], pasted: Option<u32>) -> Option<Found> {
        self.draft()?.find(texts, pasted)
    }
}

/// For a Claude Code that just started, its transcript read: what was stopped in
/// the one before, which did not keep it, is not in its prompt either.
pub(crate) fn gone(s: &mut Sess, pane: &Pane) {
    if pane.draft().is_some_and(|draft| draft.text.is_empty())
        && let Some(typed) = s.typed.take_if(|typed| typed.stopped.is_some())
    {
        crate::cli::earlier::not_sent(s);
        give_back(s, typed);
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
            let found = pane.find(&due.texts, s.pasted)?;
            (found.sure || due.just_stopped()).then(|| (due.id.clone(), found.keys))
        };
        let Some((message, _)) = self.with(id, |s| back(s)).flatten() else {
            return false;
        };
        // Kept after all: what stands there only reads like it.
        sleep_ms(LINE_MS).await;
        self.catch_up(id).await;
        let mut taken = None;
        let erased = pane.erase(|| {
            self.with(id, |s| {
                let (_, keys) = back(s).filter(|(now, _)| *now == message)?;
                taken = s.typed.take();
                Some(keys)
            })
            .flatten()
        });
        if !matches!(erased, Ok(true)) {
            // The terminal closed: it is still there in the next one.
            self.with(id, |s| s.typed = s.typed.take().or(taken));
            return false;
        }
        self.with(id, |s| {
            crate::cli::earlier::not_sent(s);
            if let Some(typed) = taken {
                give_back(s, typed);
            }
        });
        tracing::info!(session = %id, "erased a stopped message that Claude Code put back in its prompt");
        self.save_state();
        true
    }

    /// Makes the prompt of `pane` ready for the next message, once no dialog
    /// has the keys: what Claude Code put back goes, also when the Stop was a
    /// moment ago and it is not there yet. `given_up`: the next message is not
    /// typed after all. False when it is not typed behind the person's words
    /// there ([`Pane::keeps_words`]); `waited`: for a dialog, before this.
    pub(crate) async fn clear_prompt(
        self: &Arc<Self>,
        id: &str,
        pane: &Pane,
        waited: bool,
        given_up: impl Fn() -> bool,
    ) -> bool {
        let Ok(Some(waited)) = pane.dialog_gone(waited, &given_up, |_| true).await else {
            return true;
        };
        while !self.take_back(id, pane, false).await {
            let settles = self.with(id, |s| s.typed.as_ref().is_some_and(Typed::just_stopped));
            if settles != Some(true) || given_up() {
                return !pane.keeps_words(waited).unwrap_or(false);
            }
            sleep_ms(100).await;
            self.catch_up(id).await;
        }
        true
    }
}

#[cfg(test)]
mod tests;
