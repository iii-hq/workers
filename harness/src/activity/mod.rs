//! The harness as an activity provider of the local control plane
//! (ARCHITECTURE §2, §3, §5.5, §6.3, §6.4; contracts C1–C11).
//!
//! * [`context`]: the Execution Context of a session, stored at creation and
//!   restored for every turn step.
//! * [`opener`]: who opened a session that was made before its first message.
//! * this module: provider `harness`, kind `agent.session`. A session is one
//!   activity, `external_id` = its id. The snapshot lists every session that
//!   is not finished (and those finished since `since_ms`); an `upsert` goes
//!   out after the state a session-manager event reported is committed, and
//!   only when something observes `harness::activities::on-changed`. `stop`
//!   is the one action: `harness::stop` with `keep_job_ids`.
//! * [`attention`]: needs-you items as attention items, and the answers.
//! * [`admission`]: the control plane's say before a sub-agent starts.
//! * [`start`]: new root sessions sent from iii cloud.
//! * [`record`]: the pure mapping from a session to its record.

pub mod admission;
pub mod attention;
pub mod context;
pub mod conversation;
pub(crate) mod opener;
pub mod record;
pub mod start;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use futures_util::StreamExt as _;
use iii_activity::channel;
use iii_activity::{
    ActivityRecord, CommandRequest, CommandResponse, EventOp, Handlers, InspectRequest,
    InspectResponse, ObservedState, ProviderManifest, ProviderRuntime, RespondRequest,
    RespondResponse, SnapshotPage, SnapshotRequest, Usage,
};
use iii_sdk::{Capture, IIIClient, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::call::ResultData;
use crate::clients::session::SessionSummary;
use crate::context_items::files;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::events::{NeedsYouEvent, NeedsYouOp};
use crate::locks::SessionLocks;
use crate::needs_you::{ItemKind, ListRequest};
use crate::observed::{Delivered, delivered_event};
use crate::observers::{Kept, keep};
use record::{Facts, Waiting, Workspace};

/// Observer target of `session::on-status-changed`.
pub const ON_STATUS_ID: &str = "harness::activity::on-session-status";
pub const ON_STATUS_DESC: &str =
    "Internal: publishes a session's state to the local control plane. Not called directly.";
/// Observer target of `session::on-meta-updated`.
pub const ON_META_ID: &str = "harness::activity::on-session-meta";
pub const ON_META_DESC: &str = "Internal: publishes a session's title and metadata to the local control plane. Not called directly.";
const STATUS_SOURCE: &str = "session::on-status-changed";
const META_SOURCE: &str = "session::on-meta-updated";

/// Sessions a snapshot reads at most from session-manager.
const SCAN_MAX: usize = 20_000;
/// Records in a snapshot page when the request does not say.
const PAGE_DEFAULT: usize = 500;
const PAGE_MAX: usize = 1_000;
/// How many sessions' usage a snapshot measures at once.
const USAGE_CONCURRENCY: usize = 8;

/// What the harness keeps for its provider: the runtime once registered, the
/// facts of the sessions it has published, and the last record sent for each.
#[derive(Clone, Default)]
pub struct Hub {
    inner: Arc<Inner>,
}

#[derive(Default)]
struct Inner {
    runtime: OnceLock<ProviderRuntime>,
    facts: Mutex<HashMap<String, Facts>>,
    sent: Mutex<HashMap<String, ActivityRecord>>,
    /// The attention id each open item was sent with, by item id.
    items: Mutex<HashMap<String, String>>,
    /// Leases of sub-agents already released.
    released: Mutex<HashSet<String>>,
    /// One writer per session: rebuild and emit in order.
    locks: SessionLocks,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What changed in a session, as an event said.
enum Change {
    Status {
        status: String,
        reason: Option<String>,
        /// When session-manager changed it (the event's `timestamp`).
        at: i64,
    },
    /// It says nothing of when: a name or a summary written after a session
    /// ended does not make it end later.
    Meta {
        title: String,
        metadata: Option<Map<String, Value>>,
        harness: Option<String>,
    },
    /// Something else that shows in the record (an item opened or closed).
    Recheck,
}

impl Hub {
    fn runtime(&self) -> Option<&ProviderRuntime> {
        self.inner.runtime.get()
    }

    /// The runtime, when it is registered and something observes its events.
    fn observed(&self, deps: &Deps) -> Option<&ProviderRuntime> {
        let runtime = self.runtime()?;
        if deps.iii.is_observed(&runtime.manifest().events) {
            Some(runtime)
        } else {
            // Nobody listens: what was kept would go stale, so keep nothing.
            lock(&self.inner.facts).clear();
            lock(&self.inner.sent).clear();
            lock(&self.inner.items).clear();
            None
        }
    }

    /// Applies `change` to what is known of the session (loading it first
    /// when it is not), rebuilds its record and sends it when it differs
    /// from the last one sent.
    async fn publish(&self, deps: &Deps, session_id: &str, change: Change) {
        let Some(runtime) = self.observed(deps) else {
            return;
        };
        let _one_at_a_time = self.inner.locks.guard(session_id).await;
        let known = lock(&self.inner.facts).get(session_id).cloned();
        let mut facts = match known {
            Some(facts) => facts,
            None => match load_facts(deps, session_id).await {
                Some(facts) => facts,
                None => return,
            },
        };
        let before_status = facts.status.clone();
        let usage_due = match change {
            Change::Status { status, reason, at } => {
                status_changed(deps, session_id, &mut facts, status, reason, at).await;
                facts.status != "working" && (facts.usage.is_none() || before_status == "working")
            }
            Change::Meta {
                title,
                metadata,
                harness,
            } => {
                facts.title = title;
                if let Some(metadata) = metadata {
                    facts.workspace = Workspace::of(&metadata).await;
                    facts.metadata = metadata;
                }
                if harness.is_some() {
                    facts.harness = harness;
                }
                false
            }
            Change::Recheck => false,
        };
        if usage_due || facts.usage.is_none() {
            facts.usage = usage_of(deps, session_id).await.or(facts.usage);
        }
        learn_asked(deps, session_id, &mut facts).await;
        lock(&self.inner.facts).insert(session_id.to_owned(), facts.clone());
        if facts.status != "working" {
            self.release_lease(deps, &facts).await;
        }
        let record = record::build_record(session_id, &facts, waiting_of(deps, session_id).await);
        let unchanged = lock(&self.inner.sent)
            .get(&record.id)
            .is_some_and(|sent| record::same_record(sent, &record));
        if unchanged {
            return;
        }
        let mut sent = record.clone();
        sent.revision = runtime.emit_upsert(record).await;
        lock(&self.inner.sent).insert(sent.id.clone(), sent);
    }

    /// The sub-agent's lease goes back when its turn ends (§6.4): the
    /// control plane also releases on a terminal state, and releasing twice
    /// is harmless.
    async fn release_lease(&self, deps: &Deps, facts: &Facts) {
        let Some(lease) = admission::lease_of(&facts.metadata) else {
            return;
        };
        if !lock(&self.inner.released).insert(lease.clone()) {
            return;
        }
        iii_activity::admission::release(&deps.iii, &lease).await;
    }

    /// A session was deleted: what was published as running is now stopped.
    pub async fn session_deleted(&self, deps: &Deps, session_id: &str) {
        let Some(runtime) = self.observed(deps) else {
            return;
        };
        let _one_at_a_time = self.inner.locks.guard(session_id).await;
        lock(&self.inner.facts).remove(session_id);
        let id = context::session_activity_id(session_id);
        let Some(mut record) = lock(&self.inner.sent).remove(&id) else {
            return;
        };
        if record.reason.as_deref() == Some("deleted") {
            return;
        }
        let now = iii_activity::now_ms();
        record.observed_state = ObservedState::Stopped;
        record.desired_state = iii_activity::DesiredState::Stopped;
        record.reason = Some("deleted".into());
        record.capabilities.clear();
        record.finished_at = Some(now);
        record.last_seen_at = now;
        let mut sent = record.clone();
        sent.revision = runtime.emit_upsert(record).await;
        lock(&self.inner.sent).insert(sent.id.clone(), sent);
    }

    /// What `harness::on-needs-you` announced: each item that opened is set
    /// and each that closed is cleared as an attention item, and the
    /// activity of the session it waits on is published again (`waiting`).
    pub async fn needs_you_changed(&self, deps: &Deps, events: &[NeedsYouEvent]) {
        let Some(runtime) = self.observed(deps) else {
            return;
        };
        let ns = crate::clients::engine::own_namespace();
        for event in events {
            match event.op {
                NeedsYouOp::Set => {
                    let Some(item) = deps.needs_you.get(&event.item_id) else {
                        continue;
                    };
                    let shape = ask_shape(deps, &item).await;
                    let project = self.project_of(deps, &item.session_id).await;
                    if let Some(record) = attention::record(&ns, &item, project, shape.as_ref()) {
                        let before = self.item_sent(&item.id, &record.id);
                        if let Some(before) = before.filter(|before| *before != record.id) {
                            runtime.emit_attention_clear(&before).await;
                        }
                        runtime.emit_attention_set(record).await;
                    }
                    self.publish(deps, &item.session_id, Change::Recheck).await;
                }
                NeedsYouOp::Clear => {
                    // The item moved to another tree: it is still open.
                    if deps.needs_you.get(&event.item_id).is_some() {
                        continue;
                    }
                    let Some((id, session_id)) = attention::clear_target(&ns, &event.item_id)
                    else {
                        continue;
                    };
                    let sent = lock(&self.inner.items).remove(&event.item_id);
                    if let Some(id) = sent.or(id) {
                        runtime.emit_attention_clear(&id).await;
                    }
                    self.publish(deps, &session_id, Change::Recheck).await;
                }
            }
        }
    }

    /// A person answered a call the gate held (`approval::on-answered`),
    /// wherever they did it: the Chat, a terminal, a channel or from here.
    pub async fn hold_answered(&self, deps: &Deps, event: &Value) {
        let ns = crate::clients::engine::own_namespace();
        if let Some((id, allowed)) = attention::answered_hold(&ns, event) {
            self.answered(deps, &id, allowed).await;
        }
    }

    /// A person answered a worker's card that asked for leave: what they
    /// decided, as the worker that asked read it.
    pub async fn card_answered(&self, deps: &Deps, card: &crate::ask_store::Entry, allowed: bool) {
        let ns = crate::clients::engine::own_namespace();
        let id = attention::ask_attention_id(&ns, &card.session_id, &card.question_id);
        self.answered(deps, &id, allowed).await;
    }

    /// A person answered a question of an agent, or `dismissed` it: that they
    /// did, never what they said, but for one that they left to the agent.
    pub async fn question_answered(
        &self,
        deps: &Deps,
        card: &crate::ask_store::Entry,
        dismissed: bool,
    ) {
        if let Some(runtime) = self.observed(deps) {
            let ns = crate::clients::engine::own_namespace();
            let id = attention::ask_attention_id(&ns, &card.session_id, &card.question_id);
            let answers = card.answers.as_deref().unwrap_or_default();
            if !dismissed && crate::ask_store::all_left(answers) {
                runtime.emit_question_left(&id).await;
            }
            runtime.emit_question_answered(&id, dismissed).await;
        }
    }

    async fn answered(&self, deps: &Deps, attention_id: &str, allowed: bool) {
        if let Some(runtime) = self.observed(deps) {
            runtime.emit_attention_answered(attention_id, allowed).await;
        }
    }

    /// What a fix did in a session with no approval: a line of the activity's
    /// history for each file it changed, and one for what it sent. Which file,
    /// and what was sent, stay in the chat.
    pub async fn fix_did(
        &self,
        deps: &Deps,
        session_id: &str,
        function_id: &str,
        annotations: &Map<String, Value>,
        arguments: &Value,
        data: &ResultData,
    ) {
        if let Some((op, times)) = done_by_a_fix(function_id, annotations, arguments, data) {
            self.tell_of_a_fix(deps, session_id, op, times).await;
        }
    }

    /// Tells `op` of the session's activity `times` times, while anyone observes.
    pub(crate) async fn tell_of_a_fix(
        &self,
        deps: &Deps,
        session_id: &str,
        op: EventOp,
        times: usize,
    ) {
        let Some(runtime) = self.observed(deps) else {
            return;
        };
        let id = context::session_activity_id(session_id);
        for _ in 0..times {
            runtime.emit_fix_did(&id, op).await;
        }
    }

    /// Keeps the attention id an item is sent with, and gives the one before.
    fn item_sent(&self, item_id: &str, id: &str) -> Option<String> {
        lock(&self.inner.items).insert(item_id.to_owned(), id.to_owned())
    }

    async fn project_of(&self, deps: &Deps, session_id: &str) -> Option<String> {
        let known = lock(&self.inner.facts)
            .get(session_id)
            .map(|facts| context::project_id(&facts.metadata));
        match known {
            Some(project) => project,
            None => deps
                .session()
                .await
                .metadata_of(session_id)
                .await
                .ok()
                .flatten()
                .and_then(|metadata| context::project_id(&metadata)),
        }
    }
}

/// The shape of the card a question item stands for.
async fn ask_shape(deps: &Deps, item: &crate::needs_you::Item) -> Option<attention::AskShape> {
    if item.kind != ItemKind::Question {
        return None;
    }
    let question = item.reference.question_id.as_deref()?;
    match crate::ask_store::find(deps, &item.session_id, question).await {
        Ok(Some(entry)) => Some(attention::AskShape::of(&entry)),
        _ => None,
    }
}

/// The facts of one session as session-manager has them now.
async fn load_facts(deps: &Deps, session_id: &str) -> Option<Facts> {
    let summary = deps.session().await.summary(session_id).await.ok()??;
    Some(facts_of(summary).await)
}

async fn facts_of(summary: SessionSummary) -> Facts {
    let metadata = summary.metadata.unwrap_or_default();
    Facts {
        title: summary.title,
        asked: None,
        harness: summary.harness,
        status: summary.status.unwrap_or_else(|| "idle".into()),
        status_reason: summary.status_reason,
        status_at: summary.updated_at,
        workspace: Workspace::of(&metadata).await,
        metadata,
        created_at: summary.created_at,
        updated_at: summary.updated_at,
        usage: None,
    }
}

/// Reads what was asked of a session with no title, once: the first message a person or an agent
/// sent it. While there is none yet, the next change of the session looks again.
pub(crate) async fn learn_asked(deps: &Deps, session_id: &str, facts: &mut Facts) {
    if !facts.untitled() || facts.asked.is_some() {
        return;
    }
    match deps.session().await.first_message(session_id).await {
        Ok(asked) => facts.asked = asked.map(|text| record::start_of(&text)),
        Err(error) => tracing::debug!(session_id, %error, "could not read what was asked"),
    }
}

/// The session's own cumulative usage (C4), when the harness can measure it.
async fn usage_of(deps: &Deps, session_id: &str) -> Option<Usage> {
    let measured = crate::functions::metrics::handle(
        deps,
        crate::functions::metrics::SessionMetricsRequestV1 {
            root_session_id: session_id.to_owned(),
            omit_context: true,
            subtree: true,
            omit_traces: true,
        },
    )
    .await
    .ok()?;
    let row = measured
        .by_session
        .into_iter()
        .find(|row| row.session_id == session_id)?;
    Some(Usage {
        input_tokens: row.input_tokens.unwrap_or(0),
        output_tokens: row.output_tokens.unwrap_or(0),
        cost_usd: row.cost_usd,
    })
}

/// What waits on the session's person right now (the needs-you index), and
/// whether a live observer will wake it.
async fn waiting_of(deps: &Deps, session_id: &str) -> Waiting {
    let items = deps
        .needs_you
        .list(&ListRequest {
            session_id: Some(session_id.to_owned()),
            root_session_id: None,
        })
        .items;
    let wake = match deps.bindings().await.list_for_owner(session_id).await {
        Ok(bindings) => crate::functions::observers_list::notifies(&bindings, session_id),
        Err(_) => false,
    };
    Waiting {
        approval: items.iter().any(|item| item.kind == ItemKind::Approval),
        other: items.iter().any(|item| item.kind != ItemKind::Approval),
        wake,
    }
}

// --- registration ---------------------------------------------------------

/// Registers provider `harness`: `harness::activities::{snapshot, on-changed,
/// command, respond, inspect}`. Called once from `register_all`.
pub fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    let manifest = ProviderManifest::new(context::PROVIDER, env!("CARGO_PKG_VERSION"))
        .kind(record::kind_manifest());
    let handlers = Handlers::new({
        let deps = deps.clone();
        move |request| {
            let deps = deps.clone();
            async move { snapshot(&deps, request).await.map_err(iii_sdk::Error::from) }
        }
    })
    .command({
        let deps = deps.clone();
        move |request| {
            let deps = deps.clone();
            async move { command(&deps, request).await }
        }
    })
    .start({
        let deps = deps.clone();
        move |request| {
            let deps = deps.clone();
            async move { start::start(&deps, request).await }
        }
    })
    .message({
        let deps = deps.clone();
        move |request| {
            let deps = deps.clone();
            async move { conversation::message(&deps, request).await }
        }
    })
    .transcript({
        let deps = deps.clone();
        move |request| {
            let deps = deps.clone();
            async move { conversation::transcript(&deps, request).await }
        }
    })
    .respond({
        let deps = deps.clone();
        move |request| {
            let deps = deps.clone();
            async move { attention_respond(&deps, request).await }
        }
    })
    .inspect({
        let deps = deps.clone();
        move |request| {
            let deps = deps.clone();
            async move { inspect(&deps, request).await.map_err(iii_sdk::Error::from) }
        }
    });
    let runtime = ProviderRuntime::register(iii, manifest, handlers);
    // `register` runs once per process; a second call keeps the first.
    let _ = deps.activity.inner.runtime.set(runtime);
    // A wake armed or spent changes a finished session between `waiting`
    // and `completed`: publish it again on each change of its observers.
    let (changes, mut changed) = tokio::sync::mpsc::unbounded_channel::<String>();
    deps.events.listen_to_observer_changes(changes);
    let deps = deps.clone();
    tokio::spawn(async move {
        while let Some(session_id) = changed.recv().await {
            deps.activity
                .publish(&deps, &session_id, Change::Recheck)
                .await;
        }
    });
}

/// The observers that keep the provider current: session-manager's status
/// and metadata events. Kept for the life of the worker (observed again when
/// the engine disposes them while the harness was away).
pub fn observe_sessions(iii: &IIIClient) -> Vec<Kept> {
    [(STATUS_SOURCE, ON_STATUS_ID), (META_SOURCE, ON_META_ID)]
        .into_iter()
        .map(|(source, target)| {
            let iii = iii.clone();
            keep(move || {
                let handle =
                    iii.observe(Source::function(source).capture([Capture::Output]), target);
                let logged = handle.clone();
                tokio::spawn(async move {
                    if let Err(error) = logged.ready().await {
                        tracing::warn!(source, observer = %logged.id(), %error, "activity observer failed");
                    }
                });
                handle
            })
        })
        .collect()
}

// --- observer targets -------------------------------------------------------

/// `session::on-status-changed`, the fields the provider reads.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct StatusEvent {
    pub session_id: String,
    pub status: String,
    #[serde(default)]
    pub status_reason: Option<String>,
    /// When it changed, ms since the epoch.
    #[serde(default)]
    pub timestamp: i64,
}

