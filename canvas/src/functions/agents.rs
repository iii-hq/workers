//! Who can draw a canvas, and giving it to another one.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Book;
use super::canvases::{AgentView, Reach};
use crate::agent::{New, To};
use crate::error::{Res, bad};
use crate::worker::Worker;

/// Conversations in an answer.
const TALKS: usize = 50;

// ---- agents ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentsRequest {
    /// Says which of them has this canvas now.
    #[serde(default)]
    pub canvas_id: Option<String>,
    /// Words of a conversation's title.
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AgentsResponse {
    /// The conversation that hears the notes of `canvas_id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub now: Option<AgentView>,
    /// Open conversations, the last used first: 50 at most.
    pub conversations: Vec<ConversationView>,
    pub more: bool,
    /// Where a new conversation can begin.
    pub harnesses: Vec<HarnessView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ConversationView {
    pub session_id: String,
    pub title: String,
    pub harness: String,
    /// It is answering something now.
    pub busy: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct HarnessView {
    pub id: String,
    /// "Claude Code".
    pub name: String,
    /// Why it can't be used now, in plain words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trouble: Option<String>,
    /// The accounts signed in there. Empty: it has none to choose from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accounts: Vec<AccountView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AccountView {
    pub id: String,
    pub name: String,
    /// The one a new conversation gets when none is chosen.
    pub default: bool,
}

async fn agents(worker: Arc<Worker>, ask: AgentsRequest) -> Res<AgentsResponse> {
    let now = match &ask.canvas_id {
        Some(id) => {
            worker
                .on(id, |canvas| Ok(super::canvases::head(canvas).agent))
                .await?
        }
        None => None,
    };
    let wanted = crate::folder::names::fold(ask.text.as_deref().unwrap_or_default().trim());
    let mut talks = worker.agents.conversations().await?;
    talks.retain(|talk| crate::folder::names::fold(&talk.title).contains(&wanted));
    let more = talks.len() > TALKS;
    talks.truncate(TALKS);
    let conversations = talks.into_iter().map(|talk| ConversationView {
        session_id: talk.session_id,
        title: talk.title,
        harness: talk.harness,
        busy: talk.busy,
        updated_at: talk.updated_at,
    });
    let harnesses = worker
        .agents
        .harnesses()
        .await?
        .into_iter()
        .map(|harness| HarnessView {
            id: harness.id,
            name: harness.name,
            trouble: harness.trouble,
            accounts: harness
                .accounts
                .into_iter()
                .map(|account| AccountView {
                    id: account.id,
                    name: account.name,
                    default: account.default,
                })
                .collect(),
        });
    Ok(AgentsResponse {
        now,
        conversations: conversations.collect(),
        more,
        harnesses: harnesses.collect(),
    })
}

// ---- hand ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HandRequest {
    pub canvas_id: String,
    pub to: HandTo,
    /// What to tell the new agent first, in the person's words.
    #[serde(default)]
    pub words: Option<String>,
    /// Up to 64 letters of the caller's own, new for each time a canvas is
    /// given. The same one within a day gets the first answer again, and
    /// starts no other conversation; with another `to` or other `words` it is
    /// refused.
    #[serde(default)]
    pub request_id: Option<String>,
}

/// An open conversation, by `session_id`; or a new one, by `harness`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HandTo {
    #[serde(default)]
    pub session_id: Option<String>,
    /// The id canvas::agents gives.
    #[serde(default)]
    pub harness: Option<String>,
    /// Of a new conversation. Missing: the harness's own choice.
    #[serde(default)]
    pub account: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    /// Where a new conversation works, on the engine's machine. Missing: the
    /// canvas's own folder.
    #[serde(default)]
    pub folder: Option<String>,
}

impl HandTo {
    pub(super) fn read(self) -> Res<To> {
        match (self.session_id, self.harness) {
            (Some(id), None)
                if self.account.is_none() && self.model.is_none() && self.folder.is_none() =>
            {
                Ok(To::Session(id))
            }
            (None, Some(harness)) => Ok(To::New(New {
                harness,
                account: self.account,
                model: self.model,
                folder: self.folder.unwrap_or_default(),
                ..New::default()
            })),
            (Some(_), None) => Err(bad(
                "an open conversation has its account, model and folder: give only `session_id`",
            )),
            _ => Err(bad("say in `to` either `session_id` or `harness`")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HandResponse {
    /// Who has the canvas now.
    pub agent: AgentView,
    pub notes: Reach,
    /// The round the agent before was drawing: it was stopped there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<u32>,
}

pub fn write_down(book: &mut impl Book) {
    book.function(
        "canvas::agents",
        "See who can draw a canvas",
        "The open conversations a canvas can be given to, and the harnesses, with their accounts, where a new one can begin.",
        agents,
    );
    book.function(
        "canvas::hand",
        "Give a canvas to another agent",
        "Gives the canvas to another conversation, or to a new one: from then on it hears the notes and draws, and the one \
         before doesn't. It is told what the canvas is for, what was asked and agreed, and what waits. A person does this.",
        super::handing::hand,
    );
}
