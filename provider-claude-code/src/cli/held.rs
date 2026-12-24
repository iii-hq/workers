//! A message another Claude Code session sent, which Claude Code holds until
//! the person reviews it (held-messages §0, §1): what its terminal shows,
//! read by the dialog's own geometry; what its transcript says became of it;
//! and the card the Chat shows for it. Nothing here touches the terminal.
//!
//! The text, the name and the folder in it are another session's: they are
//! shown, compared, and never typed, run, logged or used as a path.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;
use unicode_width::UnicodeWidthChar;

use crate::cli::labels::sanitize;
use crate::cli::pane;

/// Question ids of held message cards.
pub const MSG_PREFIX: &str = "cc_msg_";
/// The header of the card's one question: an answer by message starts with it.
pub const HEADER: &str = "Message";
/// The dialog's first line.
const TITLE: &str = "Held message from another session";
/// What Claude Code cuts each line of its preview at, in UTF-16 units.
const PREVIEW_COLUMNS: usize = 72;
/// The most of the message in the question itself, for an app that does not
/// know `held_message`.
const QUESTION_CHARS: usize = 1_000;
/// The most of a sender's name.
const NAME_CHARS: usize = 80;
/// The most `held_message` may take, as compact JSON: the harness's
/// `MAX_CARD_OBJECT_BYTES`.
const OBJECT_BYTES: usize = 16 * 1024;

/// What the terminal shows of a held message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dialog {
    /// Where the message came from (`uds:/run/user/1000/cc-socks/1.sock`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The sender's process, which Claude Code verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// The name the sender says it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed: Option<String>,
    /// Why it is held, in Claude Code's words.
    #[serde(default)]
    pub why: String,
    /// The message's lines as drawn: whole when `totals` is None, else each
    /// cut, and without the characters Claude Code does not draw.
    pub lines: Vec<String>,
    /// The message's lines and characters, when not all of it is drawn as
    /// it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub totals: Option<Totals>,
    /// Its two options, as [`pane::selected_option`] reads them.
    pub deliver: String,
    pub decline: String,
}

/// The option rows Claude Code draws: "Deliver this message to Claude", and
/// "Deny — drop it and tell the sender it was declined".
static DELIVER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^deliver\b").unwrap());
static DECLINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(deny|decline)\b").unwrap());

/// The columns of a row's run of `╌`, the rule above and under the message:
/// where it starts and how long it is. Claude Code draws none in a message.
fn rule(row: &str) -> Option<(usize, usize)> {
    let mut start = None;
    let mut length = 0;
    for (column, c) in columns(row) {
        if c == '╌' {
            start.get_or_insert(column);
            length += 1;
        } else if length >= 20 {
            break;
        } else {
            (start, length) = (None, 0);
        }
    }
    start.filter(|_| length >= 20).map(|at| (at, length))
}

/// The characters of `row` with the terminal column each is drawn in.
fn columns(row: &str) -> impl Iterator<Item = (usize, char)> {
    let mut column = 0;
    row.chars().map(move |c| {
        let width = c.width().unwrap_or(0);
        // A mark is drawn on the character before it.
        let at = if width == 0 {
            column.max(1) - 1
        } else {
            column
        };
        column += width;
        (at, c)
    })
}

/// The part of `row` within the columns `from..to`, without what a pane at
/// its side draws.
fn crop(row: &str, from: usize, to: usize) -> String {
    columns(row)
        .filter(|(column, _)| (from..to).contains(column))
        .map(|(_, c)| c)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// The held message `screen` shows, and where its selection is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub dialog: Dialog,
    /// Its options, as drawn, and the one selected.
    options: Vec<String>,
    selected: usize,
}

impl Look {
    /// The way from the selected option to `option` (one of the dialog's
    /// own two): 0 on it, down when more.
    pub fn way_to(&self, option: &str) -> Option<isize> {
        let at = self.options.iter().position(|o| o == option)?;
        Some(at as isize - self.selected as isize)
    }

    /// A step to the option beside the selected one, none past an end.
    pub fn aside(&self) -> isize {
        if self.selected + 1 < self.options.len() {
            1
        } else {
            -1
        }
    }
}

