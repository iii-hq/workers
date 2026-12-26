//! A change of the board: what a call answers, what observers hear, and what
//! is kept of it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::{Board, By, View, Who};
use crate::reduce::Refused;

/// `home::on-changed`: one call for each change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Changed {
    /// The board's revision after the change.
    pub rev: u64,
    /// The one before it: a board at this revision becomes the new one by
    /// putting `views` on and keeping `order`. Any other asks `home::get`.
    pub prev_rev: u64,
    pub change_id: String,
    pub by: By,
    /// What the change was for, in the words of who made it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Whether it takes another change back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undo: bool,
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
    /// The ops that were not done, with `strict: false`.
    pub skipped: Vec<Skipped>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Done {
    /// What `home::undo` takes.
    pub id: String,
    pub rev: u64,
    /// What was done, normalised: `view` an id, ids filled in, the place `at`.
    pub ops: Vec<Value>,
}

/// An op that was not done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Skipped {
    /// Its place in the call's `ops`.
    pub index: usize,
    pub code: String,
    pub message: String,
}

impl From<Refused> for Skipped {
    fn from(refused: Refused) -> Self {
        Self {
            index: refused.index,
            code: refused.why.code.to_string(),
            message: refused.why.said(),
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
}

impl Record {
    /// What it was, for a sentence: its note, else its first op.
    pub fn what(&self) -> String {
        if let Some(note) = &self.changed.note {
            return format!("\"{note}\"");
        }
        let Some(op) = self.changed.ops.first() else {
            return "a change".to_string();
        };
        let view = op["view"].as_str().or(op["id"].as_str());
        let view = self
            .changed
            .views
            .iter()
            .find(|own| Some(own.id.as_str()) == view);
        let view = view.map_or("a view".to_string(), |view| format!("\"{}\"", view.name));
        let what = match op["op"].as_str().unwrap_or_default() {
            "add" => format!(
                "{} added to {view}",
                op["kind"].as_str().unwrap_or("a widget")
            ),
            "remove" => format!("a widget taken off {view}"),
            "move" => format!("a widget moved in {view}"),
            "resize" => format!("another size for a widget in {view}"),
            "params" => format!("other settings for a widget in {view}"),
            "add_view" => format!("{view} added"),
            "remove_view" => "a view removed".to_string(),
            "move_view" => "a view moved".to_string(),
            _ => format!("{view} changed"),
        };
        match self.changed.ops.len() {
            1 => what,
            all => format!("{what} and {} more", all - 1),
        }
    }

    /// Who made it, for a sentence.
    pub fn who(&self) -> String {
        let by = &self.changed.by;
        let who = match by.kind {
            Who::Person => "the person".to_string(),
            Who::Agent => {
                let harness = by.harness.as_ref();
                let harness = harness.map_or(String::new(), |named| format!(" of {named}"));
                let chat = by.session_id.as_ref();
                let chat = chat.map_or(String::new(), |chat| format!(" in the chat {chat}"));
                format!("an agent{harness}{chat}")
            }
            Who::Worker => "a worker".to_string(),
        };
        match &by.device {
            Some(device) => format!("{who} on {}", device.name),
            None => who,
        }
    }

    pub fn answer(self) -> Answer {
        let Changed {
            rev,
            prev_rev,
            change_id,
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
                rev: board.rev,
                ops: Vec::new(),
            },
            views: Vec::new(),
            order: board.order(),
            skipped: skipped.into_iter().map(Skipped::from).collect(),
        }
    }
}
