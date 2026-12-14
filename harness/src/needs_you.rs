//! The Needs-you index (permission-requests §8, D21): everything that waits
//! on a person, across every session of this harness, in one list the apps
//! count and notify from.
//!
//! - **Asks.** An open (or `answering`) question card is an item: a
//!   `permission`, `trust` or `terminal` card by its v2 object, any other a
//!   `question`. An answered card whose answer the worker's agent did not
//!   take (`relay.state: failed`) is a `relay_failed` item.
//! - **Approvals.** A call approval-gate holds for a person is an `approval`
//!   item from `approval::on-pending-created` until
//!   `approval::on-pending-resolved` ([`approvals`]).
//!
//! The index lives in memory: rebuilt at boot from the ask store and
//! `approval::list-pending`, kept by a note after every ask entry write and
//! by the gate's events, reconciled with the gate on every engine worker
//! change and every minute. Each change bumps one revision counter, seeded
//! with the clock or past the high-water mark kept in state (whichever is
//! higher) so it keeps growing across restarts, and calls
//! `harness::on-needs-you` with the item id, its root session and the
//! revision; consumers read `harness::needs-you::list`.

pub mod approvals;

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ask_store::{AskState, Entry, RelayState};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::events::{NeedsYouEvent, NeedsYouOp};
use crate::locks::SessionLocks;
use crate::types::message::AgentMessage;

pub const LIST_ID: &str = "harness::needs-you::list";
pub const LIST_DESC: &str = "Internal: what waits on a person across every session of this \
     harness, for the apps' Needs-you counts, rows and notifications: open question cards \
     (permission, question, trust, terminal), answers a worker's agent did not take \
     (relay_failed) and calls approval-gate holds (approval). Filter by root_session_id or \
     session_id; items are ordered by since_ms. harness::on-needs-you says when to read it again.";

/// The id prefix of an ask's item; a `relay_failed` item shares it.
const ASK_PREFIX: &str = "ny_q_";
/// The id prefix of an approval's item.
const APPROVAL_PREFIX: &str = "ny_a_";
/// How deep a session tree's root is looked for.
const MAX_TREE_DEPTH: usize = 64;
/// The risk marks that make a request high risk whatever level the
/// provider wrote (permission-requests D19).
pub const HIGH_RISK_MARKS: [&str; 5] = [
    "outside_project",
    "others_content",
    "network",
    "folder_trust",
    "fresh_clone",
];
/// Where the revision's high-water mark is kept, so a restarted harness
/// counts on past it.
pub const REVISION_SCOPE: &str = "harness_needs_you";
const REVISION_KEY: &str = "revision";
/// How far ahead of the revision the kept high-water mark runs: one write
/// per this many changes, at most, and never a revision past what is kept
/// unless a write fails.
const REVISION_RESERVE: u64 = 1_000;

/// What waits on the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Permission,
    Question,
    Trust,
    Terminal,
    RelayFailed,
    Approval,
}

/// Whether a notification may carry actions (`normal`) or the person must
/// open the card (`high`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    Normal,
    High,
}

/// The card or held call an item stands for.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct ItemRef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_call_id: Option<String>,
}

/// The sub-agent that asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Subagent {
    pub session_id: String,
    pub name: String,
}

/// A complete call a notification action runs (the app adds `by`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct QuickCall {
    pub function_id: String,
    pub payload: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Quick {
    pub allow: QuickCall,
    pub deny: QuickCall,
}

