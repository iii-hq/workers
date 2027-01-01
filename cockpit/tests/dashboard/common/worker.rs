//! The Dashboard over a store in memory, and who asks it for what.

use std::sync::Arc;

use cockpit::dashboard::change::Answer;
use cockpit::dashboard::keeper::{Asked, Keeper, print};
use cockpit::dashboard::kinds::Kinds;
use cockpit::dashboard::model::{Board, By, DeviceName, Who};
use cockpit::dashboard::refusal::Refusal;
use cockpit::dashboard::said::Titles;
use serde_json::{Value, json};

use super::store::{Store, Wire};

/// Ana, on one of her devices.
pub fn on(device: &str) -> By {
    By {
        kind: Who::Person,
        device: Some(DeviceName {
            id: device.into(),
            name: format!("Ana's {device}"),
        }),
        session_id: None,
        harness: None,
    }
}

pub fn ana() -> By {
    on("mac")
}

/// An agent, in a chat or in none that is known.
pub fn agent(chat: Option<&str>) -> By {
    By {
        kind: Who::Agent,
        device: None,
        session_id: chat.map(str::to_string),
        harness: chat.map(|_| "codex".into()),
    }
}

pub fn asked(ops: Value, id: &str) -> Asked {
    let ops = ops.as_array().unwrap().clone();
    Asked {
        sent: print(&ops),
        ops,
        change_id: (!id.is_empty()).then(|| id.to_string()),
        note: None,
        strict: true,
        if_rev: None,
        by: ana(),
        device: Some("mac".into()),
        titles: Titles::default(),
    }
}

/// A worker over `store`: what a restart makes anew.
pub struct Worker {
    pub wire: Arc<Wire>,
    pub keeper: Arc<Keeper>,
}

impl Worker {
    pub fn on(store: &Arc<Store>) -> Self {
        let wire = Wire::to(store);
        let keeper = Keeper::new(wire.clone());
        Self { wire, keeper }
    }

    pub async fn apply(&self, ops: Value, id: &str) -> Result<Answer, Refusal> {
        let kinds = Kinds::default();
        self.keeper.apply(asked(ops, id), &kinds).await
    }

    pub async fn undo(&self, id: Option<&str>) -> Result<Answer, Refusal> {
        let id = id.map(str::to_string);
        self.keeper.undo(id, ana(), &Titles::default()).await
    }

    /// "Undo that", said by somebody.
    pub async fn undo_by(&self, by: By) -> Result<Answer, Refusal> {
        self.keeper.undo(None, by, &Titles::default()).await
    }

    pub async fn apply_by(&self, by: By, ops: Value, id: &str, note: &str) {
        let asked = Asked {
            by,
            note: Some(note.into()),
            ..asked(ops, id)
        };
        self.keeper.apply(asked, &Kinds::default()).await.unwrap();
    }

    pub async fn board(&self) -> Board {
        self.keeper.stored().await.unwrap().board.clone()
    }

    /// The views, each as its name and the kinds in it.
    pub async fn shows(&self) -> Vec<String> {
        shows(&self.board().await)
    }
}

pub fn shows(board: &Board) -> Vec<String> {
    let views = board.views.iter().map(|view| {
        let kinds: Vec<_> = view.items.iter().map(|item| item.kind.as_str()).collect();
        format!("{}: {}", view.name, kinds.join(" "))
    });
    views.collect()
}

pub fn today() -> Value {
    json!([{ "op": "add_view", "name": "Today", "items": [{ "kind": "chat" }] }])
}

pub fn add(kind: &str) -> Value {
    json!([{ "op": "add", "view": "Today", "kind": kind }])
}

pub fn code<T: std::fmt::Debug>(answer: Result<T, Refusal>) -> &'static str {
    answer.unwrap_err().code
}
