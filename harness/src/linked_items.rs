//! What a chat is linked to: pull requests, issues, tickets, or anything a
//! worker names. `harness::link` and `harness::unlink` write,
//! `harness::links` reads one chat's, `harness::linked-chats` answers the
//! other way round.
//!
//! The links are one key of the root session's metadata ([`LINKED_ITEMS_KEY`]),
//! so `session::list` and `session::on-meta-updated` carry them and a list of
//! chats shows them without a read per chat. A sub-agent's links belong to its
//! root, a side chat's to its conversation. A second key ([`UNLINKED_KEY`])
//! remembers what the person took off, so nothing automatic brings it back.
//!
//! A pull request the chat's agents open is linked by itself ([`created`]),
//! and so is one of the branch the chat works on ([`branch`]).
//! How an item stands is asked of the worker it belongs to ([`refresh`]), and
//! an agent is told what it could ask itself ([`seen`]).
//!
//! `harness::link-card` stays what it is: the one kanban card a run works on.

pub mod branch;
pub mod created;
mod ended;
mod item;
mod recognise;
pub mod refresh;
mod seen;
mod shell;

#[cfg(test)]
mod tests;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::clients::session::MetaPatch;
use crate::deps::Deps;
use crate::description::one_line;
use crate::error::HarnessError;
use crate::locks::LockGuard;
use crate::side_chat::SIDE_CHAT_OF;
use crate::types::message::AgentMessage;

pub use item::{
    ISSUE, ItemChecks, ItemStack, ItemState, LinkItemInput, LinkSource, LinkedItem, PULL_REQUEST,
    StateCategory,
};

pub const LINK_ID: &str = "harness::link";
pub const LINK_DESC: &str = "Link pull requests, issues or tickets to a chat. An address of GitHub, GitLab, Bitbucket, Forgejo, Gitea, Jira or Linear is enough \
     ({ items: [{ url }] }); for anything else name kind, provider and key too. iii's own agents \
     link their own chat, a sub-agent the chat it works for; an agent of another harness names it \
     as session_id. Linking an item again updates its title, state, \
     checks and stack.";
pub const UNLINK_ID: &str = "harness::unlink";
pub const UNLINK_DESC: &str = "Take items off a chat, each by its id or its address. What was unlinked is not linked \
     again by itself, only when someone links it.";
pub const LINKS_ID: &str = "harness::links";
pub const LINKS_DESC: &str =
    "The pull requests, issues and tickets linked to a chat, in the order they were linked.";
pub const LINKED_CHATS_ID: &str = "harness::linked-chats";
pub const LINKED_CHATS_DESC: &str = "The chats one pull request, issue or ticket is linked to, by its id or its address, the \
     most recently active first.";

/// Session metadata: what the chat is linked to, a list of [`LinkedItem`].
pub const LINKED_ITEMS_KEY: &str = "linked_items";
/// Session metadata: ids of items taken off the chat, oldest first.
pub const UNLINKED_KEY: &str = "unlinked_items";

/// Every session event carries the metadata, so the list stays small.
pub const MAX_ITEMS: usize = 100;
/// All of them together, as JSON. A usual one has 250 to 600 bytes.
const MAX_BYTES: usize = 65_536;
const MAX_UNLINKED: usize = 200;
const MAX_UNLINKED_BYTES: usize = 16_384;
const MAX_PER_CALL: usize = 50;
/// Side chats within side chats, at most.
const MAX_SIDE_CHATS: usize = 16;

