//! `harness::peers`: the chats an agent can write to.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::chat::{self, Chat};
use super::held;
use crate::deps::Deps;
use crate::error::HarnessError;

pub const PEERS_ID: &str = "harness::peers";
const LIMIT: usize = 20;
const LIMIT_MAX: usize = 50;

pub const PEERS_DESC: &str = "The other chats whose agents you can write to with harness::tell, the last active \
first: id, title, harness, folder, whether it is working now, waits_for (it isn't finished: what it still waits for), and asks_first (the user is asked before your message is \
delivered). Only the chats of your project; all: true lists the others too.";

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct PeersRequest {
    /// Your own chat's id. iii fills it in, also for `iii call` in the shell
    /// of another harness's agent; where it is missing there, give your
    /// `$III_SESSION_ID`.
    #[serde(default)]
    pub session_id: String,
    /// Also the chats of other projects.
    #[serde(default)]
    pub all: bool,
    /// Only chats with these words in the title, the folder or the id.
    #[serde(default)]
    pub search: Option<String>,
    /// How many, at most 50; 20 when absent.
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Peer {
    pub session_id: String,
    pub title: String,
    pub harness: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub same_project: bool,
    pub working: bool,
    /// Its turn ended, but it isn't finished: what it still waits for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waits_for: Option<&'static str>,
    /// The person is asked before a message is delivered.
    pub asks_first: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PeersResponse {
    pub peers: Vec<Peer>,
    /// More chats match than are listed.
    pub more: bool,
}

pub async fn handle(deps: &Deps, req: PeersRequest) -> Result<PeersResponse, HarnessError> {
    let from = super::caller(deps, &req.session_id).await?.chat;
    let words: Vec<String> = req
        .search
        .unwrap_or_default()
        .to_lowercase()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let limit = req.limit.unwrap_or(LIMIT).clamp(1, LIMIT_MAX);
    let mut found: Vec<Chat> = deps
        .session()
        .await
        .newest_roots()
        .await?
        .iter()
        .map(Chat::of)
        .filter(|chat| chat.closed.is_none() && chat.session_id != from.session_id)
        .filter(|chat| req.all || chat.same_project(&from))
        .collect();
    let mut more = found.len() > limit;
    if words.is_empty() {
        found.truncate(limit);
    }
    chat::told(deps, &from.session_id, &from.session_id, &mut found).await;
    // In what may be told of them: whether a title has some words in it is an
    // answer as well.
    if !words.is_empty() {
        found.retain(|chat| {
            let folder = chat.folder.as_deref().unwrap_or_default();
            let text = format!("{} {folder} {}", chat.title, chat.session_id).to_lowercase();
            words.iter().all(|word| text.contains(word))
        });
        more = found.len() > limit;
        found.truncate(limit);
    }
    let from_free = chat::runs_without_asking(deps, &from, false).await;
    let peers = found.into_iter().map(|to| {
        let from = &from;
        async move {
            let allowed = held::pair(deps, &from.session_id, &to.session_id)
                .await
                .is_ok_and(|pair| pair.allowed);
            let asks_first = !allowed && {
                let to_free = chat::runs_without_asking(deps, &to, true).await;
                chat::asks(from, &to, from_free, to_free).is_some()
            };
            Peer {
                same_project: from.same_project(&to),
                title: to.name().to_string(),
                session_id: to.session_id,
                harness: to.harness,
                folder: to.folder,
                working: to.working,
                waits_for: to.waits_for,
                asks_first,
            }
        }
    });
    Ok(PeersResponse {
        peers: futures_util::future::join_all(peers).await,
        more,
    })
}