/// A status change, at the time session-manager made it: the session last
/// changed then, so a session that ends says it finished then, not when the
/// harness first read it (D-35).
///
/// The events come in no order: "stopping" may land after the end it announced,
/// and nothing follows it. One that is not newer than what is known does not
/// say what the session is, so session-manager is asked (D-116).
async fn status_changed(
    deps: &Deps,
    session_id: &str,
    facts: &mut Facts,
    status: String,
    reason: Option<String>,
    at: i64,
) {
    if at > facts.status_at {
        facts.status = status;
        facts.status_reason = reason;
        facts.status_at = at;
        facts.updated_at = facts.updated_at.max(at);
    } else if (&facts.status, &facts.status_reason) != (&status, &reason) {
        match deps.session().await.summary(session_id).await {
            Ok(Some(now)) => {
                facts.status = now.status.unwrap_or_else(|| "idle".into());
                facts.status_reason = now.status_reason;
                facts.status_at = now.updated_at;
                facts.updated_at = facts.updated_at.max(now.updated_at);
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(session_id, %error, "could not read a session whose events came out of order")
            }
        }
    }
}

/// `session::on-meta-updated`, the fields the provider reads.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct MetaEvent {
    pub session_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub metadata: Option<Map<String, Value>>,
    #[serde(default)]
    pub harness: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Ack {
    pub ok: bool,
}

