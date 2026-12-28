//! The Needs-you index (permission-requests §8, D21): everything that waits
//! on a person, across every session of this harness, in one list the apps
//! count and notify from.
//!
//! - **Asks.** An open (or `answering`) question card is an item: a
//!   `permission`, `trust`, `terminal` or held-message (`message`) card by
//!   its v2 object, any other a `question`. An answered card whose answer
//!   the worker's agent did not take (`relay.state: failed`) is a
//!   `relay_failed` item.
//! - **Approvals.** A call approval-gate holds for a person is an `approval`
//!   item from `approval::on-pending-created` until
//!   `approval::on-pending-resolved` ([`approvals`]).
//! - **Actions.** What an agent waits for that only the person can do is an
//!   `action` item, by its own words (`harness::waiting::needs-person`).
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
     (permission, question, trust, terminal, message), answers a worker's agent did not take \
     (relay_failed), calls approval-gate holds (approval) and what an agent waits for that only \
     the person can do (action, nothing to answer). Filter by root_session_id or \
     session_id; items are ordered by since_ms. A permission item's quick holds two \
     harness::ask::answer call templates: the caller adds by before it calls. \
     harness::on-needs-you says when to read it again.";

/// The id prefix of an ask's item; a `relay_failed` item shares it.
const ASK_PREFIX: &str = "ny_q_";
/// The id prefix of an approval's item.
const APPROVAL_PREFIX: &str = "ny_a_";
/// The id prefix of the item of a conversation whose agent waits for something only the
/// person can do.
const PERSON_PREFIX: &str = "ny_w_";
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

/// What waits on the person. A `message` is another session's, held until the
/// person delivers or declines it: always high risk, read before it is
/// answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Permission,
    Question,
    Trust,
    Terminal,
    Message,
    RelayFailed,
    Approval,
    /// The agent waits for something only the person can do
    /// (`harness::waiting::needs-person`). Nothing to answer or to allow.
    Action,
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
    /// The entries of `harness::waiting::list` that an `action` hangs on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entry_ids: Vec<String>,
    /// Of an `action`, for the notices.
    #[serde(skip)]
    #[schemars(skip)]
    pub(crate) need: Need,
}

/// Which of the things only the person can do an `action` is, as the card keeps its id:
/// the same one in other words, or the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(crate) struct Need {
    /// Since when it is this one: what the last one waited for has come, or it was gone.
    pub since_ms: i64,
    /// Since when it may be another one, though nobody can say.
    pub maybe_ms: i64,
}

impl Need {
    pub(crate) fn new(now: i64) -> Self {
        Self {
            since_ms: now,
            maybe_ms: now,
        }
    }
}

/// The sub-agent that asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Subagent {
    pub session_id: String,
    pub name: String,
}

/// A call a notification action runs, as a template: the client adds
/// `by` (who answered, from which channel) to `payload` before it calls;
/// the harness never answers for anyone.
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
    /// The conversation the person knows it by: the root, or for a side chat
    /// (a root of its own) the one it belongs to. For the harness alone.
    #[serde(skip)]
    pub(crate) main_session_id: String,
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
    /// Always true: this harness ends the snooze of a conversation that needs
    /// the person, so a client may offer `session::snooze`; an earlier one has
    /// no such field and wakes nobody.
    pub wakes_snoozed: bool,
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
    /// The conversation the root is a side chat of, if it is one.
    pub side_chat_of: Option<String>,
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
    /// A session lookup answered an error (not "no such session"): the
    /// tree may resolve once session-manager answers again.
    pub failed: bool,
}

/// `<prefix><n>_<session_id>.<reference>`: the session id's length makes
/// the split unambiguous whatever either id contains.
fn item_id(prefix: &str, session_id: &str, reference: &str) -> String {
    format!("{prefix}{}_{session_id}.{reference}", session_id.len())
}

/// The session an [`item_id`] names.
fn session_of(id: &str) -> Option<&str> {
    let rest = [ASK_PREFIX, APPROVAL_PREFIX, PERSON_PREFIX]
        .iter()
        .find_map(|prefix| id.strip_prefix(prefix))?;
    let (length, rest) = rest.split_once('_')?;
    rest.get(..length.parse().ok()?)
}

pub(crate) fn ask_item_id(session_id: &str, question_id: &str) -> String {
    item_id(ASK_PREFIX, session_id, question_id)
}

