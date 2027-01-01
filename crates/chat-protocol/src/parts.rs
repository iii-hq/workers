//! What a message carries besides its words: a question, things of other workers, what somebody said aloud.
//!
//! Whoever sends such a part writes what it says into the text as well, at its end ([`ending`]). So search, an agent and a
//! message that is passed on have it as words, like any other. Whoever draws the part cuts exactly that ending off again
//! ([`said`]).

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::entry::{FileRef, MAX_PREVIEW_TEXT, MAX_TEXT, MAX_TITLE, Text, hides, is_line, is_link};
use crate::{ChatError, Res};

pub const MAX_QUESTION: usize = 300;
pub const MAX_OPTIONS: usize = 5;
pub const MAX_OPTION: usize = 60;
/// The highest number in an answer.
pub const MAX_NUMBER: u32 = 999;
pub const MAX_THINGS: usize = 5;
pub const MAX_KIND: usize = 40;
pub const MAX_THING_ID: usize = 200;
pub const MAX_KEY: usize = 40;
pub const MAX_STATE: usize = 40;
pub const MAX_LANES: usize = 6;
pub const MAX_MARKS: usize = 12;
pub const MAX_MARK: usize = 60;
pub const MAX_ROWS: usize = 12;
pub const MAX_ROW: usize = 80;
pub const MAX_SHOWN: usize = 40;
/// The longest a voice message is, in seconds.
pub const MAX_SECONDS: u32 = 600;
pub const MAX_PEAKS: usize = 96;

/// A question that is answered by pressing. An answer is a reaction ([`answer`]), so everybody counts the same ones.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Ask {
    /// One line of 1 to 300 characters.
    pub question: String,
    /// 2 to 5 different lines of 1 to 60 characters.
    pub options: Vec<String>,
    /// Whether a person may choose more than one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub several: bool,
    /// Whether an answer says how many, 1 to 999.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub count: bool,
}

/// How a state looks. One that a later version knows is `neutral` here.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    Info,
    Success,
    Warning,
    Danger,
    #[default]
    #[serde(other)]
    Neutral,
}

/// A card of something in another worker, as it was when the message was sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Thing {
    /// `ticket`, `pull`, `rows`, or one that a later version knows.
    pub kind: String,
    /// What its worker finds it by.
    pub id: String,
    /// What people call it, such as `WEB-31` or `#212`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Such as `In progress`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub state: String,
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub tone: Tone,
    /// A link that begins with `https://`, `http://` or `iii://`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    /// The columns a ticket goes through; `state` is one of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lanes: Vec<String>,
    /// The checks of a pull request.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<Row>,
}

