//! What a canvas's folder holds besides the screens: `canvas.json` and
//! `rounds/004.json`. A person can read both, and put a word right by hand.

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::dir::Stat;
use super::once::Answered;

fn no(value: &bool) -> bool {
    !value
}

fn none(value: &u32) -> bool {
    *value == 0
}

/// `canvas.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasFile {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "no")]
    pub archived: bool,
    /// Milliseconds since 1970, as every moment here.
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    /// The number of the last round, and the ones that aren't over.
    #[serde(default, skip_serializing_if = "none")]
    pub last_round: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_rounds: Vec<u32>,
    /// The last round the person said they saw.
    #[serde(default, skip_serializing_if = "none")]
    pub seen_round: u32,
    /// Whether somebody chose a place for a screen. Until then they stay in
    /// rows by themselves.
    #[serde(default, skip_serializing_if = "no")]
    pub placed: bool,
    /// Who hears the notes now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<Agent>,
    /// The conversations it was taken from: they don't draw in it any more.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub former: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<Section>,
    #[serde(default)]
    pub boards: Vec<Board>,
    /// The notes not sent yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
    /// The notes whose question the person answered, each with the moment it
    /// was asked. Missing: an earlier version of this worker wrote this file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replied: Option<BTreeMap<String, i64>>,
    /// Screens whose file went away: it may come back, and then they are where
    /// they were.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub away: Vec<Board>,
    /// The files under `assets/` the screens use, as they were when read.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, Seen>,
    /// What requests that say which one they are were answered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answered: Vec<Answered>,
    /// The engine that sent it here, when one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub came: Option<Came>,
    /// What a later version of this worker wrote: kept as it is.
    #[serde(flatten)]
    pub more: Map<String, Value>,
}

/// Where a canvas came from: another engine's key, and never whose account it
/// was.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Came {
    pub key: String,
    /// What the person here calls whoever has that key.
    pub name: String,
    /// What the two engines call this canvas. It is the id of neither's.
    pub canvas: String,
    /// The number of the last package that was taken in.
    pub nth: u32,
    /// The ids of the ones that were, the last one last.
    pub packages: Vec<String>,
    /// The rounds they brought, each with the sha256 of its file as it came.
    /// Any other was drawn here, and one that says something else now was
    /// changed here.
    #[serde(default)]
    pub rounds: BTreeMap<u32, String>,
    /// The ones of them that came without how they looked. What another round
    /// has lost since was dropped here.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub without_look: BTreeSet<u32>,
    /// The title as it came: another one now was given here.
    pub title: String,
    /// The sha256 of what was agreed, as it came.
    pub agreed: String,
}

/// A conversation. It is who hears the notes, and never whose the canvas is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agent {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    /// What people call it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What tells it of new notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observer_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    pub id: String,
    pub title: String,
}

/// How a file was when its bytes were read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    pub size: u64,
    /// When it was written, in nanoseconds since 1970.
    pub time: i64,
    /// When it was read.
    pub read: i64,
    pub sha: String,
}

/// Two writes this close may leave the same time on a file.
const TICK: i64 = 2_000_000_000;

impl Seen {
    pub fn new(stat: Stat, read: i64, sha: String) -> Self {
        Self {
            size: stat.size,
            time: stat.time,
            read,
            sha,
        }
    }

    /// Whether the file is surely what it was. One read right after it was
    /// written may have been written again in the same tick.
    pub fn is_still(&self, stat: Stat) -> bool {
        self.size == stat.size && self.time == stat.time && self.read - self.time > TICK
    }
}

/// A screen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// Whether somebody said how large it is. Else the page says it.
    #[serde(default, skip_serializing_if = "no")]
    pub sized: bool,
    /// Its name in `boards/`. None while it is only planned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<Seen>,
    /// The places under `assets/` its page asks for, there or not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uses: Vec<String>,
    /// The version of what it draws now, among the objects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The same but for fonts that came later: what tells a change somebody
    /// made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ink: Option<String>,
    #[serde(default)]
    pub drawn_at: i64,
    /// Why its file can't be shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trouble: Option<String>,
    /// What it drew when somebody last looked at its picture with
    /// `canvas::look`: its `ink` then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub looked: Option<String>,
}

