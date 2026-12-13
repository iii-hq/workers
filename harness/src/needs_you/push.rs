//! `needs_you::push`: a push for everything that needs the person
//! (permission-requests D6, D30, D31; contract §9.1, §10.8). After every
//! change the index commits, the conversation tree's notification is
//! brought up to date through `push-client::send`, only when that function
//! is registered (the engine's function list, kept live by discovery).
//!
//! - **Hold.** An item is pushed only once it has been in the index for
//!   [`HOLD`]: one answered within it (on a device in use) notifies nobody.
//! - **One notification per tree.** The collapse is the root session id;
//!   `push-client` turns it into a per-device collapse id. The payload names
//!   the tree's oldest item and how many there are (`count`); a lone
//!   normal-risk item carries its `quick` calls (Allow once, Deny).
//! - **Bursts.** Items that arrive while others are held coalesce into one
//!   push, for at most [`COALESCE_MAX`] after the first change.
//! - **Kinds.** An item the person was not shown yet is an `alert`; a change
//!   while items remain (one answered, a summary changed) is a silent
//!   `update`; the last item gone is a `clear`. Items from before this
//!   harness started may be on screen already, so they come back as an
//!   `update`, never a second alert.
//! - **Never in the way.** The index only records the change; one task per
//!   tree with changes waits, reads `harness::needs-you::list`'s items of
//!   that tree and sends, so a slow or missing `push-client` holds up no
//!   write. A failed send is logged and the next change of the tree tries
//!   again from what was last shown.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use iii_sdk::IIIClient;
use serde_json::{Value, json};
use tokio::time::Instant;

use super::{Item, ListRequest, NeedsYou};
use crate::discovery::FunctionsCell;
use crate::events::{NeedsYouEvent, NeedsYouOp};

pub const SEND_FN: &str = "push-client::send";
/// How long an item stays in the index before it is pushed.
pub const HOLD: Duration = Duration::from_secs(2);
/// How long after a tree's first change its push may wait for items still
/// held, so a burst goes out as one.
pub const COALESCE_MAX: Duration = Duration::from_secs(4);
const SEND_TIMEOUT_MS: u64 = 10_000;
/// The TTLs of contract §10.4: alerts and updates an hour, clears 10 min.
const TTL_ALERT_S: u32 = 3_600;
const TTL_UPDATE_S: u32 = 3_600;
const TTL_CLEAR_S: u32 = 600;
/// The only calls a notification action may run (contract §8.2, D34).
const QUICK_FUNCTIONS: [&str; 2] = [crate::ask_store::ANSWER_ID, super::approvals::RESOLVE_FN];

/// Where pushes go: `push-client::send`, when it exists.
#[async_trait]
pub trait Sink: Send + Sync {
    /// Whether `push-client::send` is registered now.
    async fn present(&self) -> bool;
    async fn send(&self, request: Value) -> Result<(), String>;
}

/// `push-client::send` on the bus.
pub struct BusSink {
    pub iii: Arc<IIIClient>,
    pub functions: FunctionsCell,
}

#[async_trait]
impl Sink for BusSink {
    async fn present(&self) -> bool {
        let snapshot = self.functions.read().await.clone();
        snapshot.internal_ids.contains(SEND_FN)
            || snapshot.functions.iter().any(|f| f.function_id == SEND_FN)
    }

