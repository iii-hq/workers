//! A change of the board: what a call answers, what observers hear, and what
//! is kept of it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dashboard::model::{Board, By, View, Who};
use crate::dashboard::reduce::Refused;

/// `cockpit::dashboard::on-changed`: one call for each change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Changed {
    /// The board's revision after the change.
    pub rev: u64,
    /// The one before it: a board at this revision becomes the new one by
    /// putting `views` on and keeping `order`. Any other asks
    /// `cockpit::dashboard::get`.
    pub prev_rev: u64,
    pub change_id: String,
    pub by: By,
    /// What the change was for, in the words of who made it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// What it did, as a sentence for the person, without a full stop: "Made
    /// the view Release 2.4, 8 widgets".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub did: Option<String>,
    /// Whether it takes another change back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undo: bool,
    /// The `change_id` of the one it takes back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_of: Option<String>,
    /// What was done, normalised: `view` an id, ids filled in, the place `at`.
    pub ops: Vec<Value>,
    /// The views that changed, whole.
    pub views: Vec<View>,
    /// The ids of the views that are gone.
    pub removed: Vec<String>,
    /// The ids of all the views, in the order of the tabs.
    pub order: Vec<String>,
    /// Milliseconds since 1970.
    pub at: u64,
}

impl Changed {
    /// `board` whole, for a change that nobody can say any more, or for a board
    /// that was made again. A device that is further back asks for it.
    pub fn whole(board: &Board, change_id: String, at: u64) -> Changed {
        Changed {
            rev: board.rev,
            prev_rev: board.rev.saturating_sub(1),
            change_id,
            by: By {
                kind: Who::Worker,
                device: None,
                session_id: None,
                harness: None,
            },
            note: None,
            did: None,
            undo: false,
            undo_of: None,
            ops: Vec::new(),
            views: board.views.clone(),
            removed: Vec::new(),
            order: board.order(),
            at,
        }
    }
}

/// What a call that changes the board answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Answer {
    /// The board's revision now.
    pub rev: u64,
    /// The one before the change. The same as `rev`: nothing changed.
    pub prev_rev: u64,
    pub change: Done,
    /// The views that changed, whole.
    pub views: Vec<View>,
    /// The ids of all the views, in the order of the tabs.
    pub order: Vec<String>,
    /// The ops that were not done, with `strict: false`; of an undo, those that
    /// were not taken back, or not whole.
    pub skipped: Vec<Skipped>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Done {
    /// What `cockpit::dashboard::undo` takes.
    pub id: String,
    /// What it did, as a sentence for the person, without a full stop: "Made
    /// Queue bigger".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub did: Option<String>,
    pub rev: u64,
    /// What was done, normalised: `view` an id, ids filled in, the place `at`.
    pub ops: Vec<Value>,
}

/// An op that was not done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Skipped {
    /// Its place in the call's `ops`, or in those of the change that is undone.
    pub index: usize,
    pub code: String,
    pub message: String,
    /// Of an undo, when a later change set the same: who made that one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<By>,
}

impl From<Refused> for Skipped {
    fn from(refused: Refused) -> Self {
        Self {
            index: refused.index,
            code: refused.why.code.to_string(),
            message: refused.why.said(),
            by: None,
        }
    }
}

/// A change as it is kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// Changes are numbered from 0. It tells this one from the older one that
    /// was in its place.
    pub n: u64,
    pub changed: Changed,
    pub skipped: Vec<Skipped>,
    /// The ops that take it back.
    pub back: Vec<Value>,
    /// Those of the same number, of workers that wrote at the same time: the
    /// board names one of them all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beside: Vec<Record>,
}

impl Record {
    /// It, and those beside it.
    pub fn each(mut self) -> impl Iterator<Item = Self> {
        let beside = std::mem::take(&mut self.beside);
        std::iter::once(self).chain(beside)
    }

    pub fn answer(self) -> Answer {
        let Changed {
            rev,
            prev_rev,
            change_id,
            did,
            ops,
            views,
            order,
            ..
        } = self.changed;
        Answer {
            rev,
            prev_rev,
            change: Done {
                id: change_id,
                did,
                rev,
                ops,
            },
            views,
            order,
            skipped: self.skipped,
        }
    }
}

impl Answer {
    /// Of a call that changed nothing.
    pub fn nothing(board: &Board, id: String, skipped: Vec<Refused>) -> Self {
        Self {
            rev: board.rev,
            prev_rev: board.rev,
            change: Done {
                id,
                did: None,
                rev: board.rev,
                ops: Vec::new(),
            },
            views: Vec::new(),
            order: board.order(),
            skipped: skipped.into_iter().map(Skipped::from).collect(),
        }
    }
}