pub async fn on_status(
    deps: &Deps,
    delivered: Delivered<StatusEvent>,
) -> Result<Ack, HarnessError> {
    if let Some(event) = delivered_event(delivered) {
        deps.activity
            .publish(
                deps,
                &event.session_id,
                Change::Status {
                    status: event.status,
                    reason: event.status_reason,
                    at: event.timestamp,
                },
            )
            .await;
    }
    Ok(Ack { ok: true })
}

pub async fn on_meta(deps: &Deps, delivered: Delivered<MetaEvent>) -> Result<Ack, HarnessError> {
    if let Some(event) = delivered_event(delivered) {
        deps.activity
            .publish(
                deps,
                &event.session_id,
                Change::Meta {
                    title: event.title,
                    metadata: event.metadata,
                    harness: event.harness,
                },
            )
            .await;
    }
    Ok(Ack { ok: true })
}

// --- snapshot -----------------------------------------------------------------

/// Every session that is not finished, those finished since `since_ms`, and
/// every session something waits on, as records; the open attention items
/// with the first page. Ordered by id, paged by offset.
pub(crate) async fn snapshot(
    deps: &Deps,
    request: SnapshotRequest,
) -> Result<SnapshotPage, HarnessError> {
    let session = deps.session().await;
    let mut found: HashMap<String, SessionSummary> = HashMap::new();
    scan(&session, json!({ "status": "working" }), None, &mut found).await?;
    if let Some(since) = request.since_ms {
        scan(
            &session,
            json!({ "order": "updated_desc" }),
            Some(since),
            &mut found,
        )
        .await?;
    }
    let all = deps.needs_you.list(&ListRequest::default()).items;
    for item in &all {
        if !found.contains_key(&item.session_id)
            && let Some(summary) = session.summary(&item.session_id).await?
        {
            found.insert(item.session_id.clone(), summary);
        }
    }
    // A session a live observer will notify is not finished either (`awaiting_event`).
    let observing = crate::functions::observers_list::waiting(
        deps,
        crate::functions::observers_list::ObserversWaitingRequest::default(),
    )
    .await
    .map(|response| response.sessions)
    .unwrap_or_default();
    for waiting in observing {
        if !found.contains_key(&waiting.session_id)
            && let Some(summary) = session.summary(&waiting.session_id).await?
        {
            found.insert(waiting.session_id, summary);
        }
    }
    let mut ids: Vec<String> = found.keys().cloned().collect();
    ids.sort();
    let (offset, end) = page_bounds(ids.len(), request.cursor.as_deref(), request.limit);

    let page: Vec<SessionSummary> = ids[offset..end]
        .iter()
        .filter_map(|id| found.get(id).cloned())
        .collect();
    let hub = &deps.activity.inner;
    let activities = futures_util::stream::iter(page.into_iter().map(|summary| async move {
        let id = summary.session_id.clone();
        // An event of this session waits, or it would be undone by what is written here.
        let _one_at_a_time = hub.locks.guard(&id).await;
        let known = lock(&hub.facts).get(&id).cloned();
        let mut facts = match known {
            Some(mut facts) => {
                // As an event would say it: one that was lost shows here.
                let before = facts.status.clone();
                let status = summary.status.unwrap_or_else(|| "idle".into());
                let (reason, at) = (summary.status_reason, summary.updated_at);
                status_changed(deps, &id, &mut facts, status, reason, at).await;
                if facts.status != before {
                    facts.usage = usage_of(deps, &id).await.or(facts.usage);
                }
                facts
            }
            None => {
                let mut facts = facts_of(summary).await;
                facts.usage = usage_of(deps, &id).await;
                facts
            }
        };
        learn_asked(deps, &id, &mut facts).await;
        let mut record = record::build_record(&id, &facts, waiting_of(deps, &id).await);
        lock(&hub.facts).insert(id, facts);
        record.revision = deps.activity.runtime().map_or(0, ProviderRuntime::seq);
        // What the control plane now holds: later events dedupe against it.
        lock(&hub.sent).insert(record.id.clone(), record.clone());
        record
    }))
    .buffered(USAGE_CONCURRENCY)
    .collect::<Vec<_>>()
    .await;

    let mut attention = Vec::new();
    if offset == 0 {
        let ns = crate::clients::engine::own_namespace();
        for item in &all {
            let shape = ask_shape(deps, item).await;
            let project = deps.activity.project_of(deps, &item.session_id).await;
            if let Some(record) = attention::record(&ns, item, project, shape.as_ref()) {
                deps.activity.item_sent(&item.id, &record.id);
                attention.push(record);
            }
        }
    }
    Ok(SnapshotPage {
        activities,
        attention,
        cursor: (end < ids.len()).then(|| end.to_string()),
    })
}