impl Board {
    /// What it draws now, whatever fonts came later.
    pub fn drawn_as(&self) -> Option<&str> {
        self.ink.as_deref().or(self.version.as_deref())
    }

    /// It is a page, and nobody looked at it since it changed.
    pub fn is_unseen(&self) -> bool {
        let page = self.version.is_some() && !self.is_picture();
        page && self.looked.as_deref() != self.drawn_as()
    }

    pub fn is_picture(&self) -> bool {
        self.file.as_deref().is_some_and(|file| !is_page_name(file))
    }
}

pub fn is_page_name(file: &str) -> bool {
    file.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm"))
}

/// A screen as it was at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shown {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    #[serde(default, skip_serializing_if = "no")]
    pub picture: bool,
    /// None: planned, and not drawn yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ink: Option<String>,
}

impl From<&Board> for Shown {
    fn from(board: &Board) -> Self {
        Self {
            id: board.id.clone(),
            title: board.title.clone(),
            section: board.section.clone(),
            x: board.x,
            y: board.y,
            w: board.w,
            h: board.h,
            picture: board.is_picture(),
            version: board.version.clone(),
            ink: board.ink.clone(),
        }
    }
}

/// All of them at one moment.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scene {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<Section>,
    pub boards: Vec<Shown>,
}

impl From<&CanvasFile> for Scene {
    fn from(file: &CanvasFile) -> Self {
        Self {
            sections: file.sections.clone(),
            boards: file.boards.iter().map(Shown::from).collect(),
        }
    }
}

/// Who wrote something.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct By {
    pub who: Who,
    /// The conversation's title, or a person's name when they aren't the one
    /// at this engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    #[default]
    Person,
    Agent,
}

/// Something said about a screen.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    /// None: about the whole canvas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
    /// The place it points at, in fractions of the screen. None: all of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    pub words: String,
    #[serde(default)]
    pub by: By,
    pub at: i64,
    /// The note whose question it answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Said>,
    /// What the agent needs to know first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<Said>,
}

impl Note {
    pub fn is_answered(&self) -> bool {
        self.answer.is_some() || self.question.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Said {
    pub text: String,
    pub at: i64,
}

/// `rounds/004.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Round {
    pub n: u32,
    pub kind: Kind,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What was asked, when it wasn't asked by notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
    /// The screens it is going to draw, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan: Vec<String>,
    /// The ones it has drawn, the last one last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drawn: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<By>,
    /// The conversation that draws it, when it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    pub created_at: i64,
    /// The requests that sent its notes, when they said which ones they are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<String>,
    /// When the round that was in its way ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_at: Option<i64>,
    /// When its agent was last told of the notes. None: it is still to be.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub told_at: Option<i64>,
    /// How many times it was: what makes each a message of its own.
    #[serde(default, skip_serializing_if = "none")]
    pub tells: u32,
    /// When it was told again, because it had read nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reminded_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrote_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// `finish` was refused once for the notes without an answer.
    #[serde(default, skip_serializing_if = "no")]
    pub warned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brought: Option<Brought>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<Change>,
    /// The screens when it began, and when it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Scene>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Scene>,
    #[serde(flatten)]
    pub more: Map<String, Value>,
}

/// What a round brought back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Brought {
    /// The round it is as after. 0: before the first one.
    pub round: u32,
    /// The screens it took. Missing: all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boards: Option<Vec<String>>,
}

/// Where a round came from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Notes sent together.
    Notes,
    /// Asked for in words, and begun with `canvas::rounds::start`.
    Asked,
    /// An agent drew without saying that a round began.
    #[default]
    Conversation,
    /// An earlier round, brought back.
    Brought,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// The notes were sent, and no agent read them yet.
    Sent,
    #[default]
    Drawing,
    Done,
    /// Another agent has the canvas now.
    Stopped,
}