fn is_neutral(tone: &Tone) -> bool {
    *tone == Tone::Neutral
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Mark {
    pub name: String,
    #[serde(default, skip_serializing_if = "is_neutral")]
    pub tone: Tone,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Row {
    pub name: String,
    pub value: f64,
    /// The value as it is read, such as `R$ 1.842`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shown: String,
}

// JSON has no number that is not equal to itself, and [`Thing::check`] refuses one made here.
impl Eq for Row {}

/// What somebody said: one of the message's files is the sound.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Voice {
    /// The id of one of the message's files.
    pub file: String,
    pub seconds: u32,
    /// How loud it is from its beginning to its end, each 0 to 100.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub peaks: Vec<u8>,
    /// The words that were heard. Empty when nobody listened.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub words: String,
}

/// A line as [`is_line`], with something in it, none of it blank at an end: the ending of a text is found again only as
/// it was written.
fn is_whole(text: &str, most: usize) -> bool {
    !text.is_empty() && is_kept(text, most)
}

/// The same, or nothing.
fn is_kept(text: &str, most: usize) -> bool {
    is_line(text, most) && text.trim() == text && !text.contains(['\u{2028}', '\u{2029}'])
}

impl Ask {
    pub fn check(&self) -> Res<()> {
        if !is_whole(&self.question, MAX_QUESTION) {
            return Err(ChatError::invalid(
                "A question is one line of 1 to 300 characters.",
            ));
        }
        if !(2..=MAX_OPTIONS).contains(&self.options.len()) {
            return Err(ChatError::invalid("A question has 2 to 5 answers."));
        }
        if !self.options.iter().all(|o| is_whole(o, MAX_OPTION)) {
            return Err(ChatError::invalid(
                "An answer is one line of 1 to 60 characters.",
            ));
        }
        let mut options = self.options.iter().enumerate();
        if options.any(|(at, option)| self.options[..at].contains(option)) {
            return Err(ChatError::invalid("Two answers are the same."));
        }
        Ok(())
    }
}

impl Thing {
    pub fn check(&self) -> Res<()> {
        let fits = is_whole(&self.kind, MAX_KIND)
            && is_kept(&self.id, MAX_THING_ID)
            && is_kept(&self.key, MAX_KEY)
            && is_whole(&self.title, MAX_TITLE)
            && is_kept(&self.text, MAX_PREVIEW_TEXT)
            && is_kept(&self.state, MAX_STATE)
            && (self.url.is_empty() || is_link(&self.url, &["https", "http", "iii"]))
            && self.lanes.len() <= MAX_LANES
            && self.lanes.iter().all(|lane| is_whole(lane, MAX_STATE))
            && self.marks.len() <= MAX_MARKS
            && self.marks.iter().all(|m| is_whole(&m.name, MAX_MARK))
            && self.rows.len() <= MAX_ROWS
            && self.rows.iter().all(|row| {
                is_whole(&row.name, MAX_ROW)
                    && row.value.is_finite()
                    && is_kept(&row.shown, MAX_SHOWN)
            });
        if fits {
            Ok(())
        } else {
            Err(ChatError::invalid("this card is not well made"))
        }
    }
}

impl Voice {
    pub fn check(&self, files: &[FileRef]) -> Res<()> {
        let mut files = files.iter();
        let sound = files.any(|f| f.id == self.file && f.mime.starts_with("audio/"));
        let fits = sound
            && (1..=MAX_SECONDS).contains(&self.seconds)
            && self.peaks.len() <= MAX_PEAKS
            && self.peaks.iter().all(|peak| *peak <= 100)
            && self.words.chars().count() <= MAX_TEXT
            && self.words.trim() == self.words
            && !self.words.chars().any(|c| c != '\n' && hides(c));
        if fits {
            Ok(())
        } else {
            Err(ChatError::invalid("this voice message is not well made"))
        }
    }

    /// How long it is, such as `🎤 1:08`.
    pub fn length(&self) -> String {
        format!("🎤 {}:{:02}", self.seconds / 60, self.seconds % 60)
    }

    /// What a voice message is for who has no player: how long it is, and what was said.
    fn spoken(&self) -> String {
        if self.words.is_empty() {
            self.length()
        } else {
            format!("{}\n{}", self.length(), self.words)
        }
    }
}

/// Reads a part of a message. One that can not be read is read as one that is not well made, so that it is left out as
/// those are ([`Text::tidy`]): a mistake in a part, or a later version of it, does not hide the words.
pub(crate) trait Part: DeserializeOwned {
    fn unreadable() -> Self;
}

impl Part for Option<Ask> {
    fn unreadable() -> Self {
        Some(Ask::default())
    }
}

impl Part for Vec<Thing> {
    fn unreadable() -> Self {
        vec![Thing::default()]
    }
}

impl Part for Option<Voice> {
    fn unreadable() -> Self {
        Some(Voice::default())
    }
}

pub(crate) fn part<'de, T: Part, D: Deserializer<'de>>(from: D) -> Result<T, D::Error> {
    let value = Value::deserialize(from)?;
    Ok(serde_json::from_value(value).unwrap_or_else(|_| T::unreadable()))
}

impl Text {
    pub(crate) fn check_parts(&self) -> Res<()> {
        self.ask.iter().try_for_each(Ask::check)?;
        if self.things.len() > MAX_THINGS {
            return Err(ChatError::invalid("A message has at most 5 cards."));
        }
        self.things.iter().try_for_each(Thing::check)?;
        self.voice.iter().try_for_each(|v| v.check(&self.files))
    }

    /// Leaves out the parts that are not well made, for who reads what a peer sent: the words stay, and say what the
    /// parts said. A question and the cards have one ending together, so they go together.
    pub fn tidy(&mut self) {
        let bad = |checked: Res<()>| checked.is_err();
        if self.ask.iter().any(|ask| bad(ask.check()))
            || self.things.len() > MAX_THINGS
            || self.things.iter().any(|thing| bad(thing.check()))
        {
            self.ask = None;
            self.things.clear();
        }
        let files = &self.files;
        self.voice.take_if(|voice| bad(voice.check(files)));
    }

    fn ending(&self) -> String {
        ending(self.ask.as_ref(), &self.things, self.voice.as_ref())
    }

    /// Writes what the parts say after the words.
    pub fn say_parts(&mut self) {
        self.text = with_ending(&self.text, &self.ending());
    }

    /// The words without what stands for the parts.
    pub fn said(&self) -> &str {
        said(&self.text, &self.ending())
    }
}

/// The question and the cards in words. **It never changes**: the messages that were sent have it in their text, and
/// are read without it only when it is the same.
pub fn spoken(ask: Option<&Ask>, things: &[Thing]) -> String {
    let ask = ask.map(|ask| {
        let options = ask.options.iter().enumerate();
        let options = options.map(|(at, option)| format!("{} {option}", answer(at, None)));
        std::iter::once(ask.question.clone())
            .chain(options)
            .collect::<Vec<_>>()
            .join("\n")
    });
    let things = things.iter().map(|thing| {
        let mut line = thing.title.clone();
        if !thing.key.is_empty() {
            line = format!("{} {line}", thing.key);
        }
        if !thing.state.is_empty() {
            line = format!("{line} · {}", thing.state);
        }
        let rows = thing.rows.iter().map(|row| {
            if row.shown.is_empty() {
                row.name.clone()
            } else {
                format!("{}: {}", row.name, row.shown)
            }
        });
        let url = Some(thing.url.clone()).filter(|url| !url.is_empty());
        std::iter::once(line)
            .chain(rows)
            .chain(url)
            .collect::<Vec<_>>()
            .join("\n")
    });
    ask.into_iter()
        .chain(things)
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// All that stands in the text for the parts of a message: what was said aloud, then [`spoken`]. It never changes, for
/// the same reason.
pub fn ending(ask: Option<&Ask>, things: &[Thing], voice: Option<&Voice>) -> String {
    let voice = voice.map(Voice::spoken).unwrap_or_default();
    with_ending(&voice, &spoken(ask, things))
}

/// `words` with an ending, an empty line between them.
pub fn with_ending(words: &str, ending: &str) -> String {
    match (words.is_empty(), ending.is_empty()) {
        (_, true) => words.to_owned(),
        (true, false) => ending.to_owned(),
        _ => format!("{words}\n\n{ending}"),
    }
}

/// The words of a text without its ending; the whole text when that ending is not there.
pub fn said<'a>(text: &'a str, ending: &str) -> &'a str {
    if ending.is_empty() {
        return text;
    }
    match text.strip_suffix(ending) {
        Some("") => "",
        Some(rest) => rest.strip_suffix("\n\n").unwrap_or(text),
        None => text,
    }
}