/// The slice of `total` sorted ids a request names: from its cursor (an
/// offset) for `limit` records, 500 by default and 1000 at most.
fn page_bounds(total: usize, cursor: Option<&str>, limit: Option<u32>) -> (usize, usize) {
    let offset = cursor
        .and_then(|cursor| cursor.parse::<usize>().ok())
        .unwrap_or(0)
        .min(total);
    let limit = limit
        .map_or(PAGE_DEFAULT, |limit| limit as usize)
        .clamp(1, PAGE_MAX);
    (offset, (offset + limit).min(total))
}

/// Whether a session last updated at `updated_at` is in a scan that reads
/// back to `since` (the list is newest first, so the first older one ends it).
fn updated_since(updated_at: i64, since: Option<i64>) -> bool {
    since.is_none_or(|since| updated_at >= since)
}

/// Pages of `session::list` for `filter` into `found`: all of them, or,
/// with `since`, the ones updated at or after it (the list is newest first).
async fn scan(
    session: &crate::clients::SessionClient,
    filter: Value,
    since: Option<i64>,
    found: &mut HashMap<String, SessionSummary>,
) -> Result<(), HarnessError> {
    let mut cursor: Option<String> = None;
    let mut seen = HashSet::new();
    loop {
        let mut payload = filter.clone();
        payload["limit"] = json!(500);
        if let Some(cursor) = &cursor {
            payload["cursor"] = json!(cursor);
        }
        let (page, next) = session.list_page(payload).await?;
        let mut reached_older = false;
        for summary in page {
            if !updated_since(summary.updated_at, since) {
                reached_older = true;
                continue;
            }
            found.insert(summary.session_id.clone(), summary);
        }
        match next {
            Some(next) if !reached_older && found.len() < SCAN_MAX && seen.insert(next.clone()) => {
                cursor = Some(next);
            }
            _ => return Ok(()),
        }
    }
}