    async fn send(&self, request: Value) -> Result<(), String> {
        self.iii
            .call(iii_sdk::protocol::CallRequest {
                function_id: SEND_FN.into(),
                payload: request,
                action: None,
                timeout_ms: Some(SEND_TIMEOUT_MS),
            })
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

/// What a tree's notification shows now.
#[derive(Debug, Clone, PartialEq)]
struct Shown {
    ids: BTreeSet<String>,
    payload: Value,
}

#[derive(Debug, Default)]
struct TreeState {
    /// When each of the tree's items was first seen in the index.
    first_seen: HashMap<String, Instant>,
    shown: Option<Shown>,
    /// A task flushes this tree.
    running: bool,
    /// A change arrived since the task last read the index.
    dirty: bool,
    /// The first change of the current burst.
    window_start: Option<Instant>,
}

#[derive(Default)]
struct State {
    /// When this harness started (epoch ms): older items may be on screen.
    boot_ms: i64,
    trees: HashMap<String, TreeState>,
    /// Each item's tree, so an item that moves (its session's tree was
    /// looked up late) leaves its old tree's notification too.
    roots: HashMap<String, String>,
}

/// One push to make.
#[derive(Debug, Clone, PartialEq)]
struct Outgoing {
    kind: &'static str,
    ttl_s: u32,
    payload: Value,
    shown: Option<Shown>,
}

#[derive(Debug, PartialEq)]
struct Plan {
    send: Option<Outgoing>,
    next: Option<Instant>,
}

/// The push side of the index. Inert until [`attach`] gives it a sink, so
/// an index without one (tests, a harness that never attached) pushes
/// nothing.
#[derive(Clone, Default)]
pub struct Pusher {
    state: Arc<Mutex<State>>,
    sink: Arc<OnceLock<Arc<dyn Sink>>>,
}

impl Pusher {
    /// Start pushing through `sink`; items whose `since_ms` is before
    /// `boot_ms` are treated as maybe shown already.
    pub fn attach(&self, sink: Arc<dyn Sink>, boot_ms: i64) {
        self.lock().boot_ms = boot_ms;
        let _ = self.sink.set(sink);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A change the index committed: note it and make sure its tree is
    /// flushed. Never waits.
    pub(crate) fn note(&self, event: &NeedsYouEvent, index: &NeedsYou) {
        let Some(sink) = self.sink.get().cloned() else {
            return;
        };
        let now = Instant::now();
        let root = &event.root_session_id;
        let mut state = self.lock();
        let mut changed = vec![root.clone()];
        match event.op {
            NeedsYouOp::Set => {
                let mut seen = now;
                if let Some(old) = state.roots.insert(event.item_id.clone(), root.clone())
                    && old != *root
                {
                    if let Some(tree) = state.trees.get_mut(&old)
                        && let Some(at) = tree.first_seen.remove(&event.item_id)
                    {
                        seen = at;
                    }
                    changed.push(old);
                }
                state
                    .trees
                    .entry(root.clone())
                    .or_default()
                    .first_seen
                    .entry(event.item_id.clone())
                    .or_insert(seen);
            }
            NeedsYouOp::Clear => {
                state.roots.remove(&event.item_id);
                if let Some(tree) = state.trees.get_mut(root) {
                    tree.first_seen.remove(&event.item_id);
                }
            }
        }
        for root in changed {
            let tree = state.trees.entry(root.clone()).or_default();
            tree.dirty = true;
            if tree.running {
                continue;
            }
            tree.running = true;
            tree.window_start = Some(now);
            tokio::spawn(
                self.clone()
                    .run(index.clone(), root, sink.clone(), now + HOLD),
            );
        }
    }

    /// Flush one tree until it has nothing left to wait for.
    async fn run(self, index: NeedsYou, root: String, sink: Arc<dyn Sink>, mut due: Instant) {
        loop {
            tokio::time::sleep_until(due).await;
            let items = index
                .list(&ListRequest {
                    root_session_id: Some(root.clone()),
                    session_id: None,
                })
                .items;
            let plan = {
                let mut state = self.lock();
                let boot_ms = state.boot_ms;
                let tree = state.trees.entry(root.clone()).or_default();
                tree.dirty = false;
                decide(tree, &root, &items, Instant::now(), boot_ms)
            };
            if let Some(outgoing) = plan.send {
                self.push(&root, sink.as_ref(), outgoing).await;
            }
            let now = Instant::now();
            let mut state = self.lock();
            let tree = state.trees.entry(root.clone()).or_default();
            due = match plan.next {
                Some(next) => next,
                None if tree.dirty => {
                    tree.window_start = Some(now);
                    now + HOLD
                }
                None => {
                    tree.running = false;
                    if tree.shown.is_none() && tree.first_seen.is_empty() {
                        state.trees.remove(&root);
                    }
                    return;
                }
            };
        }
    }

    async fn push(&self, root: &str, sink: &dyn Sink, outgoing: Outgoing) {
        if !sink.present().await {
            tracing::debug!(
                root_session_id = root,
                "needs-you: push-client is not registered; no push"
            );
            return;
        }
        let request = json!({
            "collapse": root,
            "kind": outgoing.kind,
            "ttl_s": outgoing.ttl_s,
            "payload": outgoing.payload,
        });
        match sink.send(request).await {
            Ok(()) => {
                tracing::debug!(
                    root_session_id = root,
                    kind = outgoing.kind,
                    "needs-you: pushed"
                );
                if let Some(tree) = self.lock().trees.get_mut(root) {
                    tree.shown = outgoing.shown;
                }
            }
            Err(error) => {
                tracing::warn!(root_session_id = root, kind = outgoing.kind, %error, "needs-you: push-client::send failed");
            }
        }
    }

    /// The trees with a flush pending or something shown (tests).
    #[cfg(test)]
    fn trees(&self) -> usize {
        self.lock().trees.len()
    }
}

/// What to push for `root` now, and when to look again.
fn decide(tree: &mut TreeState, root: &str, items: &[Item], now: Instant, boot_ms: i64) -> Plan {
    for item in items {
        tree.first_seen.entry(item.id.clone()).or_insert(now);
    }
    tree.first_seen
        .retain(|id, _| items.iter().any(|item| item.id == *id));
    let due = |item: &Item| tree.first_seen[&item.id] + HOLD;
    let eligible: Vec<&Item> = items.iter().filter(|item| due(item) <= now).collect();
    let earliest_young = items.iter().map(due).filter(|at| *at > now).min();
    let window_start = tree.window_start.unwrap_or(now);
    if let Some(young) = earliest_young {
        let deadline = window_start + COALESCE_MAX;
        if now < deadline {
            return Plan {
                send: None,
                next: Some(young.min(deadline)),
            };
        }
        // Past the burst's deadline: push what is due, and start a new
        // window for the rest.
        tree.window_start = Some(now);
    }
    Plan {
        send: outgoing(root, &eligible, tree.shown.as_ref(), boot_ms),
        next: earliest_young,
    }
}

/// The push that brings the notification from `shown` to `eligible`.
fn outgoing(
    root: &str,
    eligible: &[&Item],
    shown: Option<&Shown>,
    boot_ms: i64,
) -> Option<Outgoing> {
    let Some(lead) = eligible
        .iter()
        .min_by(|a, b| a.since_ms.cmp(&b.since_ms).then_with(|| a.id.cmp(&b.id)))
    else {
        return shown.map(|_| Outgoing {
            kind: "clear",
            ttl_s: TTL_CLEAR_S,
            payload: json!({"item": {"root_session_id": root, "count": 0}}),
            shown: None,
        });
    };
    let payload = payload(lead, eligible.len());
    let ids: BTreeSet<String> = eligible.iter().map(|item| item.id.clone()).collect();
    let fresh = eligible.iter().any(|item| {
        !shown.is_some_and(|shown| shown.ids.contains(&item.id)) && item.since_ms >= boot_ms
    });
    let kind = if fresh {
        "alert"
    } else if shown.is_none_or(|shown| shown.payload != payload) {
        "update"
    } else {
        return None;
    };
    Some(Outgoing {
        kind,
        ttl_s: if kind == "alert" {
            TTL_ALERT_S
        } else {
            TTL_UPDATE_S
        },
        payload: payload.clone(),
        shown: Some(Shown { ids, payload }),
    })
}

/// The payload of contract §10.2 (push-client adds `v`, `kind` and
/// `at_ms`): the tree's oldest item, how many there are, and its quick calls
/// when it is alone and they are calls a notification may run.
fn payload(lead: &Item, count: usize) -> Value {
    let mut item = json!({
        "id": lead.id,
        "kind": lead.kind,
        "session_id": lead.session_id,
        "root_session_id": lead.root_session_id,
        "summary": lead.summary,
        "risk": lead.risk,
        "count": count,
    });
    if let Some(title) = &lead.title {
        item["title"] = json!(title);
    }
    if let Some(subagent) = &lead.subagent {
        item["subagent"] = json!(subagent);
    }
    let mut payload = json!({ "item": item });
    if count == 1
        && let Some(quick) = &lead.quick
        && QUICK_FUNCTIONS.contains(&quick.allow.function_id.as_str())
        && QUICK_FUNCTIONS.contains(&quick.deny.function_id.as_str())
    {
        payload["quick"] = json!(quick);
    }
    payload
}

/// Push Needs-you changes through `push-client::send` from now on.
pub fn attach(deps: &crate::deps::Deps) {
    deps.needs_you.push.attach(
        Arc::new(BusSink {
            iii: deps.iii.clone(),
            functions: deps.functions.clone(),
        }),
        crate::types::message::AgentMessage::now_ms(),
    );
}

#[cfg(test)]
mod tests;
