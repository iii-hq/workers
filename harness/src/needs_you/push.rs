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
//!   normal-risk item carries its `quick` calls (Allow once, Deny), and a
//!   high-risk one never does.
//! - **Bursts.** Items that arrive while others are held coalesce into one
//!   push, for at most [`COALESCE_MAX`] after the first change.
//! - **Kinds.** An item the person was not shown yet is an `alert`; a change
//!   while items remain (one answered, a summary changed) is a silent
//!   `update`; the last item gone is a `clear`.
//! - **Never in the way.** The index only records the change; one task per
//!   tree with changes waits, reads `harness::needs-you::list`'s items of
//!   that tree and sends, so a slow or missing `push-client` holds up no
//!   write.
//! - **Retries.** A failed send is tried again with backoff (1 s, doubling,
//!   at most 5 minutes) while what is shown differs from what should be,
//!   until the push's TTL; a change meanwhile tries at once.
//! - **push-client arriving.** When `push-client::send` appears in the
//!   registry, every tree is brought up to date.
//! - **Restarts.** What each tree's notification shows is kept in state
//!   (`harness_needs_you_push`: the item ids and a digest of the payload),
//!   so a restarted harness knows what the phone shows: items it showed
//!   don't alert again, items it never showed do, and a tree answered while
//!   the harness was down gets its clear once the index has settled
//!   ([`BOOT_SETTLE`]). Without that record (state unreadable), items from
//!   before the boot come back as a silent `update`, never a second alert.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use iii_sdk::IIIClient;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::Notify;
use tokio::time::Instant;

use super::{Item, ListRequest, NeedsYou, Risk};
use crate::discovery::FunctionsCell;
use crate::events::{NeedsYouEvent, NeedsYouOp};

pub const SEND_FN: &str = "push-client::send";
/// Where each tree's shown notification is kept, by root session id.
pub const SHOWN_SCOPE: &str = "harness_needs_you_push";
/// How long an item stays in the index before it is pushed.
pub const HOLD: Duration = Duration::from_secs(2);
/// How long after a tree's first change its push may wait for items still
/// held, so a burst goes out as one.
pub const COALESCE_MAX: Duration = Duration::from_secs(4);
/// How long a restarted harness lets the index fill before it clears a
/// notification whose items are gone.
pub const BOOT_SETTLE: Duration = Duration::from_secs(15);
const SEND_TIMEOUT_MS: u64 = 10_000;
/// The TTLs of contract §10.4: alerts and updates an hour, clears 10 min.
const TTL_ALERT_S: u32 = 3_600;
const TTL_UPDATE_S: u32 = 3_600;
const TTL_CLEAR_S: u32 = 600;
/// The only calls a notification action may run (contract §8.2, D34).
const QUICK_FUNCTIONS: [&str; 2] = [crate::ask_store::ANSWER_ID, super::approvals::RESOLVE_FN];

/// The push rules' waits (tests shorten them).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    pub hold: Duration,
    pub coalesce_max: Duration,
    /// The first retry after a failed send; it doubles up to `retry_max`.
    pub retry_min: Duration,
    pub retry_max: Duration,
    /// How often the registry is checked for `push-client::send`.
    pub watch_every: Duration,
    pub boot_settle: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            hold: HOLD,
            coalesce_max: COALESCE_MAX,
            retry_min: Duration::from_secs(1),
            retry_max: Duration::from_secs(300),
            watch_every: Duration::from_secs(2),
            boot_settle: BOOT_SETTLE,
        }
    }
}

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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shown {
    ids: BTreeSet<String>,
    /// SHA-256 of the payload's JSON: what an update compares, without
    /// keeping the text.
    digest: String,
}