// --- command, respond, inspect --------------------------------------------------

/// `stop`: `harness::stop {session_id, quiet_deadlines: true, keep_job_ids}`.
async fn command(deps: &Deps, request: CommandRequest) -> Result<CommandResponse, iii_sdk::Error> {
    if request.kind != context::KIND {
        return Ok(CommandResponse::refused(
            "unknown_kind",
            "this provider only runs actions on agent sessions",
        ));
    }
    if request.action != "stop" {
        return Ok(CommandResponse::refused(
            "unsupported_action",
            "an agent session can only be stopped",
        ));
    }
    let stop = crate::functions::stop::StopRequest {
        session_id: request.external_id,
        turn_id: None,
        quiet_deadlines: true,
        keep_job_ids: request.keep_external_ids,
    };
    Ok(match crate::functions::stop::handle(deps, stop).await {
        Ok(answer) if answer.stopping => CommandResponse::accepted(),
        Ok(_) => CommandResponse::refused("not_running", "the session has no turn to stop"),
        Err(error) => CommandResponse::failed("stop_failed", &error.to_string()),
    })
}

/// C6: `approve` / `deny` → `approval::resolve`; `answer` and `dismiss` →
/// `harness::ask::answer` / `dismiss` with `by.channel = "control-plane"`.
async fn attention_respond(
    deps: &Deps,
    request: RespondRequest,
) -> Result<RespondResponse, iii_sdk::Error> {
    let ns = crate::clients::engine::own_namespace();
    let Some(target) =
        attention::parse_attention_id(&ns, &request.attention_id, request.external_id.as_deref())
    else {
        return Ok(RespondResponse::refused(
            "unknown_attention",
            "this item does not belong to the harness",
        ));
    };
    let by = answer_by(&request.by.actor.id);
    let theirs = crate::functions::send::relayed_from_the_person(&request.by);
    let outcome = match route(target, request.action_id.as_str()) {
        Route::Resolve {
            item_id,
            since_ms,
            allow,
        } => resolve_approval(deps, &item_id, since_ms, allow).await,
        Route::Answer {
            session_id,
            question_id,
        } => {
            let input = request.input.as_ref();
            answer_ask(deps, &session_id, &question_id, input, by, theirs).await
        }
        Route::Dismiss {
            session_id,
            question_id,
        } => crate::ask_store::dismiss(
            deps,
            crate::ask_store::DismissRequest {
                session_id,
                question_id,
                by,
            },
        )
        .await
        .map(|_| ())
        .map_err(Refusal::from),
        Route::Unsupported => Err(Refusal::new(
            "unsupported_action",
            "this item does not take that action",
        )),
    };
    Ok(match outcome {
        Ok(()) => RespondResponse::completed(),
        Err(refusal) => RespondResponse {
            standing: refusal.standing,
            ..RespondResponse::refused(refusal.reason, &refusal.message)
        },
    })
}

