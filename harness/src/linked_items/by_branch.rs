//! `harness::links::by-branch`: the chats with a linked pull request that was
//! opened from a branch. `session::search` asks it and hands on who searches.
//! Only the whole name counts.
//!
//! All who ask within a few seconds share one read of the records
//! ([`Branches`]). The metadata of each chat that has the branch there is read
//! each time: the record can still have an item that was unlinked.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::item::{LinkedItem, branch_name};
use super::seen;
use super::standing::{AT_ONCE, MAX_CHATS, Row, links_of, rows};
use crate::caller::{Caller, Stamp, who};
use crate::calling_agent::CallingAgent;
use crate::deps::Deps;
use crate::error::HarnessError;

pub const BY_BRANCH_ID: &str = "harness::links::by-branch";
pub const BY_BRANCH_DESC: &str = "Internal control-plane: session::search asks it for the chats with a linked pull request that \
     was opened from this branch, by its whole name in any case of letters, at most 200, those \
     read last first. For the console, the phone, the terminal and the harness's own agents.";

/// The worker that registers it is the one that may ask.
const SEARCH_ID: &str = "session::search";
/// How long one read of the records serves all who ask.
const KEPT_FOR: Duration = Duration::from_secs(5);

// ── wire shapes ──

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ByBranchRequest {
    /// The whole name, at most 255 characters. Upper and lower case are the
    /// same.
    pub branch: String,
    /// Who searches: what the engine stamped on the call of `session::search`.
    pub asked_by: Stamp,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct ByBranchResponse {
    /// At most 200, those whose pull request was read last first.
    pub sessions: Vec<ChatOfBranch>,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct ChatOfBranch {
    /// The chat that holds the link.
    pub session_id: String,
    /// The branch as the pull request's worker writes it.
    pub branch: String,
}

// ── the records by branch ──

/// The chats of each branch, by its name in lower case, as the records were
/// read last.
#[derive(Clone, Default)]
pub struct Branches {
    /// How often a record changed.
    changed: Arc<AtomicU64>,
    /// Held while the records are read: who asks meanwhile gets the same.
    kept: Arc<tokio::sync::Mutex<Option<Kept>>>,
}

struct Kept {
    at: Instant,
    /// [`Branches::changed`] before the records were read.
    changed: u64,
    chats: Arc<ByName>,
}

type ByName = HashMap<String, Vec<Chat>>;

/// A chat whose record has pull requests from a branch.
#[derive(Debug, Clone, PartialEq)]
struct Chat {
    session_id: String,
    /// When one of them was read last.
    read_at: i64,
    /// Their ids, each with the branch as it is written.
    items: Vec<(String, String)>,
}

impl Branches {
    /// A record was written or dropped.
    pub(super) fn outdate(&self) {
        self.changed.fetch_add(1, Ordering::SeqCst);
    }

    async fn get(&self, deps: &Deps) -> Result<Arc<ByName>, HarnessError> {
        let mut kept = self.kept.lock().await;
        let changed = self.changed.load(Ordering::SeqCst);
        if let Some(kept) = kept.as_ref()
            && kept.changed == changed
            && kept.at.elapsed() < KEPT_FOR
        {
            return Ok(kept.chats.clone());
        }
        let at = Instant::now();
        let chats = Arc::new(by_name(rows(deps).await?));
        *kept = Some(Kept {
            at,
            changed,
            chats: chats.clone(),
        });
        Ok(chats)
    }
}

/// The chats of each branch, those read last first.
fn by_name(rows: Vec<Row>) -> ByName {
    let mut names = ByName::new();
    for row in rows {
        let mut own: HashMap<String, Chat> = HashMap::new();
        for (id, said) in row.items {
            let Some(branch) = said["branch"].as_str() else {
                continue;
            };
            let chat = own.entry(branch.to_lowercase()).or_insert_with(|| Chat {
                session_id: row.session_id.clone(),
                read_at: 0,
                items: Vec::new(),
            });
            chat.read_at = chat.read_at.max(said["read_at_ms"].as_i64().unwrap_or(0));
            chat.items.push((id, branch.to_string()));
        }
        for (name, chat) in own {
            names.entry(name).or_default().push(chat);
        }
    }
    for chats in names.values_mut() {
        chats.sort_by_key(|chat| Reverse(chat.read_at));
    }
    names
}

// ── the function ──

pub async fn by_branch(
    deps: &Deps,
    req: ByBranchRequest,
) -> Result<ByBranchResponse, HarnessError> {
    if who(deps, &Stamp::now(), Some(SEARCH_ID)).await != Caller::Worker {
        return Err(HarnessError::InvalidRequest(format!(
            "{BY_BRANCH_ID} is for the worker of {SEARCH_ID}: search there"
        )));
    }
    let name = branch_name(&req.branch)?
        .ok_or_else(|| HarnessError::InvalidRequest("name the `branch`".into()))?;
    let agent = match who(deps, &req.asked_by, None).await {
        Caller::Person => None,
        Caller::Agent(session_id) => Some(CallingAgent::of(deps, &session_id).await),
        Caller::Worker | Caller::Nobody => {
            return Ok(ByBranchResponse {
                sessions: Vec::new(),
            });
        }
    };
    let sessions = find(deps, &name, agent.as_ref()).await?;
    Ok(ByBranchResponse { sessions })
}

/// The chats of the branch `name` for this agent, or for the person.
async fn find(
    deps: &Deps,
    name: &str,
    agent: Option<&CallingAgent>,
) -> Result<Vec<ChatOfBranch>, HarnessError> {
    let names = deps.linked_branches.get(deps).await?;
    let mut sessions: Vec<ChatOfBranch> = Vec::new();
    let Some(chats) = names.get(&name.to_lowercase()) else {
        return Ok(sessions);
    };
    for some in chats.chunks(MAX_CHATS) {
        let linked: Vec<Vec<(String, LinkedItem)>> = futures_util::stream::iter(some.to_vec())
            .map(|chat| linked(deps, chat))
            .buffered(AT_ONCE)
            .collect()
            .await;
        let (ids, items): (Vec<String>, Vec<LinkedItem>) = linked.into_iter().flatten().unzip();
        let told = seen::by(deps, items, agent).await;
        for (session_id, item) in ids.into_iter().zip(told) {
            // Two pull requests from one branch are one chat.
            let known = sessions.last().is_some_and(|c| c.session_id == session_id);
            if let Some(branch) = item.branch
                && !known
            {
                sessions.push(ChatOfBranch { session_id, branch });
            }
        }
        if sessions.len() >= MAX_CHATS {
            break;
        }
    }
    sessions.truncate(MAX_CHATS);
    Ok(sessions)
}

/// The pull requests of `chat` that are linked to it now, each with its branch.
async fn linked(deps: &Deps, chat: Chat) -> Vec<(String, LinkedItem)> {
    let Chat {
        session_id, items, ..
    } = chat;
    let links = match links_of(deps, &session_id).await {
        Ok(links) => links.unwrap_or_default(),
        // The others are worth an answer.
        Err(error) => {
            tracing::debug!(%session_id, %error, "could not read what a chat of a branch is linked to");
            return Vec::new();
        }
    };
    let mut linked = Vec::new();
    for mut item in links.items {
        if let Some((_, branch)) = items.iter().find(|(id, _)| *id == item.id) {
            item.branch = Some(branch.clone());
            linked.push((session_id.clone(), item));
        }
    }
    linked
}