/// The reaction that answers a question with its option `at`, counted from 0: `1️⃣`, or `1️⃣×24` with a number.
pub fn answer(at: usize, number: Option<u32>) -> String {
    let key = format!("{}\u{fe0f}\u{20e3}", at + 1);
    match number {
        Some(number) => format!("{key}×{number}"),
        None => key,
    }
}

/// Which option a reaction answers, and its number. None when it is a reaction like any other.
pub fn answered(emoji: &str) -> Option<(usize, Option<u32>)> {
    let mut rest = emoji.chars();
    let at = rest.next()?.to_digit(10)? as usize;
    let rest = rest.as_str();
    // Some keyboards leave out the character that asks for the colourful form.
    let rest = rest.strip_prefix('\u{fe0f}').unwrap_or(rest);
    let rest = rest.strip_prefix('\u{20e3}')?;
    let number = match rest.strip_prefix('×') {
        Some(written) => {
            let number: u32 = written.parse().ok()?;
            // As it is written here, so that one answer has one emoji: no `+7`, no `07`.
            let known = (1..=MAX_NUMBER).contains(&number) && number.to_string() == written;
            Some(known.then_some(number)?)
        }
        None if rest.is_empty() => None,
        None => return None,
    };
    (1..=MAX_OPTIONS).contains(&at).then(|| (at - 1, number))
}