/// The held message `screen` shows at its bottom, when all of the dialog can
/// be read: its frame, its two rules and its two options, within the columns
/// the rules span. None for any other dialog, and for one cut or wrapped so
/// that a line of the message could be taken for another.
pub fn read(screen: &str) -> Option<Dialog> {
    look(screen).map(|look| look.dialog)
}

/// [`read`], with its selection.
pub fn look(screen: &str) -> Option<Look> {
    let top = top(screen)?;
    let rows: Vec<&str> = screen.split('\n').map(str::trim_end).collect();
    let (under, span) = (top..rows.len())
        .rev()
        .find_map(|i| rule(rows[i]).map(|span| (i, span)))?;
    let over = (top..under).rev().find(|i| rule(rows[*i]) == Some(span))?;
    let rows: Vec<String> = rows
        .iter()
        .map(|row| crop(row, span.0, span.0 + span.1))
        .collect();
    let mut head = rows[top + 1..over].iter().map(|r| r.trim());
    if head.find(|r| !r.is_empty())? != TITLE {
        return None;
    }
    let (from, pid, claimed, why) = header(&paragraphs(head));
    let (lines, totals) = message(&rows[over + 1..under])?;
    // Below the message: nothing in it is taken for an option.
    let mut asks = rows[top].clone();
    for row in &rows[under + 1..] {
        asks.push('\n');
        asks.push_str(row);
    }
    let options: Vec<String> = pane::select(&asks)?
        .options
        .into_iter()
        .map(|o| o.drawn)
        .collect();
    let named = |name: &Regex| {
        let mut found = options.iter().filter(|o| name.is_match(o));
        let first = found.next()?.clone();
        found.next().is_none().then_some(first)
    };
    let dialog = Dialog {
        from,
        pid,
        claimed,
        why,
        lines,
        totals,
        deliver: named(&DELIVER)?,
        decline: named(&DECLINE)?,
    };
    let selected = pane::selected_option(&pane::open_dialog(&asks)?)?;
    let selected = options.iter().position(|o| *o == selected)?;
    Some(Look {
        dialog,
        options,
        selected,
    })
}

/// Whether the dialog at the bottom of `screen` is about a held message,
/// whatever else of it can be read. Any Enter would answer it, and an Escape
/// declines the message.
pub fn shows(screen: &str) -> bool {
    top(screen).is_some()
}

/// The row of the frame over the held message at the bottom of `screen`:
/// the title is right under it, and a dialog's footer is among the last
/// rows. Another dialog's frame below it is what the terminal shows.
fn top(screen: &str) -> Option<usize> {
    let rows: Vec<(usize, &str)> = screen
        .split('\n')
        .enumerate()
        .map(|(i, row)| (i, row.trim_end()))
        .filter(|(_, row)| !row.trim().is_empty())
        .collect();
    let footer = (rows.len().saturating_sub(3)..rows.len())
        .rev()
        .find(|i| pane::ends_dialog(rows[*i].1))?;
    // A pane at its side draws on the same rows.
    let titled = |row: &str| {
        row.split("  ")
            .flat_map(|part| part.split('│'))
            .any(|part| part.trim() == TITLE)
    };
    let title = (1..footer)
        .rev()
        .find(|i| titled(rows[*i].1) && rows[*i - 1].1.contains(&*FRAME))?;
    rows[title + 1..footer]
        .iter()
        .all(|(_, row)| !row.starts_with(&*FRAME))
        .then_some(rows[title - 1].0)
}

/// The least of a dialog's frame, which Claude Code never draws in a
/// message.
static FRAME: LazyLock<String> = LazyLock::new(|| "─".repeat(20));

/// Rows as paragraphs: the ones with no blank row between, on one line.
fn paragraphs<'a>(rows: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for row in rows {
        if row.is_empty() {
            open = false;
        } else if open && let Some(last) = out.last_mut() {
            last.push(' ');
            last.push_str(row);
        } else {
            out.push(row.to_string());
            open = true;
        }
    }
    out
}