/// Who answered: the Activity page, on behalf of `actor_id`.
fn answer_by(actor_id: &Option<String>) -> crate::ask_store::AnswerBy {
    crate::ask_store::AnswerBy {
        channel: crate::ask_store::Channel::ControlPlane,
        user: actor_id.clone(),
    }
}

/// Where an action on an attention item goes (C6).
#[derive(Debug, PartialEq, Eq)]
enum Route {
    /// `approval::resolve` with `allow` or `deny`.
    Resolve {
        item_id: String,
        since_ms: Option<i64>,
        allow: bool,
    },
    /// `harness::ask::answer`.
    Answer {
        session_id: String,
        question_id: String,
    },
    /// `harness::ask::dismiss`.
    Dismiss {
        session_id: String,
        question_id: String,
    },
    Unsupported,
}

fn route(target: attention::Target, action_id: &str) -> Route {
    match (target, action_id) {
        (attention::Target::NeedsYou { item_id, since_ms }, "approve" | "deny") => Route::Resolve {
            item_id,
            since_ms,
            allow: action_id == "approve",
        },
        (
            attention::Target::Ask {
                session_id,
                question_id,
            },
            "answer",
        ) => Route::Answer {
            session_id,
            question_id,
        },
        (
            attention::Target::Ask {
                session_id,
                question_id,
            },
            "dismiss",
        ) => Route::Dismiss {
            session_id,
            question_id,
        },
        _ => Route::Unsupported,
    }
}