pub(crate) fn approval_item_id(session_id: &str, function_call_id: &str) -> String {
    item_id(APPROVAL_PREFIX, session_id, function_call_id)
}

/// One per conversation.
pub(crate) fn person_item_id(session_id: &str) -> String {
    item_id(PERSON_PREFIX, session_id, "waits")
}

pub(crate) fn is_approval_id(id: &str) -> bool {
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
            ..ItemRef::default()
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
    if let Some(held) = &card.held_message {
        let sender = text(held, &["sender", "name"]).unwrap_or("another conversation");
        return Some(base(
            ItemKind::Message,
            format!("Message from {sender}"),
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
            function_call_id: Some(function_call_id.clone()),
            ..ItemRef::default()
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
        main_session_id: tree
            .side_chat_of
            .clone()
            .unwrap_or_else(|| tree.root_session_id.clone()),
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

/// What one `session::get` says of a session.
struct SessionFacts {
    title: Option<String>,
    harness: Option<String>,
    parent: Option<String>,
    side_chat_of: Option<String>,
}

/// `None` when the session does not exist.
async fn session_facts(
    deps: &Deps,
    session_id: &str,
) -> Result<Option<SessionFacts>, HarnessError> {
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
    Ok(Some(SessionFacts {
        title: string(&meta["title"]),
        harness: string(&meta["harness"]),
        parent: string(&meta["metadata"]["parent_session_id"]),
        side_chat_of: string(&meta["metadata"][crate::side_chat::SIDE_CHAT_OF]),
    }))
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
    let mut root = match session_facts(deps, session_id).await {
        Ok(Some(facts)) => facts,
        Ok(None) => return tree,
        Err(_) => {
            tree.failed = true;
            return tree;
        }
    };
    tree.name = root.title.clone();
    tree.harness = root.harness.take();
    tree.parent_session_id = root.parent.clone();
    let mut next = root.parent.take();
    let mut seen = vec![session_id.to_owned()];
    let mut complete = true;
    while let Some(id) = next.take() {
        if seen.len() > MAX_TREE_DEPTH || seen.contains(&id) {
            complete = false;
            break;
        }
        seen.push(id.clone());
        tree.root_session_id = id.clone();
        root.title = None;
        match session_facts(deps, &id).await {
            Ok(Some(facts)) => {
                root = facts;
                next = root.parent.take();
            }
            Ok(None) => {
                complete = false;
                break;
            }
            Err(_) => {
                complete = false;
                tree.failed = true;
                break;
            }
        }
    }
    tree.title = root.title;
    tree.side_chat_of = root.side_chat_of;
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
    /// Whether the stored `action` items are in the index.
    marks_read: Arc<std::sync::atomic::AtomicBool>,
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
            marks_read: Arc::default(),
        }
    }

    pub(crate) fn are_marks_read(&self) -> bool {
        self.marks_read.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub(crate) fn marks_are_read(&self) {
        self.marks_read
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Count on past `persisted`, the high-water mark a previous run kept:
    /// the revision becomes at least `persisted + 1`.
    pub(crate) fn seed(&self, persisted: u64) {
        let mut index = self.index();
        index.revision = index.revision.max(persisted.saturating_add(1));
        index.written = index.written.max(persisted);
        index.reserved = index
            .reserved
            .max(index.revision.saturating_add(REVISION_RESERVE));
    }

    /// How many approval items the index holds.
    pub(crate) fn approval_count(&self) -> usize {
        self.index()
            .items
            .keys()
            .filter(|id| is_approval_id(id))
            .count()
    }

    /// The high-water mark to write once `kept`, the mark read from state,
    /// is known: it covers what the index reserved and the counter plus
    /// `changes` more changes at once (a reconcile's batch), the counter
    /// taken past a `kept` ahead of the last mark this index wrote
    /// (another run's). `None` when the marks kept cover all that already.
    fn mark_to_keep(&self, kept: u64, changes: u64) -> Option<u64> {
        let index = self.index();
        let (mut revision, mut reserved, mut written) =
            (index.revision, index.reserved, index.written);
        if kept > written {
            revision = revision.max(kept.saturating_add(1));
            reserved = reserved.max(revision.saturating_add(REVISION_RESERVE));
            written = kept;
        }
        let needed = revision.saturating_add(changes);
        if needed > written {
            reserved = reserved.max(needed.saturating_add(REVISION_RESERVE));
        }
        (reserved > written).then_some(reserved)
    }

    /// `mark` ([`Self::mark_to_keep`]) is kept: only now does a `kept`
    /// of another run move the counter past it.
    fn keep(&self, kept: u64, mark: u64) {
        let mut index = self.index();
        if kept > index.written {
            index.revision = index.revision.max(kept.saturating_add(1));
        }
        index.reserved = index.reserved.max(mark);
        index.written = index.written.max(mark);
    }

    /// The high-water mark the index wants kept (tests).
    #[cfg(test)]
    pub(crate) fn reserved(&self) -> u64 {
        self.index().reserved
    }

    /// The conversation item `id` wakes while it waits, and since when it
    /// does: a snooze that began later stays. Not for an approval or a
    /// permission, which nobody can put off: one that came up just before the
    /// snooze was not seen.
    fn wakes(&self, id: &str) -> Option<(String, Option<i64>)> {
        let index = self.index();
        let item = index.items.get(id)?;
        let put_off = !matches!(item.kind, ItemKind::Approval | ItemKind::Permission);
        Some((
            item.main_session_id.clone(),
            put_off.then_some(item.since_ms),
        ))
    }

    /// The tree a lookup that answered gave for item `id`.
    fn known_tree(&self, id: &str) -> Option<Tree> {
        self.index().trees.get(id).cloned()
    }

    /// Whether it is known below which conversation item `id` stands.
    pub(crate) fn is_placed(&self, id: &str) -> bool {
        self.known_tree(id).is_some()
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

    /// Whether something waits for the person's tap in the tree of `root`. What they have
    /// to do elsewhere takes none.
    pub(crate) fn waits(&self, root: &str) -> bool {
        let index = self.index();
        index
            .items
            .values()
            .any(|item| item.root_session_id == root && item.kind != ItemKind::Action)
    }

    /// One change of item `id` at a time.
    pub(crate) async fn guard(&self, id: &str) -> crate::locks::LockGuard {
        self.locks.guard(id).await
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
            wakes_snoozed: true,
        }
    }

    /// Set `id` to `item` (`None` clears it). The events to announce
    /// ([`apply_locked`]), none when nothing changed.
    pub(crate) fn apply(&self, id: &str, item: Option<Item>) -> Vec<NeedsYouEvent> {
        apply_locked(&mut self.index(), id, item)
    }

    /// The live approval generation a reconcile starts from.
    pub(crate) fn generation(&self) -> u64 {
        self.index().generation
    }

    /// A live `on-pending-created`: set the item unless its resolved event
    /// came first (within [`RESOLVED_MEMORY_MS`]).
    pub(crate) fn approval_created(&self, item: Item, now_ms: i64) -> Vec<NeedsYouEvent> {
        let mut index = self.index();
        index.forget_resolved(now_ms);
        if index.resolved.contains_key(&item.id) {
            index.trees.remove(&item.id);
            return Vec::new();
        }
        index.generation += 1;
        let generation = index.generation;
        index.touched.insert(item.id.clone(), generation);
        let id = item.id.clone();
        apply_locked(&mut index, &id, Some(item))
    }

    /// A live `on-pending-resolved`: clear the item, and remember it.
    pub(crate) fn approval_resolved(&self, id: &str, now_ms: i64) -> Vec<NeedsYouEvent> {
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
            events.extend(apply_locked(&mut index, &id, pending.get(&id).cloned()));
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

/// Set `id` to `item` (`None` clears it): one change, one revision. The
/// events to announce: none when nothing changed, else a `set` or `clear`
/// for the item's root, and, when the item moved to another tree, a `clear`
/// for the root it left first, at the same revision.
fn apply_locked(index: &mut Index, id: &str, item: Option<Item>) -> Vec<NeedsYouEvent> {
    let event = |root: String, op, revision| NeedsYouEvent {
        item_id: id.to_owned(),
        root_session_id: root,
        op,
        revision,
    };
    match item {
        Some(mut item) => {
            let mut left = None;
            if let Some(current) = index.items.get(id) {
                item.revision = current.revision;
                if *current == item {
                    return Vec::new();
                }
                left = (current.root_session_id != item.root_session_id)
                    .then(|| current.root_session_id.clone());
            }
            index.revision += 1;
            index.reserve_ahead();
            let revision = index.revision;
            item.revision = revision;
            let mut events: Vec<NeedsYouEvent> = left
                .map(|root| event(root, NeedsYouOp::Clear, revision))
                .into_iter()
                .collect();
            events.push(event(
                item.root_session_id.clone(),
                NeedsYouOp::Set,
                revision,
            ));
            index.items.insert(id.to_owned(), item);
            events
        }
        None => {
            index.trees.remove(id);
            let Some(removed) = index.items.remove(id) else {
                return Vec::new();
            };
            index.revision += 1;
            index.reserve_ahead();
            vec![event(
                removed.root_session_id,
                NeedsYouOp::Clear,
                index.revision,
            )]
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

/// Show what the agent of `session_id` says only the person can do; `None` takes it away.
/// The caller holds the item's guard ([`NeedsYou::guard`]).
pub(crate) async fn set_person(
    deps: &Deps,
    session_id: &str,
    mark: Option<&crate::functions::waiting::Mark>,
) {
    let id = person_item_id(session_id);
    let item = match mark {
        Some(mark) => {
            let draft = Draft {
                id: id.clone(),
                kind: ItemKind::Action,
                session_id: session_id.to_owned(),
                reference: ItemRef {
                    entry_ids: mark.entries.clone(),
                    need: mark.need,
                    ..ItemRef::default()
                },
                since_ms: mark.since_ms,
                harness_hint: None,
                session_title: None,
                summary: mark.what.clone(),
                risk: Risk::Normal,
                subagent: None,
                quick: None,
            };
            Some(place(deps, draft).await)
        }
        None => None,
    };
    let events = deps.needs_you.apply(&id, item);
    announce(deps, events).await;
}

/// The root of an ask's session tree, for its ask events: `None` when the
/// tree does not resolve (never a guess). Shares the card's item tree; the
/// note that follows every ask write keeps or drops it with the item.
pub(crate) async fn ask_root(deps: &Deps, session_id: &str, question_id: &str) -> Option<String> {
    let tree = tree_for(deps, &ask_item_id(session_id, question_id), session_id).await;
    tree.known.then_some(tree.root_session_id)
}

/// Call `harness::on-needs-you` for each event of a change, then keep the
/// revision's high-water mark if it moved.
async fn announce(deps: &Deps, events: Vec<NeedsYouEvent>) {
    if events.is_empty() {
        return;
    }
    crate::notices::waits_changed(deps);
    let mut looked = std::collections::BTreeSet::new();
    for event in &events {
        if event.op == NeedsYouOp::Set
            && let Some((conversation, since)) = deps.needs_you.wakes(&event.item_id)
        {
            crate::snooze::wake(deps, &conversation, since);
        }
        // Before anybody can answer it, and once for the whole conversation.
        let takes_a_tap = !event.item_id.starts_with(PERSON_PREFIX);
        if event.op == NeedsYouOp::Set && takes_a_tap && looked.insert(&event.root_session_id) {
            crate::side_chat::voice::give_back(deps, &event.root_session_id).await;
        }
        deps.events.emit_needs_you(event).await;
        let chats = [Some(&*event.root_session_id), session_of(&event.item_id)];
        deps.events
            .emit_waiting_changed(chats.into_iter().flatten())
            .await;
    }
    persist_revision(deps).await;
}

/// The high-water mark kept in state: 0 when none is (a first run). An
/// error when it cannot be read: never taken for an absent one.
async fn kept_mark(deps: &Deps) -> Result<u64, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let value = crate::state::state_get(&deps.iii, REVISION_SCOPE, REVISION_KEY, timeout).await?;
    Ok(value.get("revision").and_then(Value::as_u64).unwrap_or(0))
}

/// Write the revision's high-water mark to state when the index wants a
/// newer one kept. The kept mark is read first and never lowered: one
/// ahead of the index (another run's) moves the counter past it, once the
/// mark written covers that. `true` when the kept mark covers what the
/// index wants; a failed read or write is logged, and the next change
/// tries again.
pub(crate) async fn persist_revision(deps: &Deps) -> bool {
    keep_revisions(deps, 0).await
}

/// [`persist_revision`] before a batch of `changes` becomes visible at
/// once (a reconcile's): the mark kept covers the counter plus the whole
/// batch, the counter as the kept mark moves it, so a mark another run
/// kept is covered too. `true` when it is kept; only then may the batch be
/// applied. No write when the kept mark covers it already.
pub(crate) async fn keep_revisions(deps: &Deps, changes: u64) -> bool {
    let needs_you = &deps.needs_you;
    let _one_writer = needs_you.persist.lock().await;
    if needs_you.mark_to_keep(0, changes).is_none() {
        return true;
    }
    let kept = match kept_mark(deps).await {
        Ok(kept) => kept,
        Err(error) => {
            tracing::warn!(%error, "needs-you: could not read the revision's high-water mark before keeping a new one");
            return false;
        }
    };
    let Some(mark) = needs_you.mark_to_keep(kept, changes) else {
        return true;
    };
    let timeout = deps.cfg().await.session_timeout_ms;
    let value = json!({ "revision": mark });
    match crate::state::state_set(&deps.iii, REVISION_SCOPE, REVISION_KEY, value, timeout).await {
        Ok(()) => {
            needs_you.keep(kept, mark);
            true
        }
        Err(error) => {
            tracing::warn!(%error, "needs-you: could not keep the revision's high-water mark");
            false
        }
    }
}

/// At boot, before the index is served or changed: count on past the
/// high-water mark a previous run kept (`max(clock, kept + 1)`), and keep
/// the new one. An error when the kept mark cannot be read or the new one
/// written: the index is not served on a guess.
pub async fn restore_revision(deps: &Deps) -> Result<(), HarnessError> {
    deps.needs_you.seed(kept_mark(deps).await?);
    if persist_revision(deps).await {
        Ok(())
    } else {
        Err(HarnessError::State(
            "needs-you: could not keep the revision's high-water mark".into(),
        ))
    }
}

/// How many times a boot step of the index is tried, and how long apart:
/// the state worker may still be coming up.
const BOOT_ATTEMPTS: u32 = 20;
#[cfg(not(test))]
const BOOT_BACKOFF: std::time::Duration = std::time::Duration::from_millis(250);
#[cfg(test)]
const BOOT_BACKOFF: std::time::Duration = std::time::Duration::from_millis(5);

/// [`restore_revision`], tried [`BOOT_ATTEMPTS`] times. The harness does
/// not start without it.
pub async fn restore_revision_at_boot(deps: &Deps) -> Result<(), HarnessError> {
    at_boot("restore the revision", || restore_revision(deps)).await
}

/// [`rebuild_asks`], tried [`BOOT_ATTEMPTS`] times before the harness
/// says it is ready; the number of cards that wait on the person.
pub async fn rebuild_asks_at_boot(deps: &Deps) -> Result<usize, HarnessError> {
    at_boot("rebuild the cards", || rebuild_asks(deps)).await
}

async fn at_boot<T, F, Fut>(what: &str, mut step: F) -> Result<T, HarnessError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, HarnessError>>,
{
    let mut attempt = 1;
    loop {
        match step().await {
            Ok(value) => return Ok(value),
            Err(error) if attempt < BOOT_ATTEMPTS => {
                tracing::warn!(attempt, %error, "needs-you: could not {what} at boot; trying again");
                tokio::time::sleep(BOOT_BACKOFF).await;
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    }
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
/// the write: a note that cannot finish (the read failed, or a session
/// lookup of the card's tree did) is noted again later ([`retry_note`]).
pub async fn note_ask(deps: &Deps, session_id: &str, question_id: &str) {
    // Boxed: every ask write awaits it, and the writers' futures are deep
    // already (an expiry delivery runs a whole send). Never an error: an
    // entry it cannot read is noted again.
    let _ = Box::pin(note_ask_now(
        deps,
        session_id,
        question_id,
        NOTE_RETRY_FIRST,
        Unread::Retry,
    ))
    .await;
}

/// The first wait before an unfinished note is tried again; each next
/// wait doubles, up to [`NOTE_RETRY_MAX`].
#[cfg(not(test))]
const NOTE_RETRY_FIRST: std::time::Duration = std::time::Duration::from_secs(2);
#[cfg(test)]
const NOTE_RETRY_FIRST: std::time::Duration = std::time::Duration::from_millis(20);
const NOTE_RETRY_MAX: std::time::Duration = std::time::Duration::from_secs(60);

fn note_retry_id(session_id: &str, question_id: &str) -> String {
    format!("needs-you-note:{}", ask_item_id(session_id, question_id))
}

/// Note the entry again after `wait`, unless a retry is already scheduled.
/// Each try reads the entry as it is then, so a card settled meanwhile
/// clears and never comes back; one that still cannot finish schedules
/// the next, its wait twice the last. Called under the item's note lock.
// ponytail: in-process like the ask timers; a restart rebuilds every item.
fn retry_note(deps: &Deps, session_id: &str, question_id: &str, wait: std::time::Duration) {
    let key = note_retry_id(session_id, question_id);
    if deps.ask_timers.is_armed(&key) {
        return;
    }
    let worker = deps.clone();
    let (session, question) = (session_id.to_owned(), question_id.to_owned());
    let at = AgentMessage::now_ms().saturating_add(wait.as_millis() as i64);
    deps.ask_timers.arm(key, at, async move {
        let next = (wait * 2).min(NOTE_RETRY_MAX);
        let _ = Box::pin(note_ask_now(
            &worker,
            &session,
            &question,
            next,
            Unread::Retry,
        ))
        .await;
    });
}

/// What a note does with an entry it cannot read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unread {
    /// Note it again later (after a write).
    Retry,
    /// Answer the error (the boot rebuild, which is tried again whole).
    Fail,
}

/// One note ([`note_ask`]): read the entry, set its item, and schedule or
/// cancel its retry ([`retry_note`], `wait` away), all under the item's
/// note lock, so the retry follows the read it is about: an older note
/// can neither cancel the retry a newer one scheduled nor schedule one after a
/// newer note finished. An error only for an entry it cannot read with
/// [`Unread::Fail`].
async fn note_ask_now(
    deps: &Deps,
    session_id: &str,
    question_id: &str,
    wait: std::time::Duration,
    unread: Unread,
) -> Result<(), HarnessError> {
    let id = ask_item_id(session_id, question_id);
    let _guard = deps.needs_you.locks.guard(&id).await;
    let unfinished = match project_ask(deps, session_id, question_id, &id).await {
        Ok(unresolved) => unresolved,
        Err(error) if unread == Unread::Fail => return Err(error),
        Err(error) => {
            tracing::warn!(session_id, question_id, %error, "needs-you: could not read an ask entry; noting it again later");
            true
        }
    };
    if unfinished {
        retry_note(deps, session_id, question_id, wait);
    } else {
        deps.ask_timers
            .cancel(&note_retry_id(session_id, question_id));
    }
    Ok(())
}

/// Set item `id` from its ask entry as it is now; the caller holds the
/// item's note lock. `true` when a session lookup of the card's tree
/// failed (the item waits under its own session meanwhile); an error when
/// the entry cannot be read.
async fn project_ask(
    deps: &Deps,
    session_id: &str,
    question_id: &str,
    id: &str,
) -> Result<bool, HarnessError> {
    let entry = crate::ask_store::find(deps, session_id, question_id).await?;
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
    let mut unresolved = false;
    let item = match entry
        .as_ref()
        .and_then(|entry| ask_draft(entry, agent.as_deref()))
    {
        Some(draft) => {
            let tree = tree_for(deps, &draft.id, &draft.session_id).await;
            unresolved = tree.failed;
            Some(finish(draft, &tree))
        }
        None => None,
    };
    let events = deps.needs_you.apply(id, item);
    announce(deps, events).await;
    Ok(unresolved)
}

/// Rebuild the ask items from the store (at boot): every entry that waits
/// on the person, read again under its note lock. Approvals follow from
/// the gate ([`approvals::reconcile`]). An error when the store or one of
/// those entries cannot be read, so the boot tries again instead of
/// serving the index without the card; a card whose tree lookup fails is
/// listed under its own session and noted again later, as after a write.
/// The number of cards that wait on the person.
pub async fn rebuild_asks(deps: &Deps) -> Result<usize, HarnessError> {
    let entries = crate::ask_store::all(deps).await?;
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
    let note = |session_id: String, question_id: String| async move {
        Box::pin(note_ask_now(
            deps,
            &session_id,
            &question_id,
            NOTE_RETRY_FIRST,
            Unread::Fail,
        ))
        .await
    };
    for (session_id, question_id) in &waiting {
        note(session_id.clone(), question_id.clone()).await?;
    }
    // Items of entries gone from the store (a rebuild after boot).
    for id in known {
        if waiting.iter().all(|(s, q)| ask_item_id(s, q) != id)
            && let Some(item) = deps.needs_you.get(&id)
            && let Some(question_id) = item.reference.question_id
        {
            note(item.session_id, question_id).await?;
        }
    }
    tracing::info!(
        items = waiting.len(),
        "needs-you: ask items rebuilt from the store"
    );
    Ok(waiting.len())
}

/// `harness::needs-you::list`.
pub async fn list(deps: &Deps, req: ListRequest) -> Result<ListResponse, HarnessError> {
    Ok(deps.needs_you.list(&req))
}

#[cfg(test)]
mod tests;
