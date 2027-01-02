//! The conversations that can hear a canvas's notes, and the harnesses that
//! can start one. Behind a trait: a canvas works without any.

use std::path::PathBuf;

use crate::error::Res;
use crate::folder::model::Agent;
use crate::folder::watched::Talk;

/// Where a canvas goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum To {
    Session(String),
    New(New),
}

/// A conversation to start.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct New {
    pub harness: String,
    /// None: the harness's own choice.
    pub account: Option<String>,
    pub model: Option<String>,
    /// Where it works.
    pub folder: String,
    pub title: String,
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

/// What a conversation is like now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    pub talk: Talk,
    pub title: Option<String>,
}

#[async_trait::async_trait]
pub trait Agents: Send + Sync + 'static {
    /// Makes a conversation hear the notes of a canvas from now on: who it
    /// is, with the observer that tells it. One that hears them already goes
    /// on as it was.
    async fn listen(&self, canvas_id: &str, session_id: &str) -> Res<Agent>;

    /// It hears them no more.
    async fn leave(&self, agent: &Agent);

    /// The folders a conversation is held to: its own, and those of the
    /// conversations it was started from. It may reach what is in all of them.
    /// None: it isn't held to any. An error when nobody can tell.
    async fn held_to(&self, session_id: &str) -> Res<Vec<PathBuf>>;

    async fn harnesses(&self) -> Res<Vec<Harness>>;

    /// The open conversations, the last used first.
    async fn conversations(&self) -> Res<Vec<Conversation>>;

    /// What a conversation is doing. An error when nobody can tell.
    async fn look(&self, session_id: &str) -> Res<Seen>;

    /// Says something to a conversation, which takes a turn for it. Said again
    /// with the same key, it is heard once. The harness keeps the keys on disk
    /// and answers `deduplicated`, for its own agents and for those outside it,
    /// also after it and the session manager began anew (tried on 2026-12-23):
    /// so a reminder is said first and written down after.
    async fn say(&self, session_id: &str, text: &str, key: &str) -> Res<()>;

    /// Leaves a line in a conversation. It takes no turn for it.
    async fn note(&self, session_id: &str, line: &str, key: &str) -> Res<()>;

    /// Starts a conversation with `text`, and says which one it is. Asked
    /// again with the same key, it is the one that was started then.
    async fn begin(&self, new: &New, text: &str, key: &str) -> Res<String>;
}
