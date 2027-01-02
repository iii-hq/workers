//! How the items of each chat stand, as somebody said last: title, state,
//! checks, stack and branch, each with the time. A record of the harness's own, one row
//! per chat that holds links ([`SCOPE`]); the chat's metadata only names the
//! items. `harness::links` answers both together, `harness::links::standing`
//! this record alone for many chats at once, and [`ON_CHANGED_ID`] says which
//! chats to ask about again.

use std::collections::{BTreeMap, BTreeSet};

use futures_util::StreamExt;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::item::{ItemChecks, ItemStack, ItemState, LinkedItem};
use super::{Links, change, hold, holder, seen};
use crate::calling_agent::CallingAgent;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::side_chat::SIDE_CHAT_OF;
use crate::types::message::AgentMessage;

/// One [`Row`] per chat that holds links, by its session id.
pub const SCOPE: &str = "harness_linked_items";

pub const STANDING_ID: &str = "harness::links::standing";
pub const STANDING_DESC: &str = "Internal control-plane: how the linked items of up to 200 chats stand, as they were read \
     last. A chat without any and one that is gone are left out. An agent is answered for its own \
     chat, as harness::links answers it.";
pub const ON_CHANGED_ID: &str = "harness::links::on-changed";
pub const ON_CHANGED_DESC: &str = "A chat's linked items changed, or how they stand did. Filter on input.session_id. \
     Observe first, then read harness::links or harness::links::standing. Nothing is replayed. \
     Read again on each new event_id. For UIs and infrastructure only: agents cannot observe it.";

pub(super) const MAX_CHATS: usize = 200;
/// Chats looked at together.
pub(super) const AT_ONCE: usize = 16;

// ── wire shapes ──