fn digest(payload: &Value) -> String {
    Sha256::digest(payload.to_string().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// One kept row of [`SHOWN_SCOPE`].
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ShownRow {
    root_session_id: String,
    #[serde(flatten)]
    shown: Shown,
}

/// Where each tree's shown notification is kept across restarts.
#[async_trait]
pub trait ShownStore: Send + Sync {
    async fn load(&self) -> Result<Vec<(String, Shown)>, String>;
    /// Keep `shown` for `root` (`None`: nothing shown, forget it).
    async fn save(&self, root: &str, shown: Option<&Shown>) -> Result<(), String>;
}

/// [`SHOWN_SCOPE`] in the state worker.
pub struct BusShownStore {
    pub iii: Arc<IIIClient>,
}

#[async_trait]
impl ShownStore for BusShownStore {
    async fn load(&self) -> Result<Vec<(String, Shown)>, String> {
        let rows: Vec<ShownRow> =
            crate::state::list_values(&self.iii, SHOWN_SCOPE, SEND_TIMEOUT_MS)
                .await
                .map_err(|e| e.to_string())?;
        Ok(rows
            .into_iter()
            .map(|row| (row.root_session_id, row.shown))
            .collect())
    }

    async fn save(&self, root: &str, shown: Option<&Shown>) -> Result<(), String> {
        let outcome = match shown {
            Some(shown) => {
                let row = ShownRow {
                    root_session_id: root.to_string(),
                    shown: shown.clone(),
                };
                crate::state::state_set(
                    &self.iii,
                    SHOWN_SCOPE,
                    root,
                    serde_json::to_value(row).expect("a shown row serializes"),
                    SEND_TIMEOUT_MS,
                )
                .await
            }
            None => crate::state::state_delete(&self.iii, SHOWN_SCOPE, root, SEND_TIMEOUT_MS).await,
        };
        outcome.map_err(|e| e.to_string())
    }
}

/// A failed send being retried.
#[derive(Debug, Clone, Copy)]
struct Retry {
    /// The first failure: retries stop one TTL after it.
    since: Instant,
    /// The wait before the next attempt.
    backoff: Duration,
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
    retry: Option<Retry>,
    /// Wakes a task waiting out a retry's backoff when a change arrives.
    wake: Arc<Notify>,
}

#[derive(Default)]
struct State {
    /// Items whose `since_ms` is before this may be on screen already (when
    /// what was shown could not be restored); `i64::MIN` once it was.
    boot_ms: i64,
    timing: Timing,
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

/// How a push went.
enum Pushed {
    Sent,
    /// `push-client::send` is not registered: the registry watch pushes
    /// when it appears.
    Absent,
    /// The send failed; retried until this TTL (seconds) passes.
    Failed(u32),
}

/// A test's hook between reading the index and deciding (the window of
/// review item 4).
#[cfg(test)]
type Hook = Box<dyn FnMut() + Send>;

/// The push side of the index. Inert until [`Pusher::attach`] gives it a
/// sink, so an index without one (tests, a harness that never attached)
/// pushes nothing.
#[derive(Clone, Default)]
pub struct Pusher {
    state: Arc<Mutex<State>>,
    sink: Arc<OnceLock<Arc<dyn Sink>>>,
    store: Arc<OnceLock<Arc<dyn ShownStore>>>,
    #[cfg(test)]
    after_read: Arc<Mutex<Option<Hook>>>,
}

impl Pusher {
    /// Start pushing through `sink`, from what `store` kept of the trees'
    /// notifications. `boot_ms` matters only when that can't be read: items
    /// whose `since_ms` is before it are treated as maybe shown already.
    /// Also starts the registry watch.
    pub async fn attach(
        &self,
        index: &NeedsYou,
        sink: Arc<dyn Sink>,
        store: Arc<dyn ShownStore>,
        boot_ms: i64,
    ) {
        let restored = match store.load().await {
            Ok(rows) => Some(rows),
            Err(error) => {
                tracing::warn!(%error, "needs-you: what the notifications showed could not be read; items from before this boot come back silently");
                None
            }
        };
        let mut kept = Vec::new();
        {
            let mut state = self.lock();
            state.boot_ms = boot_ms;
            if let Some(rows) = restored {
                state.boot_ms = i64::MIN;
                for (root, shown) in rows {
                    state.trees.entry(root.clone()).or_default().shown = Some(shown);
                    kept.push(root);
                }
            }
        }
        let _ = self.store.set(store);
        if self.sink.set(sink.clone()).is_err() {
            return;
        }
        {
            let now = Instant::now();
            let mut state = self.lock();
            let settle = state.timing.boot_settle;
            for root in kept {
                self.kick(&mut state, index, &root, &sink, now, now + settle);
            }
        }
        tokio::spawn(self.clone().watch(index.clone(), sink));
    }

    /// Shorter waits (tests).
    #[cfg(test)]
    pub(crate) fn set_timing(&self, timing: Timing) {
        self.lock().timing = timing;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Mark `root` changed and make sure a task flushes it (from `due` when
    /// a new one starts; at once when one waits out a retry).
    fn kick(
        &self,
        state: &mut State,
        index: &NeedsYou,
        root: &str,
        sink: &Arc<dyn Sink>,
        now: Instant,
        due: Instant,
    ) {
        let tree = state.trees.entry(root.to_string()).or_default();
        tree.dirty = true;
        if tree.running {
            if tree.retry.is_some() {
                tree.wake.notify_one();
            }
            return;
        }
        tree.running = true;
        tree.window_start = Some(now);
        tokio::spawn(
            self.clone()
                .run(index.clone(), root.to_string(), sink.clone(), due),
        );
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
        let hold = state.timing.hold;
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
            self.kick(&mut state, index, &root, &sink, now, now + hold);
        }
    }

    /// Bring every tree up to date when `push-client::send` appears.
    async fn watch(self, index: NeedsYou, sink: Arc<dyn Sink>) {
        let mut was_present = sink.present().await;
        loop {
            let every = self.lock().timing.watch_every;
            tokio::time::sleep(every).await;
            let present = sink.present().await;
            if present && !was_present {
                let listed: Vec<String> = index
                    .list(&ListRequest::default())
                    .items
                    .into_iter()
                    .map(|item| item.root_session_id)
                    .collect();
                let now = Instant::now();
                let mut state = self.lock();
                let roots: BTreeSet<String> = listed
                    .into_iter()
                    .chain(
                        state
                            .trees
                            .iter()
                            .filter(|(_, tree)| tree.shown.is_some())
                            .map(|(root, _)| root.clone()),
                    )
                    .collect();
                tracing::info!(
                    trees = roots.len(),
                    "needs-you: push-client appeared; bringing the notifications up to date"
                );
                for root in roots {
                    self.kick(&mut state, &index, &root, &sink, now, now);
                }
            }
            was_present = present;
        }
    }

    /// Flush one tree until it has nothing left to wait for.
    async fn run(self, index: NeedsYou, root: String, sink: Arc<dyn Sink>, mut due: Instant) {
        loop {
            let wake = self
                .lock()
                .trees
                .get(&root)
                .filter(|tree| tree.retry.is_some())
                .map(|tree| tree.wake.clone());
            match wake {
                Some(wake) => {
                    tokio::select! {
                        _ = tokio::time::sleep_until(due) => {}
                        _ = wake.notified() => {}
                    }
                }
                None => tokio::time::sleep_until(due).await,
            }
            // Clear the mark before reading the index: a change after this
            // point marks the tree again and is read in the next round, so
            // the newest item is never lost (review item 4).
            let (boot_ms, timing) = {
                let mut state = self.lock();
                let (boot_ms, timing) = (state.boot_ms, state.timing);
                state.trees.entry(root.clone()).or_default().dirty = false;
                (boot_ms, timing)
            };
            let items = index
                .list(&ListRequest {
                    root_session_id: Some(root.clone()),
                    session_id: None,
                })
                .items;
            #[cfg(test)]
            self.after_read();
            let plan = {
                let mut state = self.lock();
                let tree = state.trees.entry(root.clone()).or_default();
                decide(tree, &root, &items, Instant::now(), boot_ms, &timing)
            };
            let pushed = match plan.send {
                Some(outgoing) => Some(self.push(&root, sink.as_ref(), outgoing).await),
                None => None,
            };
            let now = Instant::now();
            let mut state = self.lock();
            let tree = state.trees.entry(root.clone()).or_default();
            let retry_at = match pushed {
                Some(Pushed::Failed(ttl_s)) => {
                    let retry = tree.retry.get_or_insert(Retry {
                        since: now,
                        backoff: timing.retry_min,
                    });
                    let at = now + retry.backoff;
                    if at.duration_since(retry.since) >= Duration::from_secs(u64::from(ttl_s)) {
                        tracing::warn!(
                            root_session_id = root,
                            "needs-you: push-client::send kept failing for the push's TTL; giving up until the next change"
                        );
                        tree.retry = None;
                        None
                    } else {
                        retry.backoff = (retry.backoff * 2).min(timing.retry_max);
                        Some(at)
                    }
                }
                Some(Pushed::Sent | Pushed::Absent) => {
                    tree.retry = None;
                    None
                }
                // Nothing to send now. While items are still held the next
                // round comes anyway (and keeps the backoff); otherwise what
                // is shown is what should be.
                None => {
                    if plan.next.is_none() {
                        tree.retry = None;
                    }
                    None
                }
            };
            due = match (plan.next, retry_at) {
                (Some(next), Some(retry)) => next.min(retry),
                (Some(next), None) => next,
                (None, Some(retry)) => retry,
                (None, None) if tree.dirty => {
                    tree.window_start = Some(now);
                    now + timing.hold
                }
                (None, None) => {
                    tree.running = false;
                    if tree.shown.is_none() && tree.first_seen.is_empty() {
                        state.trees.remove(&root);
                    }
                    return;
                }
            };
        }
    }

    async fn push(&self, root: &str, sink: &dyn Sink, outgoing: Outgoing) -> Pushed {
        if !sink.present().await {
            tracing::debug!(
                root_session_id = root,
                "needs-you: push-client is not registered; no push"
            );
            return Pushed::Absent;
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
                    tree.shown = outgoing.shown.clone();
                }
                let store = self.store.get().cloned();
                if let Some(store) = store
                    && let Err(error) = store.save(root, outgoing.shown.as_ref()).await
                {
                    tracing::warn!(root_session_id = root, %error, "needs-you: could not keep what the notification shows");
                }
                Pushed::Sent
            }
            Err(error) => {
                tracing::warn!(root_session_id = root, kind = outgoing.kind, %error, "needs-you: push-client::send failed; retrying with backoff");
                Pushed::Failed(outgoing.ttl_s)
            }
        }
    }

    /// Install a hook run once between reading the index and deciding.
    #[cfg(test)]
    fn set_after_read(&self, hook: Hook) {
        *self.after_read.lock().unwrap() = Some(hook);
    }

    #[cfg(test)]
    fn after_read(&self) {
        let hook = self.after_read.lock().unwrap().take();
        if let Some(mut hook) = hook {
            hook();
        }
    }

    /// The trees with a flush pending or something shown (tests).
    #[cfg(test)]
    fn trees(&self) -> usize {
        self.lock().trees.len()
    }
}

/// What to push for `root` now, and when to look again.
fn decide(
    tree: &mut TreeState,
    root: &str,
    items: &[Item],
    now: Instant,
    boot_ms: i64,
    timing: &Timing,
) -> Plan {
    for item in items {
        tree.first_seen.entry(item.id.clone()).or_insert(now);
    }
    tree.first_seen
        .retain(|id, _| items.iter().any(|item| item.id == *id));
    let due = |item: &Item| tree.first_seen[&item.id] + timing.hold;
    let eligible: Vec<&Item> = items.iter().filter(|item| due(item) <= now).collect();
    let earliest_young = items.iter().map(due).filter(|at| *at > now).min();
    let window_start = tree.window_start.unwrap_or(now);
    if let Some(young) = earliest_young {
        let deadline = window_start + timing.coalesce_max;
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
    let digest = digest(&payload);
    let fresh = eligible.iter().any(|item| {
        !shown.is_some_and(|shown| shown.ids.contains(&item.id)) && item.since_ms >= boot_ms
    });
    let kind = if fresh {
        "alert"
    } else if shown.is_none_or(|shown| shown.digest != digest) {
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
        payload,
        shown: Some(Shown { ids, digest }),
    })
}

/// The payload of contract §10.2 (push-client adds `v`, `kind` and
/// `at_ms`): the tree's oldest item, how many there are, and its quick calls
/// when it is alone, normal risk, and they are calls a notification may run.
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
    // A high-risk item never carries actions, whatever set them: the push
    // path keeps the invariant itself (review item 11).
    if count == 1
        && lead.risk == Risk::Normal
        && let Some(quick) = &lead.quick
        && QUICK_FUNCTIONS.contains(&quick.allow.function_id.as_str())
        && QUICK_FUNCTIONS.contains(&quick.deny.function_id.as_str())
    {
        payload["quick"] = json!(quick);
    }
    payload
}

/// Push Needs-you changes through `push-client::send` from now on, from
/// what the notifications showed before this boot.
pub async fn attach(deps: &crate::deps::Deps) {
    deps.needs_you
        .push
        .attach(
            &deps.needs_you,
            Arc::new(BusSink {
                iii: deps.iii.clone(),
                functions: deps.functions.clone(),
            }),
            Arc::new(BusShownStore {
                iii: deps.iii.clone(),
            }),
            crate::types::message::AgentMessage::now_ms(),
        )
        .await;
}

#[cfg(test)]
mod tests;