/// The `approval::resolve` request for a held call.
fn resolve_payload(
    session_id: &str,
    call_id: &str,
    allow: bool,
    namespace: Option<String>,
    since_ms: Option<i64>,
) -> Value {
    let mut payload = json!({
        "session_id": session_id,
        "function_call_id": call_id,
        "decision": if allow { "allow" } else { "deny" },
    });
    if let Some(namespace) = namespace {
        payload["namespace"] = json!(namespace);
    }
    // What the person read: the gate answers `resolved: false` when the call
    // is held for something else by now.
    if let Some(since_ms) = since_ms {
        payload["pending_at"] = json!(since_ms);
    }
    payload
}

const NOT_WAITING: &str = "the approval is no longer waiting";

struct Refusal {
    reason: &'static str,
    message: String,
    /// The decision that came first, as approval-gate says it.
    standing: Option<String>,
}

impl Refusal {
    fn new(reason: &'static str, message: &str) -> Self {
        Self {
            reason,
            message: message.to_owned(),
            standing: None,
        }
    }

    /// `answer` of approval-gate decided nothing: the call was settled
    /// elsewhere, or is held for something else.
    fn decided_before(answer: &Value) -> Self {
        let standing = answer["standing"].as_str();
        let said = channel::decided_before(standing);
        Self {
            standing: standing.map(str::to_owned),
            ..Self::new("not_open", said.unwrap_or(NOT_WAITING))
        }
    }