impl Status {
    pub fn is_over(self) -> bool {
        matches!(self, Self::Done | Self::Stopped)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Change {
    pub board: String,
    pub what: ChangeKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    New,
    Changed,
    /// Drawn the same, somewhere else.
    Moved,
    Gone,
}

/// What `after` has that `before` didn't, in the order of the screens.
pub fn compare(before: &Scene, after: &Scene) -> Vec<Change> {
    let (before, after) = (&before.boards, &after.boards);
    let was: BTreeMap<&str, &Shown> = before.iter().map(|b| (b.id.as_str(), b)).collect();
    let is: BTreeMap<&str, &Shown> = after.iter().map(|b| (b.id.as_str(), b)).collect();
    let mut changes = Vec::new();
    let mut add = |board: &str, what| {
        let board = board.to_string();
        changes.push(Change { board, what });
    };
    for now in after.iter().filter(|now| now.ink.is_some()) {
        match was.get(now.id.as_str()) {
            Some(was) if was.ink.is_none() => add(&now.id, ChangeKind::New),
            Some(was) if was.ink != now.ink => add(&now.id, ChangeKind::Changed),
            Some(was) if (was.x, was.y) != (now.x, now.y) || was.section != now.section => {
                add(&now.id, ChangeKind::Moved);
            }
            Some(_) => {}
            None => add(&now.id, ChangeKind::New),
        }
    }
    for was in before.iter().filter(|was| was.ink.is_some()) {
        if is.get(was.id.as_str()).is_none_or(|now| now.ink.is_none()) {
            add(&was.id, ChangeKind::Gone);
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(id: &str, ink: Option<&str>, x: i32) -> Shown {
        Shown::from(&Board {
            id: id.into(),
            x,
            ink: ink.map(str::to_string),
            ..Board::default()
        })
    }

    #[test]
    fn a_round_tells_what_it_changed() {
        let scene = |boards: &[Shown]| Scene {
            boards: boards.to_vec(),
            ..Scene::default()
        };
        let before = scene(&[
            shown("cart", Some("1"), 0),
            shown("pay", Some("1"), 10),
            shown("old", Some("1"), 20),
            shown("same", Some("1"), 30),
            shown("planned", None, 40),
            shown("never", None, 50),
        ]);
        let after = scene(&[
            shown("cart", Some("2"), 5),
            shown("pay", Some("1"), 11),
            shown("same", Some("1"), 30),
            shown("planned", Some("1"), 40),
            shown("fresh", Some("1"), 60),
            shown("later", None, 70),
        ]);
        let told: Vec<_> = compare(&before, &after)
            .into_iter()
            .map(|change| (change.board, change.what))
            .collect();
        use ChangeKind::*;
        assert_eq!(
            told,
            [
                ("cart".to_string(), Changed),
                ("pay".into(), Moved),
                ("planned".into(), New),
                ("fresh".into(), New),
                ("old".into(), Gone),
            ]
        );
    }

    #[test]
    fn a_file_read_as_it_was_written_is_read_again() {
        let stat = Stat {
            size: 3,
            time: 10 * TICK,
        };
        let seen = |read| Seen::new(stat, read, String::new());
        assert!(!seen(10 * TICK).is_still(stat), "the same tick");
        assert!(seen(12 * TICK).is_still(stat));
        assert!(!seen(12 * TICK).is_still(Stat { size: 4, ..stat }));
        assert!(!seen(12 * TICK).is_still(Stat { time: 0, ..stat }));
    }

    #[test]
    fn what_a_later_version_wrote_is_kept() {
        let text = r#"{"title":"Cart","boards":[],"weather":"sunny"}"#;
        let file: CanvasFile = serde_json::from_str(text).unwrap();
        assert_eq!(serde_json::to_value(&file).unwrap()["weather"], "sunny");
    }
}