/// Who sent it (address, process, claimed name) and why it is held.
fn header(said: &[String]) -> (Option<String>, Option<u32>, Option<String>, String) {
    static FROM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^Another Claude session sent a message: from (\S+)(?: \[verified pid (\d+)\])?(?: \(peer claims name: (.*)\))?$",
        )
        .unwrap()
    });
    let mut why = Vec::new();
    let (mut from, mut pid, mut claimed) = (None, None, None);
    for (i, said) in said.iter().enumerate() {
        if i == 0 && said.contains("sent a message") {
            if let Some(found) = FROM.captures(said) {
                from = found.get(1).map(|m| m.as_str().to_string());
                pid = found.get(2).and_then(|m| m.as_str().parse().ok());
                claimed = found.get(3).map(|m| m.as_str().trim().to_string());
            }
        } else if !said.starts_with("Message body") {
            why.push(said.as_str());
        }
    }
    (
        from,
        pid,
        claimed.filter(|name: &String| !name.is_empty()),
        why.join(" "),
    )
}

/// How long a message is: its lines and its characters.
type Totals = (usize, usize);

/// The message's rows, between the rules: a short line alone, or every line
/// behind a `│`, the last row saying how long it is when not all of it shows
/// as it is.
fn message(rows: &[String]) -> Option<(Vec<String>, Option<Totals>)> {
    static TRAILER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^…\s?\[([\d.,]+) lines?, ([\d.,]+) chars? total\b(.*)$").unwrap()
    });
    let count = |text: &str| -> Option<usize> {
        text.chars()
            .filter(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .ok()
    };
    if !rows.first()?.starts_with(" │") {
        // One line, drawn from the second column.
        let [line] = rows else {
            return None;
        };
        let line = line.strip_prefix(' ').unwrap_or(line);
        return Some((vec![line.to_string()], None));
    }
    let mut lines: Vec<String> = rows
        .iter()
        .map(|row| {
            let line = row.strip_prefix(" │")?;
            Some(line.strip_prefix(' ').unwrap_or(line).to_string())
        })
        .collect::<Option<_>>()?;
    let trailer = lines.last().and_then(|last| {
        let found = TRAILER.captures(last)?;
        let known = &found[3] == TRAILER_END;
        Some(((count(&found[1])?, count(&found[2])?), known))
    });
    // The message may end in such a row itself, with words of its own in it:
    // those stay in what is shown.
    if trailer.is_some_and(|(_, known)| known) {
        lines.pop();
    }
    Some((lines, trailer.map(|(totals, _)| totals)))
}

/// How the row that says how long the message is ends (2.1.357).
const TRAILER_END: &str = " — full body will be delivered on approve]";

/// Claude Code's length of a text: UTF-16 units.
pub(crate) fn length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `line` as compared with a drawn one: each accent in its letter.
fn composed(line: &str) -> String {
    line.nfc().collect()
}

/// Whether Claude Code would draw `line`, a line of a message, as `drawn`:
/// its first [`PREVIEW_COLUMNS`] units, in order, where only what is neither
/// a letter nor a digit may be missing (a quote, a bracket, a dash, what
/// draws nothing, a terminal's own sequence), and the spaces are not
/// compared: one stands for each run of what draws nothing.
fn drawn_from(line: &str, drawn: &str) -> bool {
    static SEQUENCE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]").unwrap());
    let mut units = 0;
    let start: String = line
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= PREVIEW_COLUMNS
        })
        .collect();
    let start = composed(&SEQUENCE.replace_all(&start, ""));
    // Some that draw nothing count as letters (U+3164).
    let mut original = start
        .chars()
        .filter(|c| !c.is_whitespace() && pane::draws(*c));
    // A surrogate pair cut in two ends in a replacement character.
    let drawn = composed(drawn);
    let drawn = drawn.trim_end_matches('\u{fffd}');
    for c in drawn.chars().filter(|c| !c.is_whitespace()) {
        loop {
            match original.next() {
                Some(o) if o == c => break,
                Some(o) if !o.is_alphanumeric() => {}
                _ => return false,
            }
        }
    }
    original.all(|o| !o.is_alphanumeric())
}

impl Dialog {
    /// The message as drawn.
    fn text(&self) -> String {
        self.lines.join("\n")
    }

    /// The message's lines and characters, as Claude Code counts them.
    pub fn size(&self) -> Totals {
        self.totals
            .unwrap_or_else(|| (self.lines.len(), length(&self.text())))
    }