    /// Nobody said that the answer was taken, for `error`: the item stays open
    /// to try again. The person reads what happened, never the error.
    fn unanswered(error: &impl std::fmt::Display) -> Self {
        tracing::warn!(%error, "an answer to an item was not taken");
        let reason = match channel::may_have_counted(error) {
            true => channel::NO_ANSWER,
            false => "failed",
        };
        Self::new(reason, channel::unanswered(error))
    }
}

impl From<HarnessError> for Refusal {
    /// A card that is no longer open is a refusal; anything else the
    /// caller may try again.
    fn from(error: HarnessError) -> Self {
        match error {
            HarnessError::InvalidRequest(_) => Self::new("not_open", &error.to_string()),
            _ => Self::unanswered(&error),
        }
    }
}

async fn answer_ask(
    deps: &Deps,
    session_id: &str,
    question_id: &str,
    input: Option<&Value>,
    by: crate::ask_store::AnswerBy,
    by_person: bool,
) -> Result<(), Refusal> {
    let entry = crate::ask_store::find(deps, session_id, question_id)
        .await?
        .ok_or_else(|| Refusal::new("not_open", "the question is no longer open"))?;
    let answers = attention::answers_from_input(&entry, input).map_err(|reason| match reason {
        "answer_each" => Refusal::new(
            "invalid_input",
            "this card has several questions: it takes one answer for each, in order, all at once",
        ),
        _ => Refusal::new(reason, "the answer is empty"),
    })?;
    crate::ask_store::answer(
        deps,
        crate::ask_store::AnswerRequest {
            session_id: session_id.to_owned(),
            question_id: question_id.to_owned(),
            answers: Some(answers),
            dismissed: false,
            by,
        },
        by_person,
    )
    .await?;
    Ok(())
}

async fn resolve_approval(
    deps: &Deps,
    item_id: &str,
    since_ms: Option<i64>,
    allow: bool,
) -> Result<(), Refusal> {
    let gone = || Refusal::new("not_open", NOT_WAITING);
    let item = deps
        .needs_you
        .get(item_id)
        .filter(|item| item.kind == ItemKind::Approval)
        .filter(|item| since_ms.is_none_or(|since_ms| since_ms == item.since_ms))
        .ok_or_else(gone)?;
    let call_id = item.reference.function_call_id.clone().ok_or_else(gone)?;
    let namespace =
        crate::needs_you::approvals::namespace_of(deps, &item.session_id, &call_id).await;
    let payload = resolve_payload(&item.session_id, &call_id, allow, namespace, since_ms);
    let timeout_ms = deps.cfg().await.dispatch_timeout_ms;
    let answer = deps
        .iii
        .call(iii_sdk::protocol::CallRequest {
            function_id: crate::needs_you::approvals::RESOLVE_FN.into(),
            payload,
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await
        .map_err(|error| Refusal::unanswered(&error))?;
    match answer["resolved"] == false {
        true => Err(Refusal::decided_before(&answer)),
        false => Ok(()),
    }
}

/// Local details for the session's screen: what the turn is doing, never
/// what was said.
async fn inspect(deps: &Deps, request: InspectRequest) -> Result<InspectResponse, HarnessError> {
    let cfg = deps.cfg().await;
    let turn =
        crate::state::get_turn_unhydrated(&deps.iii, &request.external_id, cfg.session_timeout_ms)
            .await?;
    let waiting = waiting_of(deps, &request.external_id).await;
    let open = deps
        .needs_you
        .list(&ListRequest {
            session_id: Some(request.external_id.clone()),
            root_session_id: None,
        })
        .items
        .len();
    Ok(InspectResponse {
        details: json!({
            "turn": turn.map(|turn| json!({
                "status": turn.status,
                "step": turn.step,
                "turn_count": turn.turn_count,
                "depth": turn.depth,
            })),
            "open_items": open,
            "waiting_on_approval": waiting.approval,
        }),
    })
}

/// What a call did as a fix with no approval, and how many times: the gate
/// that let it through says so on the call (`without_ok`), and its result says
/// what came of it.
fn done_by_a_fix(
    function_id: &str,
    annotations: &Map<String, Value>,
    arguments: &Value,
    data: &ResultData,
) -> Option<(EventOp, usize)> {
    let did = annotations.get("without_ok")?.get("did")?;
    let op = serde_json::from_value(did.clone()).ok()?;
    let times = match op {
        _ if data.is_error => 0,
        EventOp::SentByTheFix => usize::from(data.details["sent"] == json!(true)),
        EventOp::FileChangedByTheFix => {
            let function = files::file_function(function_id)?;
            let asked = files::arg_touches(function, arguments);
            let touched = files::touches(function, &asked, &data.details, false);
            touched.iter().filter(|touch| touch.action.writes()).count()
        }
        _ => 0,
    };
    Some((op, times))
}

#[cfg(test)]
mod tests;