/// One thing that waits on the person (permission-requests §8.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Item {
    /// `ny_q_<n>_<session_id>.<question_id>` for a card and
    /// `ny_a_<n>_<session_id>.<function_call_id>` for a held call, `<n>`
    /// being the session id's length in bytes: no two items share an id.
    pub id: String,
    /// The index revision of this item's last change.
    pub revision: u64,
    pub kind: ItemKind,
    pub session_id: String,
    pub root_session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    #[serde(rename = "ref")]
    pub reference: ItemRef,
    /// Since when it waits (epoch ms).
    pub since_ms: i64,
    /// The harness the session runs in (`iii`, `claude-code`, …).
    pub harness: String,
    /// The conversation's (root session's) title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub summary: String,
    pub risk: Risk,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<Subagent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quick: Option<Quick>,
}

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ListRequest {
    /// Only the items of this conversation tree.
    #[serde(default)]
    pub root_session_id: Option<String>,
    /// Only the items of this session.
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ListResponse {
    pub items: Vec<Item>,
    /// The index's counter: compare it with the `revision` of
    /// `harness::on-needs-you`.
    pub revision: u64,
}

/// An item before its tree and revision are known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Draft {
    pub id: String,
    pub kind: ItemKind,
    pub session_id: String,
    pub reference: ItemRef,
    pub since_ms: i64,
    /// The worker namespace an ask's answer goes to, when the session's
    /// stored harness is unknown.
    pub harness_hint: Option<String>,
    /// The asking session's own title, when the source carries it.
    pub session_title: Option<String>,
    pub summary: String,
    pub risk: Risk,
    pub subagent: Option<Subagent>,
    pub quick: Option<Quick>,
}

/// Where a session sits in its conversation tree.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Tree {
    pub root_session_id: String,
    pub parent_session_id: Option<String>,
    /// The root session's title.
    pub title: Option<String>,
    /// The session's own title (a sub-agent's name).
    pub name: Option<String>,
    /// The session's stored harness.
    pub harness: Option<String>,
    /// Every session lookup it took answered. A tree some lookup failed
    /// for is a fallback: never kept, looked up again on the next write.
    pub known: bool,
}

/// `<prefix><n>_<session_id>.<reference>`: the session id's length makes
/// the split unambiguous whatever either id contains.
fn item_id(prefix: &str, session_id: &str, reference: &str) -> String {
    format!("{prefix}{}_{session_id}.{reference}", session_id.len())
}

pub(crate) fn ask_item_id(session_id: &str, question_id: &str) -> String {
    item_id(ASK_PREFIX, session_id, question_id)
}

pub(crate) fn approval_item_id(session_id: &str, function_call_id: &str) -> String {
    item_id(APPROVAL_PREFIX, session_id, function_call_id)
}

fn is_approval_id(id: &str) -> bool {
    id.starts_with(APPROVAL_PREFIX)
}

/// The string at `path` in a v2 object.
fn text<'a>(object: &'a serde_json::Map<String, Value>, path: &[&str]) -> Option<&'a str> {
    let (last, parents) = path.split_last()?;
    let mut at = object;
    for key in parents {
        at = at.get(*key)?.as_object()?;
    }
    at.get(*last)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// A permission card's risk: `normal` only when its provider says so and
