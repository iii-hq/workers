//! What a package says of a canvas, field by field. These aren't the shapes of
//! the folder: each is made by taking one of those apart with every field
//! named, so that a field added there doesn't go until somebody writes here
//! that it does.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::folder::model::{
    self, Board, Brought, By, CanvasFile, Change, Kind, Said, Shown, Status, Who,
};

fn no(value: &bool) -> bool {
    !value
}

/// `canvas.json`: the canvas as it is now, or as the round that is being drawn
/// found it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Parcel {
    /// What the two engines call it, and never what one of them does.
    pub canvas: String,
    /// The number of this package, from 1.
    pub nth: u32,
    /// The id of the package it goes on from. None: it is the whole canvas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    pub title: String,
    #[serde(default)]
    pub sections: Vec<Section>,
    pub screens: Vec<Screen>,
    /// Files it needs and doesn't bring: they went before.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub sent_before: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screen {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// The name of its file, which other screens may lead to. Only of the ones
    /// there are now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "no")]
    pub picture: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ink: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scene {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<Section>,
    pub screens: Vec<Screen>,
}

/// Who wrote something. Nobody's name goes: the one who receives has a name
/// for who sends, and the title of a conversation is the conversation's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Writer {
    /// The person of the engine it comes from.
    Sender,
    Agent,
    /// A person of another engine.
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    pub words: String,
    pub by: Writer,
    pub at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Words>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<Words>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Words {
    pub text: String,
    pub at: i64,
}

/// `rounds/004.json`: a round that is over.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Round {
    pub kind: Kind,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drawn: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Writer>,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// The round it is as after, and the screens it took from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brought: Option<(u32, Option<Vec<String>>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<(String, model::ChangeKind)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Scene>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Scene>,
}

/// What a canvas's file has that goes: its title, its sections, and the
/// screens that are drawn.
pub fn now(file: &CanvasFile) -> (String, Scene) {
    let CanvasFile {
        title,
        sections,
        boards,
        // This engine's, and the person's here.
        project: _,
        tags: _,
        archived: _,
        created_at: _,
        updated_at: _,
        last_round: _,
        open_rounds: _,
        seen_round: _,
        // The other engine sees it by where they stand.
        placed: _,
        agent: _,
        former: _,
        // They weren't sent to anybody.
        notes: _,
        replied: _,
        away: _,
        files: _,
        answered: _,
        came: _,
        more: _,
    } = file;
    let drawn = boards.iter().filter(|board| board.version.is_some());
    let scene = Scene {
        sections: sections.iter().map(Section::from).collect(),
        screens: drawn.map(Screen::from).collect(),
    };
    (title.clone(), scene)
}

impl From<&model::Section> for Section {
    fn from(section: &model::Section) -> Self {
        let model::Section { id, title } = section.clone();
        Self { id, title }
    }
}

impl From<&Shown> for Screen {
    fn from(shown: &Shown) -> Self {
        let Shown {
            id,
            title,
            section,
            x,
            y,
            w,
            h,
            picture,
            version,
            ink,
        } = shown.clone();
        Self {
            id,
            title,
            section,
            x,
            y,
            w,
            h,
            file: None,
            picture,
            version,
            ink,
        }
    }
}

impl From<&Board> for Screen {
    fn from(board: &Board) -> Self {
        let Board {
            file,
            // These say how it is read here.
            id: _,
            title: _,
            section: _,
            x: _,
            y: _,
            w: _,
            h: _,
            sized: _,
            seen: _,
            uses: _,
            version: _,
            ink: _,
            drawn_at: _,
            trouble: _,
            looked: _,
        } = board;
        Self {
            file: file.clone(),
            ..Self::from(&Shown::from(board))
        }
    }
}

impl From<&model::Scene> for Scene {
    fn from(scene: &model::Scene) -> Self {
        let model::Scene { sections, boards } = scene;
        Self {
            sections: sections.iter().map(Section::from).collect(),
            screens: boards.iter().map(Screen::from).collect(),
        }
    }
}

impl From<&By> for Writer {
    fn from(by: &By) -> Self {
        let By { who, name } = by;
        match (who, name) {
            (Who::Agent, _) => Self::Agent,
            (Who::Person, None) => Self::Sender,
            (Who::Person, Some(_)) => Self::Other,
        }
    }
}

impl From<&Said> for Words {
    fn from(said: &Said) -> Self {
        let Said { text, at } = said.clone();
        Self { text, at }
    }
}

impl From<&model::Note> for Note {
    fn from(note: &model::Note) -> Self {
        let model::Note {
            id,
            board,
            x,
            y,
            words,
            by,
            at,
            reply_to,
            answer,
            question,
        } = note.clone();
        Self {
            id,
            screen: board,
            x,
            y,
            words,
            by: Writer::from(&by),
            at,
            reply_to,
            answer: answer.as_ref().map(Words::from),
            question: question.as_ref().map(Words::from),
        }
    }
}

impl From<&model::Round> for Round {
    fn from(round: &model::Round) -> Self {
        let model::Round {
            // The name of its file.
            n: _,
            kind,
            status,
            title,
            about,
            notes,
            plan,
            drawn,
            by,
            created_at,
            started_at,
            done_at,
            summary,
            brought,
            changed,
            before,
            after,
            // Between this engine and its agent.
            session: _,
            requests: _,
            free_at: _,
            told_at: _,
            tells: _,
            reminded_at: _,
            read_at: _,
            wrote_at: _,
            warned: _,
            more: _,
        } = round;
        let brought = brought
            .clone()
            .map(|Brought { round, boards }| (round, boards));
        let changed = changed.iter().cloned();
        Self {
            kind: *kind,
            status: *status,
            title: title.clone(),
            about: about.clone(),
            notes: notes.iter().map(Note::from).collect(),
            plan: plan.clone(),
            drawn: drawn.clone(),
            by: by.as_ref().map(Writer::from),
            created_at: *created_at,
            started_at: *started_at,
            done_at: *done_at,
            summary: summary.clone(),
            brought,
            changed: changed
                .map(|Change { board, what }| (board, what))
                .collect(),
            before: before.as_ref().map(Scene::from),
            after: after.as_ref().map(Scene::from),
        }
    }
}