    /// Whether `text` is the message: as long, in as many lines, and each
    /// drawn line its start. Drawn as it is, the whole of it: Claude Code
    /// says how long a message is whenever it leaves anything of it out, a
    /// character that draws nothing too (2.1.357).
    pub fn is(&self, text: &str) -> bool {
        match self.totals {
            Some((lines, chars)) => {
                length(text) == chars
                    && text.split('\n').count() == lines
                    && self.lines.len() <= lines
                    && text
                        .split('\n')
                        .zip(&self.lines)
                        .all(|(line, drawn)| drawn_from(line, drawn))
            }
            None => {
                // The screen has no spaces at the end of a row.
                let ends = |text: &str| -> Vec<String> {
                    text.split('\n')
                        .map(|line| composed(line.trim_end()))
                        .collect()
                };
                ends(text) == ends(&self.text())
            }
        }
    }

    /// Whether `text` may be the message: [`Self::is`], or, drawn as it is,
    /// a text the dialog left something out of and did not say so.
    pub fn may_be(&self, text: &str) -> bool {
        self.is(text)
            || self.totals.is_none()
                && text.split('\n').count() == self.lines.len()
                && text
                    .split('\n')
                    .zip(&self.lines)
                    .all(|(line, drawn)| length(line) <= PREVIEW_COLUMNS && drawn_from(line, drawn))
    }

    /// The message as the dialog shows it, a `…` after each line it cut: one
    /// about as long as the preview, of a message longer than what is drawn.
    fn shown(&self) -> String {
        let (lines, chars) = self.size();
        let more = lines > self.lines.len() || chars > length(&self.text());
        self.lines
            .iter()
            .map(|line| {
                if more && self.totals.is_some() && length(line) + 4 >= PREVIEW_COLUMNS {
                    format!("{line}…")
                } else {
                    line.clone()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Why it is held, as the card says it (`reason`, `reason_text`).
    fn reason(&self) -> (&'static str, &'static str) {
        let why = self.why.to_lowercase();
        if why.contains("crosssessioninbound") || why.contains("settings") {
            (
                "held_by_settings",
                "Claude Code's settings hold messages from other conversations. Claude reads it only if you deliver it.",
            )
        } else if why.contains("permission mode class") {
            (
                "modes_differ",
                "It wasn't delivered by itself because the two conversations have different permission modes. Claude reads it only if you deliver it.",
            )
        } else {
            (
                "unknown",
                "It wasn't delivered by itself. Claude reads it only if you deliver it.",
            )
        }
    }
}

/// Who sent a message, as a card and the delivered message name them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sender {
    pub name: String,
    /// The iii conversation it is, if one.
    pub session_id: Option<String>,
    pub folder: Option<String>,
    pub folder_name: Option<String>,
    /// `this_computer`: its session was found here; else `unknown`.
    #[serde(rename = "where")]
    pub place: String,
}

pub const THIS_COMPUTER: &str = "this_computer";
pub const UNKNOWN: &str = "unknown";

impl Sender {
    /// A sender nothing is known of but the name it says it has.
    pub fn unknown(claimed: Option<&str>) -> Self {
        Self {
            name: name(claimed),
            session_id: None,
            folder: None,
            folder_name: None,
            place: UNKNOWN.into(),
        }
    }

    /// A session of this computer that works in `folder`.
    pub fn here(called: Option<&str>, session_id: Option<String>, folder: &str) -> Self {
        let folder = sanitize(folder, false);
        let folder_name = folder
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .filter(|last| !last.is_empty())
            .map(str::to_string);
        Self {
            name: name(called),
            session_id,
            folder: Some(folder).filter(|f| !f.is_empty()),
            folder_name,
            place: THIS_COMPUTER.into(),
        }
    }

    pub fn is_here(&self) -> bool {
        self.place == THIS_COMPUTER
    }

    pub fn json(&self) -> Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

/// A sender's name in one line, without what draws nothing.
fn name(called: Option<&str>) -> String {
    let clean: String = called
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect();
    let clean = sanitize(&clean, false);
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        "Another conversation".into()
    } else {
        crate::cli::js::clip(&clean, NAME_CHARS)
    }
}

/// What the person may choose on the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    Deliver,
    AlwaysHere,
    AlwaysEverywhere,
    Decline,
}

impl Choice {
    const ALL: [Self; 4] = [
        Self::Deliver,
        Self::AlwaysHere,
        Self::AlwaysEverywhere,
        Self::Decline,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Deliver => "Deliver",
            Self::AlwaysHere => "Always deliver in this conversation",
            Self::AlwaysEverywhere => "Always deliver in every conversation",
            Self::Decline => "Decline",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Deliver => "Claude reads this message",
            Self::AlwaysHere => "Messages sent from this computer",
            Self::AlwaysEverywhere => "From any sender, now and in new conversations",
            Self::Decline => "Claude never sees it. The sender is told",
        }
    }

    fn json(self) -> Value {
        let (id, kind, scope) = match self {
            Self::Deliver => ("deliver", "deliver", None),
            Self::AlwaysHere => ("deliver_session", "deliver_always", Some("session")),
            Self::AlwaysEverywhere => ("deliver_user", "deliver_always", Some("user")),
            Self::Decline => ("decline", "decline", None),
        };
        let mut out = json!({ "id": id, "label": self.label(), "kind": kind });
        if let Some(scope) = scope {
            out["scope"] = json!(scope);
        }
        out
    }

    /// How the relay says it went.
    pub fn outcome(self) -> &'static str {
        match self {
            Self::Decline => DECLINED,
            _ => DELIVERED,
        }
    }

