//! The conversations that can hear a canvas's notes, and the harnesses that
//! can start one. Behind a trait: a canvas works without any.

use std::path::PathBuf;

use crate::error::{Res, codes, refuse};
use crate::folder::model::Agent;

/// Where a canvas goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum To {
    Session(String),
    New {
        harness: String,
        account: Option<String>,
        model: Option<String>,
        folder: Option<String>,
    },
}

/// A harness that can take a canvas.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Harness {
    pub id: String,
    pub name: String,
    /// Why it can't be used now.
    pub trouble: Option<String>,
    pub accounts: Vec<Account>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub name: String,
    /// The one a new conversation gets.
    pub default: bool,
}

/// An open conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Conversation {
    pub session_id: String,
    pub title: String,
    pub harness: String,
    pub busy: bool,
    pub updated_at: i64,
}

#[async_trait::async_trait]
pub trait Agents: Send + Sync + 'static {
    /// Makes a conversation hear the notes of a canvas from now on: who it
    /// is, with the observer that tells it.
    async fn listen(&self, canvas_id: &str, session_id: &str) -> Res<Agent>;

    /// The canvas is gone: what told its conversation goes too.
    async fn leave(&self, agent: &Agent);

    /// The folder a conversation may read and nothing outside of it. `None`:
    /// it isn't held to any. An error when nobody can tell.
    async fn held_to(&self, session_id: &str) -> Res<Option<PathBuf>>;

    async fn harnesses(&self) -> Res<Vec<Harness>>;

    /// The open conversations, the last used first.
    async fn conversations(&self) -> Res<Vec<Conversation>>;
}

/// Until the engine's harness is asked.
pub struct Nobody;

fn nobody<T>() -> Res<T> {
    Err(refuse(
        codes::OFFLINE,
        "this version of the canvas worker doesn't reach agents yet",
    ))
}

#[async_trait::async_trait]
impl Agents for Nobody {
    async fn listen(&self, _: &str, _: &str) -> Res<Agent> {
        nobody()
    }
    async fn leave(&self, _: &Agent) {}
    async fn held_to(&self, _: &str) -> Res<Option<PathBuf>> {
        Ok(None)
    }
    async fn harnesses(&self) -> Res<Vec<Harness>> {
        nobody()
    }
    async fn conversations(&self) -> Res<Vec<Conversation>> {
        nobody()
    }
}