// ── wire shapes ──

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LinkRequest {
    /// Any chat of the tree. The harness fills it in for an agent of its own;
    /// every other caller names it.
    #[serde(default)]
    pub session_id: String,
    /// 1 to 50 items.
    pub items: Vec<LinkItemInput>,
    #[serde(default)]
    pub source: LinkSource,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct LinkResponse {
    /// The chat that holds the links: the root of the tree.
    pub session_id: String,
    /// Everything linked to it now.
    pub items: Vec<LinkedItem>,
    /// Ids left out because somebody had unlinked them (`created` and
    /// `branch` only).
    pub skipped: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UnlinkRequest {
    /// As in `harness::link`.
    #[serde(default)]
    pub session_id: String,
    /// 1 to 50 items, each by its id or its address.
    pub items: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LinksRequest {
    /// As in `harness::link`.
    #[serde(default)]
    pub session_id: String,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct LinksResponse {
    /// The chat that holds the links: the root of the tree.
    pub session_id: String,
    pub items: Vec<LinkedItem>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LinkedChatsRequest {
    /// The item's id or its address.
    pub item: String,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct LinkedChat {
    /// The id of the item linked there. Items a worker named itself can share
    /// an address, so an address can find more than one.
    pub item: String,
    pub session_id: String,
    pub title: String,
    /// The chat's status, as `session::list` gives it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    pub archived: bool,
    pub updated_at_ms: i64,
    pub source: LinkSource,
    pub linked_at_ms: i64,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct LinkedChatsResponse {
    /// The item's id.
    pub item: String,
    pub chats: Vec<LinkedChat>,
}

// ── the record ──

/// A chat's links as its metadata holds them.
#[derive(Debug, Clone, Default, PartialEq)]
struct Links {
    items: Vec<LinkedItem>,
    /// Entries this version can't read, a newer one's say: written back as
    /// they are.
    unread: Vec<Value>,
    unlinked: Vec<String>,
}

impl Links {
    fn read(metadata: &Map<String, Value>) -> Self {
        let entries = |key| {
            metadata
                .get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        };
        let mut links = Self::default();
        for entry in entries(LINKED_ITEMS_KEY) {
            match LinkedItem::deserialize(entry) {
                Ok(item) => links.items.push(item),
                Err(_) => links.unread.push(entry.clone()),
            }
        }
        links.unlinked = entries(UNLINKED_KEY)
            .filter_map(|id| id.as_str().map(str::to_string))
            .collect();
        links
    }

    /// Everything linked, as the metadata holds it.
    fn stored(&self) -> Vec<Value> {
        let items = self.items.iter().map(|item| json!(item));
        items.chain(self.unread.iter().cloned()).collect()
    }

    /// Whether a chat may hold all of it.
    fn fits(&self) -> bool {
        let stored = self.stored();
        stored.len() <= MAX_ITEMS && json!(stored).to_string().len() <= MAX_BYTES
    }

    /// Link `items`; the ids left out because they were unlinked.
    fn link(&mut self, items: Vec<LinkedItem>) -> Result<Vec<String>, HarnessError> {
        let mut skipped = Vec::new();
        for item in items {
            self.unread.retain(|entry| entry["id"] != item.id.as_str());
            if item.source.is_automatic() && self.unlinked.contains(&item.id) {
                if !skipped.contains(&item.id) {
                    skipped.push(item.id);
                }
                continue;
            }
            self.unlinked.retain(|id| *id != item.id);
            match self.items.iter_mut().find(|known| known.id == item.id) {
                // What this call doesn't say stays as it was read last.
                Some(known) => {
                    known.title = item.title.or(known.title.take());
                    known.state = item.state.or(known.state.take());
                    known.checks = item.checks.or(known.checks);
                    known.stack = item.stack.or(known.stack.take());
                }
                None => self.items.push(item),
            }
        }
        if !self.fits() {
            return Err(HarnessError::InvalidRequest(format!(
                "a chat links at most {MAX_ITEMS} items of {MAX_BYTES} bytes together: unlink some first"
            )));
        }
        Ok(skipped)
    }

    fn unlink(&mut self, id: String) {
        self.items.retain(|item| item.id != id);
        self.unread.retain(|entry| entry["id"] != id.as_str());
        self.unlinked.retain(|known| *known != id);
        self.unlinked.push(id);
        while self.unlinked.len() > MAX_UNLINKED
            || self.unlinked.iter().map(String::len).sum::<usize>() > MAX_UNLINKED_BYTES
        {
            self.unlinked.remove(0);
        }
    }

    /// The write that turns `before` into this; `None` when nothing changed.
    fn patch(&self, before: &Self) -> Option<MetaPatch> {
        if self == before {
            return None;
        }
        // Not activity: a link must not move the chat to the top of the list.
        let mut patch = MetaPatch::default().quiet();
        for (key, value, empty) in [
            (
                LINKED_ITEMS_KEY,
                json!(self.stored()),
                self.items.is_empty() && self.unread.is_empty(),
            ),
            (UNLINKED_KEY, json!(self.unlinked), self.unlinked.is_empty()),
        ] {
            if empty {
                patch.unset.push(key.into());
            } else {
                patch.set.insert(key.into(), value);
            }
        }
        Some(patch)
    }
}

/// The id `named` stands for: an id as it is, or an address.
fn id_of(named: &str, links: &[LinkedItem]) -> Result<String, HarnessError> {
    let named = named.trim();
    let page = item::page(named).ok();
    if let Some(item) = links
        .iter()
        .find(|item| item.id == named || page.as_ref().is_some_and(|page| item.is_at(page)))
    {
        return Ok(item.id.clone());
    }
    if named.starts_with("https://") || named.starts_with("http://") {
        let input = LinkItemInput {
            url: Some(named.into()),
            ..LinkItemInput::default()
        };
        return input.into_item(LinkSource::Manual, 0).map(|item| item.id);
    }
    // `kind:host/scope#key`, spelled any way.
    match named.split_once(':') {
        Some((kind, rest))
            if !kind.is_empty()
                && rest.contains('#')
                && item::is_short(named)
                && !named.chars().any(char::is_control) =>
        {
            Ok(named.to_lowercase())
        }
        _ => Err(HarnessError::InvalidRequest(format!(
            "`{}` is neither an item's id nor its address",
            one_line(named, 100)
        ))),
    }
}

// ── which chat ──

/// An agent's `harness::link` arguments: whatever it says, the agent linked.
pub fn as_the_agents(mut arguments: Value) -> Value {
    if let Some(map) = arguments.as_object_mut() {
        map.insert("source".into(), json!(LinkSource::Agent));
    }
    arguments
}

/// The chat that holds the links of `named`: the root of its tree, or the
/// conversation of a side chat; with its metadata.
pub(crate) async fn holder(
    deps: &Deps,
    named: &str,
) -> Result<(String, Map<String, Value>), HarnessError> {
    let mut session_id = named.trim().to_string();
    if session_id.is_empty() {
        return Err(HarnessError::InvalidRequest(
            "name the chat's `session_id`".into(),
        ));
    }
    let session = deps.session().await;
    // Sub-agents have side chats and side chats sub-agents: up both ways,
    // and never forever.
    for _ in 0..MAX_SIDE_CHATS {
        let root = crate::functions::metrics::resolve_root(deps, &session_id).await?;
        let metadata = session.metadata_of(&root).await?.ok_or_else(|| {
            HarnessError::InvalidRequest(format!("session `{root}` does not exist"))
        })?;
        match metadata.get(SIDE_CHAT_OF).and_then(Value::as_str) {
            Some(conversation) if !conversation.is_empty() => {
                session_id = conversation.to_string();
            }
            _ => return Ok((root, metadata)),
        }
    }
    Err(HarnessError::InvalidRequest(format!(
        "session `{session_id}` has no conversation above its side chats"
    )))
}

/// [`holder`], held: until the guard goes, nobody else changes these links, and
/// no side chat that has its links here gets its own (`side_chat::keep`). The
/// lock is of this module's own: an agent's call runs while its turn holds the
/// session's.
pub(crate) async fn hold(
    deps: &Deps,
    named: &str,
) -> Result<(LockGuard, String, Map<String, Value>), HarnessError> {
    let (mut session_id, _) = holder(deps, named).await?;
    loop {
        let guard = deps
            .locks
            .guard(&format!("linked-items:{session_id}"))
            .await;
        // Kept while this waited, a side chat holds its links itself now.
        let (now, metadata) = holder(deps, named).await?;
        if now == session_id {
            return Ok((guard, session_id, metadata));
        }
        session_id = now;
    }
}

/// Change a chat's links: read, change and write while they are held, so two
/// calls at once both land. `apply` gets the chat that holds them.
async fn change<T>(
    deps: &Deps,
    named: &str,
    apply: impl FnOnce(&str, &mut Links) -> Result<T, HarnessError>,
) -> Result<(String, Vec<LinkedItem>, T), HarnessError> {
    let (_guard, session_id, metadata) = hold(deps, named).await?;
    let before = Links::read(&metadata);
    let mut links = before.clone();
    let out = apply(&session_id, &mut links)?;
    if let Some(patch) = links.patch(&before) {
        let session = deps.session().await;
        session.merge_meta(&session_id, &patch).await?;
    }
    Ok((session_id, links.items, out))
}

fn check_count(count: usize) -> Result<(), HarnessError> {
    if (1..=MAX_PER_CALL).contains(&count) {
        return Ok(());
    }
    Err(HarnessError::InvalidRequest(format!(
        "`items` takes 1 to {MAX_PER_CALL} items"
    )))
}

// ── the functions ──

pub async fn link(deps: &Deps, req: LinkRequest) -> Result<LinkResponse, HarnessError> {
    check_count(req.items.len())?;
    let now = AgentMessage::now_ms();
    let items = req
        .items
        .into_iter()
        .map(|item| item.into_item(req.source, now))
        .collect::<Result<Vec<_>, _>>()?;
    let (session_id, items, skipped) = change(deps, &req.session_id, |chat, links| {
        // Also when that changes nothing: what is read now was asked for before.
        let ids = items.iter().map(|item| item.id.as_str());
        deps.linked_readings.outdate(chat, ids);
        links.link(items)
    })
    .await?;
    refresh::soon(deps, &session_id);
    Ok(LinkResponse {
        session_id,
        items: seen::by_caller(deps, items).await,
        skipped,
    })
}

pub async fn unlink(deps: &Deps, req: UnlinkRequest) -> Result<LinksResponse, HarnessError> {
    check_count(req.items.len())?;
    let (session_id, items, ()) = change(deps, &req.session_id, |_, links| {
        // All of them first: an address may only be readable by the item it
        // belongs to, and two of them can be of one item.
        let ids = req.items.iter().map(|named| id_of(named, &links.items));
        for id in ids.collect::<Result<Vec<_>, _>>()? {
            links.unlink(id);
        }
        Ok(())
    })
    .await?;
    Ok(LinksResponse {
        session_id,
        items: seen::by_caller(deps, items).await,
    })
}

pub async fn links(deps: &Deps, req: LinksRequest) -> Result<LinksResponse, HarnessError> {
    let (session_id, metadata) = holder(deps, &req.session_id).await?;
    Ok(LinksResponse {
        session_id,
        items: seen::by_caller(deps, Links::read(&metadata).items).await,
    })
}

pub async fn linked_chats(
    deps: &Deps,
    req: LinkedChatsRequest,
) -> Result<LinkedChatsResponse, HarnessError> {
    let named = req.item.trim();
    // An address alone doesn't name every item: one linked by its kind and
    // key is found by the address it was linked with, and one whose caller
    // named the service by what that service reads in the address.
    let id = id_of(named, &[]);
    let page = item::page(named).ok();
    let wanted = |item: &LinkedItem| {
        id.as_ref().is_ok_and(|id| *id == item.id)
            || page.as_ref().is_some_and(|page| item.is_at(page))
    };
    let mut found = None;
    let mut chats: Vec<LinkedChat> = Vec::new();
    for chat in deps.session().await.list_summaries(None).await? {
        let Some(metadata) = chat.metadata.as_ref() else {
            continue;
        };
        // A side chat carries a copy of its conversation's metadata.
        if metadata.contains_key(SIDE_CHAT_OF) {
            continue;
        }
        let Some(link) = Links::read(metadata).items.into_iter().find(&wanted) else {
            continue;
        };
        found.get_or_insert_with(|| link.id.clone());
        chats.push(LinkedChat {
            item: link.id,
            archived: metadata.contains_key("archived_at"),
            session_id: chat.session_id,
            title: chat.title,
            status: chat.status,
            updated_at_ms: chat.updated_at,
            source: link.source,
            linked_at_ms: link.linked_at_ms,
        });
    }
    chats.sort_by_key(|chat| std::cmp::Reverse(chat.updated_at_ms));
    let item = found.or(id.ok()).ok_or_else(|| {
        HarnessError::InvalidRequest(format!(
            "`{}` is linked to no chat, and names no pull request or issue by itself",
            one_line(named, 100)
        ))
    })?;
    Ok(LinkedChatsResponse { item, chats })
}