    /// The choice of the card `request` whose label is `label`, exactly.
    pub fn of(request: &Value, label: &str) -> Option<Self> {
        let offered = request["questions"][0]["options"]
            .as_array()?
            .iter()
            .any(|o| o["label"] == label);
        Self::ALL
            .into_iter()
            .find(|choice| offered && choice.label() == label)
    }
}

pub const DELIVERED: &str = "delivered";
pub const DECLINED: &str = "declined";
/// Let through, and dropped by Claude Code.
pub const DROPPED: &str = "dropped";

/// The card for the held message `dialog` from `sender` (held-messages §1).
/// `whole`: its whole text, checked against the dialog. `everywhere`: a
/// setting for every conversation would hold. `expires_ms`: when Claude Code
/// drops it.
pub fn card(
    dialog: &Dialog,
    sender: &Sender,
    whole: Option<&str>,
    everywhere: bool,
    asked_ms: u64,
    expires_ms: Option<u64>,
) -> Value {
    let whole = whole.map(str::to_string).or_else(|| {
        // Drawn as it is: the dialog has all of it.
        dialog.totals.is_none().then(|| dialog.text())
    });
    let complete = whole.is_some();
    let (body, hidden) = pane::marked(&whole.unwrap_or_else(|| dialog.shown()));
    let choices: Vec<Choice> = Choice::ALL
        .into_iter()
        .filter(|choice| match choice {
            Choice::AlwaysHere => sender.is_here(),
            Choice::AlwaysEverywhere => everywhere,
            _ => true,
        })
        .collect();
    let (lines, chars) = dialog.size();
    let (reason, reason_text) = dialog.reason();
    let mut held = json!({
        "v": 1,
        "sender": sender.json(),
        "body": body,
        "complete": complete,
        "lines_total": lines,
        "chars_total": chars,
        "reason": reason,
        "reason_text": reason_text,
        "expires_ms": expires_ms,
        "choices": choices.iter().map(|c| c.json()).collect::<Vec<_>>(),
        "asked_ms": asked_ms,
    });
    if hidden > 0 {
        held["hidden_chars"] = json!(hidden);
    }
    fit(&mut held, &body);
    json!({
        "questions": [{
            "header": HEADER,
            "question": format!(
                "{} sent this conversation a message. Deliver it to Claude?\n\n{}",
                sender.name,
                start(&body, QUESTION_CHARS)
            ),
            "multi_select": false,
            "options": choices
                .iter()
                .map(|c| json!({ "label": c.label(), "description": c.description() }))
                .collect::<Vec<_>>(),
        }],
        "about": { "class": "security", "why": "A message from another conversation" },
        "on_expiry": "block",
        "held_message": held,
    })
}

/// The first `most` characters of `text`, a `…` for the rest.
fn start(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        None => text.to_string(),
        Some(_) => text.chars().take(most - 1).chain(['…']).collect(),
    }
}