/// none of its marks is one of [`HIGH_RISK_MARKS`]; anything else, an
/// unknown or missing level included, is `high`.
pub(crate) fn permission_risk(permission: &serde_json::Map<String, Value>) -> Risk {
    let marked = permission
        .get("risk")
        .and_then(|risk| risk.get("marks"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|mark| mark.as_str().or_else(|| mark.get("mark")?.as_str()))
        .any(|mark| HIGH_RISK_MARKS.contains(&mark));
    if text(permission, &["risk", "level"]) == Some("normal") && !marked {
        Risk::Normal
    } else {
        Risk::High
    }
}

/// The quick answers of an open, normal-risk permission card with one
/// single-select question: the labels its `allow_once` and `deny` choices
/// carry, when the question offers both. None once the answer is reserved
/// (`answering`): the card takes no second answer.
fn permission_quick(entry: &Entry, permission: &serde_json::Map<String, Value>) -> Option<Quick> {
    if !entry.is_open() || permission_risk(permission) != Risk::Normal {
        return None;
    }
    let [question] = entry.questions.as_slice() else {
        return None;
    };
    // A scalar `choice` answers a single-select question only.
    if question.multi_select {
        return None;
    }
    let label = |kind: &str| -> Option<String> {
        permission
            .get("choices")?
            .as_array()?
            .iter()
            .find(|choice| choice.get("kind").and_then(Value::as_str) == Some(kind))?
            .get("label")?
            .as_str()
            .filter(|label| question.options.iter().any(|o| o.label == *label))
            .map(str::to_owned)
    };
    let call = |choice: String| QuickCall {
        function_id: crate::ask_store::ANSWER_ID.into(),
        payload: json!({
            "session_id": entry.session_id,
            "question_id": entry.question_id,
            "answers": [{"header": question.header, "choice": choice}],
            "dismissed": false,
        }),
    };
    Some(Quick {
        allow: call(label("allow_once")?),
        deny: call(label("deny")?),
    })
}

/// The item an ask entry stands for, if any: an open or answering card, or
/// an answer its worker's agent did not take. `agent` is what the person
/// calls the worker's agent (its catalogue name), when known.
pub(crate) fn ask_draft(entry: &Entry, agent: Option<&str>) -> Option<Draft> {
    let relay_failed = entry
        .relay
        .as_ref()
        .is_some_and(|relay| relay.state == RelayState::Failed);
    let waiting = entry.is_open() || entry.state == AskState::Answering;
    let base = |kind, summary: String, risk, since_ms| Draft {
        id: ask_item_id(&entry.session_id, &entry.question_id),
        kind,
        session_id: entry.session_id.clone(),
        reference: ItemRef {
            question_id: Some(entry.question_id.clone()),
            function_call_id: None,
        },
        since_ms,
        harness_hint: entry.deliver_to.clone(),
        session_title: None,
        summary,
        risk,
        subagent: None,
        quick: None,
    };
    if relay_failed && matches!(entry.state, AskState::Answering | AskState::Answered) {
        let at = entry.relay.as_ref().map_or(entry.asked_at, |r| r.at_ms);
        let who = agent.unwrap_or("The agent");
        return Some(base(
            ItemKind::RelayFailed,
            format!("{who} didn't take your answer"),
            Risk::Normal,
            at,
        ));
    }
    if !waiting {
        return None;
    }
    let card = &entry.card;
    if card.terminal.is_some() {
        return Some(base(
            ItemKind::Terminal,
            "Needs you in the terminal".into(),
            Risk::Normal,
            entry.asked_at,
        ));
    }
    if let Some(trust) = &card.trust {
        let folder = text(trust, &["display"])
            .or_else(|| text(trust, &["path"]))
            .unwrap_or("this folder");
        return Some(base(
            ItemKind::Trust,
            format!("Trust {folder}"),
            Risk::High,
            entry.asked_at,
        ));
    }
    let lead = entry
        .questions
        .first()
        .map(|q| crate::ask_store::question_lead(&q.question))
        .unwrap_or_default();
    if let Some(permission) = &card.permission {
        let risk = permission_risk(permission);
        let summary = text(permission, &["plain"]).map_or(lead, str::to_owned);
        let subagent = permission
            .get("subagent")
            .and_then(|s| serde_json::from_value::<Subagent>(s.clone()).ok());
        return Some(Draft {
            subagent,
            quick: permission_quick(entry, permission),
            ..base(ItemKind::Permission, summary, risk, entry.asked_at)
        });
    }
    Some(base(ItemKind::Question, lead, Risk::Normal, entry.asked_at))
}

/// The item a held call of approval-gate stands for. `None` for a record
/// already allowed and resuming (`approved`), or one without ids.
pub(crate) fn approval_draft(record: &Value) -> Option<Draft> {
    let session_id = record.get("session_id")?.as_str()?.to_owned();
    let function_call_id = record.get("function_call_id")?.as_str()?.to_owned();
    if record.get("approved").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let function_id = record
        .get("function_id")
        .and_then(Value::as_str)
        .unwrap_or("a function");
    let summary = match record
        .get("access_request")
        .and_then(|a| a.get("requested_root"))
        .and_then(Value::as_str)
    {
        Some(root) if record.get("kind").and_then(Value::as_str) == Some("filesystem_access") => {
            format!("Allow access to {root}")
        }
        _ => format!("Call {function_id}"),
    };
    // The gate marks no call ordinary today: every held call is high risk,
    // so its notification carries no actions (permission-requests D41).
    let ordinary = record.get("ordinary").and_then(Value::as_bool) == Some(true);
    // The namespace the held call targets: the gate refuses to allow a
    // call held in another namespace without it.
    let namespace = record
        .get("namespace")
        .and_then(Value::as_str)
        .filter(|ns| !ns.is_empty());
    let quick = ordinary.then(|| {
        let call = |decision: &str| {
            let mut payload = json!({
                "session_id": session_id,
                "function_call_id": function_call_id,
                "decision": decision,
            });
            if let Some(namespace) = namespace {
                payload["namespace"] = json!(namespace);
            }
            QuickCall {
                function_id: approvals::RESOLVE_FN.into(),
                payload,
            }
        };
        Quick {
            allow: call("allow"),
            deny: call("deny"),
        }
    });
    Some(Draft {
        id: approval_item_id(&session_id, &function_call_id),
        kind: ItemKind::Approval,
        session_id: session_id.clone(),
        reference: ItemRef {
            question_id: None,
            function_call_id: Some(function_call_id.clone()),
        },
        since_ms: record
            .get("pending_at")
            .and_then(Value::as_i64)
            .unwrap_or_else(AgentMessage::now_ms),
        harness_hint: None,
        session_title: record
            .get("session_title")
            .and_then(Value::as_str)
            .map(str::to_owned),
        summary,
        risk: if ordinary { Risk::Normal } else { Risk::High },
        subagent: None,
        quick,
    })
}

/// The item a draft becomes in its tree, with revision 0 until applied.
pub(crate) fn finish(draft: Draft, tree: &Tree) -> Item {
    let subagent = draft.subagent.or_else(|| {
        (draft.session_id != tree.root_session_id).then(|| Subagent {
            session_id: draft.session_id.clone(),
            name: tree
                .name
                .clone()
                .or(draft.session_title.clone())
                .unwrap_or_default(),
        })
    });
    Item {
        id: draft.id,
        revision: 0,
        kind: draft.kind,
        root_session_id: tree.root_session_id.clone(),
        parent_session_id: tree.parent_session_id.clone(),
        reference: draft.reference,
        since_ms: draft.since_ms,
        harness: tree
            .harness
            .clone()
            .or(draft.harness_hint)
            .unwrap_or_else(|| crate::functions::harnesses::III.into()),
        title: tree.title.clone().or_else(|| {
            (draft.session_id == tree.root_session_id)
                .then_some(draft.session_title)
                .flatten()
        }),
        session_id: draft.session_id,
        summary: draft.summary,
        risk: draft.risk,
        subagent,
        quick: draft.quick,
    }
}

/// What one `session::get` says of a session: its title, stored harness
/// and parent. `None` when the session does not exist.
async fn session_facts(
    deps: &Deps,
    session_id: &str,
) -> Result<Option<(Option<String>, Option<String>, Option<String>)>, HarnessError> {
    let response = deps
        .iii
        .call(iii_sdk::protocol::CallRequest {
            function_id: "session::get".into(),
            payload: json!({ "session_id": session_id }),
            action: None,
            timeout_ms: Some(deps.cfg().await.session_timeout_ms),
        })
        .await
        .map_err(|error| HarnessError::Dependency(format!("session::get: {error}")))?;
    if response.is_null() {
        return Ok(None);
    }
    let meta = &response["meta"];
    let string = |value: &Value| {
        value
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    Ok(Some((
        string(&meta["title"]),
        string(&meta["harness"]),
        string(&meta["metadata"]["parent_session_id"]),
    )))
}

/// Where `session_id` sits in its tree, best effort. The tree is `known`
/// only when the walk reached a session that exists and has no parent; a
/// lookup that fails, a missing session or ancestor, a cycle or a tree
/// deeper than [`MAX_TREE_DEPTH`] leaves the deepest root it got to.
pub(crate) async fn tree(deps: &Deps, session_id: &str) -> Tree {
    let mut tree = Tree {
        root_session_id: session_id.to_owned(),
        ..Tree::default()
    };
    let Ok(Some((title, harness, parent))) = session_facts(deps, session_id).await else {
        return tree;
    };
    tree.name = title.clone();
    tree.harness = harness;
    tree.parent_session_id = parent.clone();
    let mut root_title = title;
    let mut next = parent;
    let mut seen = vec![session_id.to_owned()];
    let mut complete = true;
    while let Some(id) = next.take() {
        if seen.len() > MAX_TREE_DEPTH || seen.contains(&id) {
            complete = false;
            break;
        }
        seen.push(id.clone());
        tree.root_session_id = id.clone();
        root_title = None;
        match session_facts(deps, &id).await {
            Ok(Some((title, _, parent))) => {
                root_title = title;
                next = parent;
            }
            Ok(None) | Err(_) => {
                complete = false;
                break;
            }
        }
    }
    tree.title = root_title;
    tree.known = complete;
    tree
}

/// The index, in memory. Cloned into [`Deps`].
#[derive(Clone)]
pub struct NeedsYou {
    index: Arc<Mutex<Index>>,
    /// One note per ask entry at a time, so the last note reads the last
    /// write.
    locks: SessionLocks,
    /// One write of the revision's high-water mark at a time, so the kept
    /// value only grows.
    persist: Arc<tokio::sync::Mutex<()>>,
}

struct Index {
    revision: u64,
    items: BTreeMap<String, Item>,
    /// Counts live approval events.
    generation: u64,
    /// Approval items a live event set or cleared, by its generation: a
    /// reconcile that started before leaves them alone.
    touched: HashMap<String, u64>,
    /// Approvals resolved, by when: a created event that arrives after its
    /// resolved one (delivery is unordered) sets nothing.
    resolved: HashMap<String, i64>,
    /// The trees of items, by item id, from lookups that answered.
    trees: HashMap<String, Tree>,
    /// The revision's high-water mark to keep in state, and the one kept.
    reserved: u64,
    written: u64,
}

/// How long a resolved approval keeps a late created event out.
const RESOLVED_MEMORY_MS: i64 = 10 * 60_000;

impl Default for NeedsYou {
    fn default() -> Self {
        Self::starting_at(AgentMessage::now_ms().max(0) as u64)
    }
}

impl NeedsYou {
    /// An empty index whose revision counts on from `revision`.
    pub fn starting_at(revision: u64) -> Self {
        Self {
            index: Arc::new(Mutex::new(Index {
                revision,
                items: BTreeMap::new(),
                generation: 0,
                touched: HashMap::new(),
                resolved: HashMap::new(),
                trees: HashMap::new(),
                reserved: 0,
                written: 0,
            })),
            locks: SessionLocks::new(),
            persist: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    /// Count on past `persisted`, the high-water mark a previous run kept:
    /// the revision becomes at least `persisted + 1`.
    pub(crate) fn seed(&self, persisted: u64) {
        let mut index = self.index();
        index.revision = index.revision.max(persisted.saturating_add(1));
        index.written = index.written.max(persisted);
        index.reserved = index.revision.saturating_add(REVISION_RESERVE);
    }

    /// The high-water mark to keep, when it is ahead of the one kept.
    fn unwritten(&self) -> Option<u64> {
        let index = self.index();
        (index.reserved > index.written).then_some(index.reserved)
    }

    fn written(&self, mark: u64) {
        let mut index = self.index();
        index.written = index.written.max(mark);
    }

    /// The high-water mark the index wants kept (tests).
    #[cfg(test)]
    pub(crate) fn reserved(&self) -> u64 {
        self.index().reserved
    }

    /// The tree a lookup that answered gave for item `id`.
    fn known_tree(&self, id: &str) -> Option<Tree> {
        self.index().trees.get(id).cloned()
    }

    fn remember_tree(&self, id: &str, tree: &Tree) {
        if tree.known {
            self.index().trees.insert(id.to_owned(), tree.clone());
        }
    }

    fn index(&self) -> std::sync::MutexGuard<'_, Index> {
        self.index.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn revision(&self) -> u64 {
        self.index().revision
    }

    pub(crate) fn get(&self, id: &str) -> Option<Item> {
        self.index().items.get(id).cloned()
    }

    /// The items `req` selects, by `since_ms`, and the revision.
    pub fn list(&self, req: &ListRequest) -> ListResponse {
        let index = self.index();
        let mut items: Vec<Item> = index
            .items
            .values()
            .filter(|item| {
                req.root_session_id
                    .as_ref()
                    .is_none_or(|root| *root == item.root_session_id)
                    && req
                        .session_id
                        .as_ref()
                        .is_none_or(|session| *session == item.session_id)
            })
            .cloned()
            .collect();
        items.sort_by(|a, b| a.since_ms.cmp(&b.since_ms).then_with(|| a.id.cmp(&b.id)));
        ListResponse {
            items,
            revision: index.revision,
        }
    }

    /// Set `id` to `item` (`None` clears it). The event to announce, or
    /// `None` when nothing changed.
    pub(crate) fn apply(&self, id: &str, item: Option<Item>) -> Option<NeedsYouEvent> {
        apply_locked(&mut self.index(), id, item)
    }

    /// The live approval generation a reconcile starts from.
    pub(crate) fn generation(&self) -> u64 {
        self.index().generation
    }

    /// A live `on-pending-created`: set the item unless its resolved event
    /// came first (within [`RESOLVED_MEMORY_MS`]).
    pub(crate) fn approval_created(&self, item: Item, now_ms: i64) -> Option<NeedsYouEvent> {
        let mut index = self.index();
        index.forget_resolved(now_ms);
        if index.resolved.contains_key(&item.id) {
            index.trees.remove(&item.id);
            return None;
        }
        index.generation += 1;
        let generation = index.generation;
        index.touched.insert(item.id.clone(), generation);
        let id = item.id.clone();
        apply_locked(&mut index, &id, Some(item))
    }

    /// A live `on-pending-resolved`: clear the item, and remember it.
    pub(crate) fn approval_resolved(&self, id: &str, now_ms: i64) -> Option<NeedsYouEvent> {
        let mut index = self.index();
        index.generation += 1;
        let generation = index.generation;
        index.touched.insert(id.to_owned(), generation);
        index.forget_resolved(now_ms);
        index.resolved.insert(id.to_owned(), now_ms);
        apply_locked(&mut index, id, None)
    }

    /// Make the approval items what the gate lists (`pending`, by id), except
    /// those a live event touched since `started` and those resolved within
    /// [`RESOLVED_MEMORY_MS`]. A list that is not `complete` (more pages
    /// than read) clears nothing.
    pub(crate) fn reconcile_approvals(
        &self,
        started: u64,
        pending: BTreeMap<String, Item>,
        complete: bool,
        now_ms: i64,
    ) -> Vec<NeedsYouEvent> {
        let mut index = self.index();
        index.forget_resolved(now_ms);
        let mut ids: Vec<String> = if complete {
            index
                .items
                .keys()
                .filter(|id| is_approval_id(id))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        ids.extend(pending.keys().cloned());
        ids.sort();
        ids.dedup();
        let mut events = Vec::new();
        for id in ids {
            if index.touched.get(&id).is_some_and(|at| *at > started)
                || (index.resolved.contains_key(&id) && pending.contains_key(&id))
            {
                continue;
            }
            if let Some(event) = apply_locked(&mut index, &id, pending.get(&id).cloned()) {
                events.push(event);
            }
        }
        index.touched.retain(|_, at| *at > started);
        let Index { trees, items, .. } = &mut *index;
        trees.retain(|id, _| items.contains_key(id));
        events
    }
}

impl Index {
    /// Drop the resolved approvals older than [`RESOLVED_MEMORY_MS`]: a
    /// created event or a gate listing after that is the truth again.
    fn forget_resolved(&mut self, now_ms: i64) {
        self.resolved
            .retain(|_, at| now_ms.saturating_sub(*at) < RESOLVED_MEMORY_MS);
    }

    /// The revision moved on: keep the high-water mark well ahead of it.
    fn reserve_ahead(&mut self) {
        if self.revision.saturating_add(REVISION_RESERVE / 2) > self.reserved {
            self.reserved = self.revision.saturating_add(REVISION_RESERVE);
        }
    }
}

fn apply_locked(index: &mut Index, id: &str, item: Option<Item>) -> Option<NeedsYouEvent> {
    match item {
        Some(mut item) => {
            if let Some(current) = index.items.get(id) {
                item.revision = current.revision;
                if *current == item {
                    return None;
                }
            }
            index.revision += 1;
            index.reserve_ahead();
            item.revision = index.revision;
            let event = NeedsYouEvent {
                item_id: id.to_owned(),
                root_session_id: item.root_session_id.clone(),
                op: NeedsYouOp::Set,
                revision: index.revision,
            };
            index.items.insert(id.to_owned(), item);
            Some(event)
        }
        None => {
            index.trees.remove(id);
            let removed = index.items.remove(id)?;
            index.revision += 1;
            index.reserve_ahead();
            Some(NeedsYouEvent {
                item_id: id.to_owned(),
                root_session_id: removed.root_session_id,
                op: NeedsYouOp::Clear,
                revision: index.revision,
            })
        }
    }
}

/// The tree of item `id` (of `session_id`): the one a resolved lookup gave
/// before, or one looked up now, kept only if it resolved. An item's tree
/// is dropped with the item.
async fn tree_for(deps: &Deps, id: &str, session_id: &str) -> Tree {
    match deps.needs_you.known_tree(id) {
        Some(tree) => tree,
        None => {
            let tree = tree(deps, session_id).await;
            deps.needs_you.remember_tree(id, &tree);
            tree
        }
    }
}

/// `draft` in its tree ([`tree_for`]).
pub(crate) async fn place(deps: &Deps, draft: Draft) -> Item {
    let tree = tree_for(deps, &draft.id, &draft.session_id).await;
    finish(draft, &tree)
}

/// The root of an ask's session tree, for its ask events: `None` when the
/// tree does not resolve (never a guess). Shares the card's item tree; the
/// note that follows every ask write keeps or drops it with the item.
pub(crate) async fn ask_root(deps: &Deps, session_id: &str, question_id: &str) -> Option<String> {
    let tree = tree_for(deps, &ask_item_id(session_id, question_id), session_id).await;
    tree.known.then_some(tree.root_session_id)
}

/// Call `harness::on-needs-you` for a change, then keep the revision's
/// high-water mark if it moved.
async fn announce(deps: &Deps, event: Option<NeedsYouEvent>) {
    if let Some(event) = event {
        deps.events.emit_needs_you(&event).await;
        persist_revision(deps).await;
    }
}

/// Write the revision's high-water mark to state when the index wants a
/// newer one kept. A failed write is only logged; the next change retries.
pub(crate) async fn persist_revision(deps: &Deps) {
    let needs_you = &deps.needs_you;
    let _one_writer = needs_you.persist.lock().await;
    let Some(mark) = needs_you.unwritten() else {
        return;
    };
    let timeout = deps.cfg().await.session_timeout_ms;
    let value = json!({ "revision": mark });
    match crate::state::state_set(&deps.iii, REVISION_SCOPE, REVISION_KEY, value, timeout).await {
        Ok(()) => needs_you.written(mark),
        Err(error) => {
            tracing::warn!(%error, "needs-you: could not keep the revision's high-water mark");
        }
    }
}

/// At boot, before any item: count on past the high-water mark a previous
/// run kept (`max(clock, kept + 1)`), and keep the new one.
pub async fn restore_revision(deps: &Deps) {
    let timeout = deps.cfg().await.session_timeout_ms;
    match crate::state::state_get(&deps.iii, REVISION_SCOPE, REVISION_KEY, timeout).await {
        Ok(value) => {
            let kept = value.get("revision").and_then(Value::as_u64).unwrap_or(0);
            deps.needs_you.seed(kept);
        }
        Err(error) => {
            // Not overwritten either: the next change keeps a new mark.
            tracing::warn!(%error, "needs-you: could not read the revision's high-water mark; the clock seeds it");
            return;
        }
    }
    persist_revision(deps).await;
}

/// What the person calls the agent an ask's answer went to: its harness's
/// catalogue name, else the name the session's last foreign turn recorded.
async fn agent_name(deps: &Deps, entry: &Entry) -> Option<String> {
    let namespace = entry.deliver_to.as_deref()?;
    let snapshot = deps.functions().await;
    if let Some(target) = deps.routes.lookup(&snapshot, namespace) {
        return Some(target.name);
    }
    match crate::functions::ext_turn::get_record(deps, &entry.session_id).await {
        Ok(Some(record)) if record.namespace == namespace => Some(record.name),
        _ => None,
    }
}

/// Bring the item of one ask entry up to date after a write of the entry.
/// Reads the entry again, one note per entry at a time, so the last note
/// sees the last write whatever order the writers finish in. Never fails
/// the write: a failed read is only logged.
pub async fn note_ask(deps: &Deps, session_id: &str, question_id: &str) {
    // Boxed: every ask write awaits it, and the writers' futures are deep
    // already (an expiry delivery runs a whole send).
    Box::pin(note_ask_now(deps, session_id, question_id)).await
}

async fn note_ask_now(deps: &Deps, session_id: &str, question_id: &str) {
    let id = ask_item_id(session_id, question_id);
    let _guard = deps.needs_you.locks.guard(&id).await;
    let entry = match crate::ask_store::find(deps, session_id, question_id).await {
        Ok(entry) => entry,
        Err(error) => {
            tracing::warn!(session_id, question_id, %error, "needs-you: could not read an ask entry");
            return;
        }
    };
    let relay_failed = entry.as_ref().is_some_and(|entry| {
        entry
            .relay
            .as_ref()
            .is_some_and(|relay| relay.state == RelayState::Failed)
    });
    let agent = match entry.as_ref() {
        Some(entry) if relay_failed => agent_name(deps, entry).await,
        _ => None,
    };
    let item = match entry
        .as_ref()
        .and_then(|entry| ask_draft(entry, agent.as_deref()))
    {
        Some(draft) => Some(place(deps, draft).await),
        None => None,
    };
    let event = deps.needs_you.apply(&id, item);
    announce(deps, event).await;
}

/// Rebuild the ask items from the store (at boot): every entry that waits
/// on the person, read again under its note lock. Approvals follow from
/// the gate ([`approvals::reconcile`]).
pub async fn rebuild_asks(deps: &Deps) {
    let entries = match crate::ask_store::all(deps).await {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(%error, "needs-you: could not read the ask store at boot");
            return;
        }
    };
    let waiting: Vec<(String, String)> = entries
        .iter()
        .filter(|entry| ask_draft(entry, None).is_some())
        .map(|entry| (entry.session_id.clone(), entry.question_id.clone()))
        .collect();
    let known: Vec<String> = deps
        .needs_you
        .list(&ListRequest::default())
        .items
        .into_iter()
        .filter(|item| !is_approval_id(&item.id))
        .map(|item| item.id)
        .collect();
    for (session_id, question_id) in &waiting {
        note_ask(deps, session_id, question_id).await;
    }
    // Items of entries gone from the store (a rebuild after boot).
    for id in known {
        if waiting.iter().all(|(s, q)| ask_item_id(s, q) != id)
            && let Some(item) = deps.needs_you.get(&id)
            && let Some(question_id) = item.reference.question_id
        {
            note_ask(deps, &item.session_id, &question_id).await;
        }
    }
    tracing::info!(
        items = waiting.len(),
        "needs-you: ask items rebuilt from the store"
    );
}

/// `harness::needs-you::list`.
pub async fn list(deps: &Deps, req: ListRequest) -> Result<ListResponse, HarnessError> {
    Ok(deps.needs_you.list(&req))
}

#[cfg(test)]
mod tests;