/// How an item stands.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Standing {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<ItemState>,
    /// Absent when nobody read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<ItemChecks>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<ItemStack>,
    /// Of a pull request: the branch it was opened from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// When the item's worker, or who linked it, said so last.
    pub read_at_ms: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StandingRequest {
    /// 1 to 200 chats, as `session::list` names them. A sub-agent and a side
    /// chat have no links of their own.
    pub session_ids: Vec<String>,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct StandingResponse {
    /// In the order they were asked for.
    pub sessions: Vec<ChatStanding>,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct ChatStanding {
    pub session_id: String,
    /// In the order they were linked, without those nobody read.
    pub items: Vec<ItemStanding>,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct ItemStanding {
    /// The linked item's id.
    pub id: String,
    #[serde(flatten)]
    pub standing: Standing,
}

/// `harness::links::on-changed`: which items of which chat, never how they
/// stand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LinksChangedEvent {
    /// The same on every delivery of this change.
    pub event_id: String,
    /// The chat that holds the links.
    pub session_id: String,
    /// The items that were linked or unlinked, or stand otherwise now.
    pub item_ids: Vec<String>,
    pub timestamp: i64,
}

// ── one item ──

impl Standing {
    pub(super) fn says_nothing(&self) -> bool {
        self.title.is_none()
            && self.state.is_none()
            && self.checks.is_none()
            && self.stack.is_none()
            && self.branch.is_none()
    }

    /// Whether `other` says the same, whenever that was.
    fn says_the_same(&self, other: &Self) -> bool {
        self.title == other.title
            && self.state == other.state
            && self.checks == other.checks
            && self.stack == other.stack
            && self.branch == other.branch
    }

    /// Take over what `said` has. What it doesn't say stays.
    pub(super) fn update(&mut self, said: Self) {
        let now = Self {
            title: said.title.or(self.title.take()),
            state: said.state.or(self.state.take()),
            checks: said.checks.or(self.checks),
            stack: said.stack.or(self.stack.take()),
            branch: said.branch.or(self.branch.take()),
            read_at_ms: said.read_at_ms,
        };
        *self = now;
    }
}

impl LinkedItem {
    /// Take out how it stands. The rest is what a chat's metadata holds: what
    /// names the item, with the title a person or an agent gave it.
    pub(super) fn take_standing(&mut self, title: bool, read_at_ms: i64) -> Option<Standing> {
        let standing = Standing {
            title: if title { self.title.take() } else { None },
            state: self.state.take(),
            checks: self.checks.take(),
            stack: self.stack.take(),
            branch: self.branch.take(),
            read_at_ms,
        };
        (!standing.says_nothing()).then_some(standing)
    }

    /// Whether it says more than its names: an entry of the metadata as an
    /// earlier version wrote it. A title alone was given by hand, since who
    /// reads an item always says its state.
    pub(super) fn is_read(&self) -> bool {
        self.state.is_some()
            || self.checks.is_some()
            || self.stack.is_some()
            || self.branch.is_some()
    }

    /// This item of the metadata with how it stands.
    pub(super) fn standing_as(&self, standing: Option<&Standing>) -> Self {
        let mut item = self.clone();
        if let Some(standing) = standing.cloned() {
            item.title = standing.title.or(item.title);
            item.state = standing.state;
            item.checks = standing.checks;
            item.stack = standing.stack;
            item.branch = standing.branch;
        }
        item
    }
}

// ── the record ──

pub(super) type Standings = BTreeMap<String, Standing>;

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Row {
    pub(super) session_id: String,
    /// By item id. One this version can't read is asked for again.
    pub(super) items: BTreeMap<String, Value>,
}

impl Row {
    /// An empty one when there is none, or none this version can read.
    pub(super) fn read(value: Value) -> Self {
        serde_json::from_value(value).unwrap_or_default()
    }

    pub(super) fn standings(self) -> Standings {
        let items = self.items.into_iter();
        items
            .filter_map(|(id, said)| Some((id, serde_json::from_value(said).ok()?)))
            .collect()
    }
}

impl Links {
    /// Put in what the record has of the items. It is newer than what an
    /// earlier version left in the metadata.
    pub(super) fn with_record(mut self, kept: Standings) -> Self {
        for (id, standing) in &kept {
            if self.items.iter().any(|item| item.id == *id) {
                self.standings.insert(id.clone(), standing.clone());
            }
        }
        self.kept = kept;
        self
    }

    /// Everything linked, with how it stands.
    pub(super) fn whole(&self) -> Vec<LinkedItem> {
        let whole = |item: &LinkedItem| item.standing_as(self.standings.get(&item.id));
        self.items.iter().map(whole).collect()
    }

    /// The items that somebody who read `before` has to read again.
    pub(super) fn changed_since(&self, before: &Self) -> Vec<String> {
        let now_and_before = || self.items.iter().chain(&before.items);
        let stands_otherwise = |id: &String| match (self.kept.get(id), self.standings.get(id)) {
            (Some(kept), Some(now)) => !now.says_the_same(kept),
            (kept, now) => kept.is_some() || now.is_some(),
        };
        // One that is the same in both is there twice.
        let named_otherwise =
            |item: &LinkedItem| now_and_before().filter(|other| *other == item).count() < 2;
        let changed: BTreeSet<&String> = now_and_before()
            .filter(|item| stands_otherwise(&item.id) || named_otherwise(item))
            .map(|item| &item.id)
            .collect();
        changed.into_iter().cloned().collect()
    }

    /// Store how the items of `chat` stand, when that isn't what the record
    /// has.
    pub(super) async fn record(&mut self, deps: &Deps, chat: &str) -> Result<(), HarnessError> {
        if self.standings != self.kept {
            store(deps, chat, &self.standings).await?;
            self.kept = self.standings.clone();
        }
        Ok(())
    }
}

/// The links of `chat`, whose metadata is `metadata`, with how they stand.
pub(super) async fn load(
    deps: &Deps,
    chat: &str,
    metadata: &Map<String, Value>,
) -> Result<Links, HarnessError> {
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let row = crate::state::state_get(&deps.iii, SCOPE, chat, timeout_ms).await?;
    let kept = Row::read(row).standings();
    Ok(Links::read(metadata).with_record(kept))
}

pub(super) async fn store(
    deps: &Deps,
    chat: &str,
    standings: &Standings,
) -> Result<(), HarnessError> {
    if standings.is_empty() {
        return forget(deps, chat).await;
    }
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let row = json!({ "session_id": chat, "items": standings });
    let stored = crate::state::state_set(&deps.iii, SCOPE, chat, row, timeout_ms).await;
    // Also when it failed: a write that timed out can have landed.
    deps.linked_branches.outdate();
    stored
}

/// Drop the record of `chat`: nothing says how its items stand any more.
async fn forget(deps: &Deps, chat: &str) -> Result<(), HarnessError> {
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let row = crate::state::state_get(&deps.iii, SCOPE, chat, timeout_ms).await?;
    // The delete is a compare-and-set write: an absent key would get a null row.
    if row.is_null() {
        return Ok(());
    }
    let dropped = crate::state::state_delete(&deps.iii, SCOPE, chat, timeout_ms).await;
    deps.linked_branches.outdate();
    dropped
}

/// `session_id` was deleted: so is its record, once whoever changes it now is
/// done.
pub(crate) async fn purge(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let _guard = super::hold_own(deps, session_id).await;
    forget(deps, session_id).await
}

// ── an earlier version's ──

/// An earlier version kept how items stand in the metadata, where a side chat
/// has a copy of it. Move it to the record, once, at the start. A chat this
/// doesn't reach is moved when its links change or are read next.
pub async fn move_out_of_metadata(deps: &Deps) {
    let chats = match deps.session().await.list_summaries(None).await {
        Ok(chats) => chats,
        Err(error) => {
            tracing::debug!(%error, "could not look for linked items as an earlier version kept them");
            return;
        }
    };
    let mut moved = 0usize;
    for chat in chats {
        let metadata = chat.metadata.unwrap_or_default();
        if !Links::read(&metadata).outdated {
            continue;
        }
        match move_one(deps, &chat.session_id).await {
            Ok(()) => moved += 1,
            Err(error) => {
                tracing::warn!(session_id = %chat.session_id, %error, "could not move how a chat's linked items stand");
            }
        }
    }
    if moved > 0 {
        tracing::info!(
            moved,
            "how linked items stand moved out of the chats' metadata"
        );
    }
}

async fn move_one(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    // Fails for a side chat whose conversation is gone.
    let held = hold(deps, session_id).await.ok();
    if held.as_ref().is_some_and(|(_, chat, _)| chat == session_id) {
        drop(held);
        return change(deps, session_id, |_, _| Ok(())).await.map(drop);
    }
    // A copy, which nobody reads. `held` keeps it one: a side chat gets links
    // of its own while its conversation's are held.
    let session = deps.session().await;
    let Some(metadata) = session.metadata_of(session_id).await? else {
        return Ok(());
    };
    let copy = Links::read(&metadata);
    match copy.patch(&copy) {
        Some(patch) => session.merge_meta(session_id, &patch).await.map(drop),
        None => Ok(()),
    }
}

// ── many chats ──

pub async fn standing(deps: &Deps, req: StandingRequest) -> Result<StandingResponse, HarnessError> {
    if !(1..=MAX_CHATS).contains(&req.session_ids.len()) {
        return Err(HarnessError::InvalidRequest(format!(
            "`session_ids` takes 1 to {MAX_CHATS} chats"
        )));
    }
    let mut named = BTreeSet::new();
    let mut chats = req.session_ids;
    chats.retain(|id| named.insert(id.clone()));
    // An agent has one chat.
    if let Some(agent) = CallingAgent::now(deps).await {
        let own = match holder(deps, agent.session_id()).await {
            Ok((chat, _)) => Some(chat),
            Err(HarnessError::InvalidRequest(_)) => None,
            Err(error) => return Err(error),
        };
        chats.retain(|id| own.as_ref() == Some(id));
    }
    let mut rows: BTreeMap<String, Row> = rows(deps)
        .await?
        .into_iter()
        .map(|row| (row.session_id.clone(), row))
        .collect();
    let asked: Vec<(String, Row)> = chats
        .into_iter()
        .filter_map(|chat| rows.remove_entry(&chat))
        .collect();
    let answers: Vec<_> = futures_util::stream::iter(asked)
        .map(|(chat, row)| of_chat(deps, chat, row.standings()))
        .buffered(AT_ONCE)
        .collect()
        .await;
    // One that could not be read is no chat that is gone: whoever asked keeps
    // what it had and asks again.
    let sessions = answers.into_iter().filter_map(Result::transpose);
    Ok(StandingResponse {
        sessions: sessions.collect::<Result<_, _>>()?,
    })
}

/// The records of all chats, with one call: most chats have none.
pub(super) async fn rows(deps: &Deps) -> Result<Vec<Row>, HarnessError> {
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let rows = crate::state::state_list(&deps.iii, SCOPE, timeout_ms).await?;
    Ok(crate::state::parse_list(&rows))
}

/// What `session_id` links to, as its metadata has it; `None` when it is gone or
/// a side chat, which has only a copy.
pub(super) async fn links_of(deps: &Deps, session_id: &str) -> Result<Option<Links>, HarnessError> {
    let metadata = deps.session().await.metadata_of(session_id).await?;
    let own = metadata.filter(|metadata| !metadata.contains_key(SIDE_CHAT_OF));
    Ok(own.map(|metadata| Links::read(&metadata)))
}

/// The answer for one chat; `None` when there is nothing to say.
async fn of_chat(
    deps: &Deps,
    session_id: String,
    kept: Standings,
) -> Result<Option<ChatStanding>, HarnessError> {
    let Some(links) = links_of(deps, &session_id).await? else {
        return Ok(None);
    };
    let links = links.with_record(kept);
    let told = seen::by_caller(deps, links.whole()).await;
    let items: Vec<_> = told
        .into_iter()
        .filter(LinkedItem::says_more)
        .filter_map(|item| {
            let standing = links.standings.get(&item.id)?.clone();
            Some(ItemStanding {
                id: item.id,
                standing,
            })
        })
        .collect();
    Ok((!items.is_empty()).then_some(ChatStanding { session_id, items }))
}

impl LinksChangedEvent {
    pub(super) fn new(chat: &str, item_ids: Vec<String>) -> Self {
        Self {
            event_id: uuid::Uuid::new_v4().to_string(),
            session_id: chat.to_string(),
            item_ids,
            timestamp: AgentMessage::now_ms(),
        }
    }

    pub(super) async fn announce(&self, deps: &Deps) {
        crate::events::emit_void(&deps.iii, ON_CHANGED_ID, json!(self)).await;
    }
}