/// Cuts `body` in `held` at a line until the object fits the harness's cap.
fn fit(held: &mut Value, body: &str) {
    let size = |held: &Value| serde_json::to_vec(held).map_or(usize::MAX, |b| b.len());
    if size(held) <= OBJECT_BYTES {
        return;
    }
    held["complete"] = json!(false);
    held["truncated"] = json!(true);
    // What the JSON of the rest takes, and a text's own (escapes included).
    held["body"] = json!("");
    let room = OBJECT_BYTES.saturating_sub(size(held));
    let mut taken = 0;
    let mut end = 0;
    let mut line_end = 0;
    for (at, c) in body.char_indices() {
        taken += serde_json::to_string(&c).map_or(12, |s| s.len() - 2);
        if taken > room {
            break;
        }
        end = at + c.len_utf8();
        if c == '\n' {
            line_end = at;
        }
    }
    // One line longer than all the room is cut in it.
    let end = if line_end > 0 { line_end } else { end };
    held["body"] = json!(&body[..end]);
}

/// The delivered message as the conversation shows it: one text block, the
/// name on a line of its own (held-messages §2).
pub fn notification(sender: &Sender, body: &str) -> String {
    format!("[notification] Message from {}\n\n{body}", sender.name)
}

/// What Claude Code's transcript says became of the messages it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Told {
    /// It holds one more, `waiting` in all.
    Held {
        from: String,
        /// The first line drawn, and how long the message is when not all of
        /// it is drawn.
        first: String,
        chars: Option<usize>,
        waiting: usize,
    },
    /// Claude gets `count` of them.
    Released { count: usize, by: Release },
    /// Nobody answered in time.
    Expired,
    /// The person let it through, and Claude Code dropped it all the same:
    /// it reads as the sender's last one, or its queue is full.
    Dropped,
}

/// Why Claude Code released a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Release {
    /// The person let it through, in its dialog.
    Person,
    /// `crossSessionInbound` accepts now.
    Setting,
    /// Anything else: the permission modes no longer differ.
    Other,
}

/// The transcript entry `entry` read as [`Told`], if it is about a held
/// message. Only Claude Code's own lines (`system`): a message that quotes
/// one says nothing.
pub fn told(entry: &Value) -> Option<Told> {
    static HELD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?s)^Held peer message — from (\S+).*?; preview: «(.*)»(?: …\[[\d.,]+ lines?, ([\d.,]+) chars? total\b[^\]]*\])? — not delivered to Claude \((\d+) held\)",
        )
        .unwrap()
    });
    static RELEASED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^Released (?:(\d+) held cross-session messages?|the held message from .*) to Claude's queue \((.*)")
            .unwrap()
    });
    static DROPPED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^That held message (was NOT delivered|wasn't delivered|was already released or dropped)\b").unwrap()
    });
    static EXPIRED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(a|\d+) held (cross-session )?messages? (was|were) dropped because nobody answered").unwrap()
    });
    if entry["type"] != "system" || entry["subtype"] != "informational" {
        return None;
    }
    let said = entry["content"].as_str()?;
    if let Some(found) = RELEASED.captures(said) {
        let by = match &found[2] {
            // Its dialog's "always deliver" too, chosen in the terminal.
            by if by.contains("you approved") || by.contains("always deliver is on") => {
                Release::Person
            }
            by if by.contains("crossSessionInbound") => Release::Setting,
            _ => Release::Other,
        };
        return Some(Told::Released {
            count: match found.get(1) {
                Some(count) => count.as_str().parse().ok()?,
                None => 1,
            },
            by,
        });
    }
    if EXPIRED.is_match(said) {
        return Some(Told::Expired);
    }
    if DROPPED.is_match(said) {
        return Some(Told::Dropped);
    }
    let found = HELD.captures(said)?;
    Some(Told::Held {
        from: found[1].to_string(),
        first: found[2].to_string(),
        chars: found.get(3).and_then(|n| {
            let digits: String = n.as_str().chars().filter(char::is_ascii_digit).collect();
            digits.parse().ok()
        }),
        waiting: found[4].parse().ok()?,
    })
}

#[cfg(test)]
pub(crate) mod tests;
