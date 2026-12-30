//! `harness::metrics` — aggregate durable model usage and function outcomes
//! plus trace/span observability over a root-and-descendant session tree.
//! `complete=false` means the returned aggregates are a live partial snapshot.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Mutex, OnceLock};

use futures_util::future::BoxFuture;
use futures_util::stream::{self, StreamExt};
use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::clients::session::{LoadedEntry, OriginAndEnd, Projection, SessionClient};
use crate::context_snapshot::ContextSnapshotV1;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::content::ContentBlock;
use crate::types::event::Usage;
use crate::types::message::{AgentMessage, AssistantMessage};
use crate::types::turn::TurnRecord;

use super::ext_turn;
use super::session_tree::{self, SessionTreeNodeV1};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMetricsRequestV1 {
    /// Any session in the tree. `session_id` is accepted as an alias, and a
    /// child id is walked up to its root, so the id that addresses
    /// `harness::status` addresses the tree here too.
    #[serde(alias = "session_id")]
    pub root_session_id: String,
    /// Leave each session's context snapshot out of `by_session` (and skip
    /// reading it). For callers that only need the counters and cost.
    #[serde(default)]
    pub omit_context: bool,
    /// Report the given session and its descendants only, instead of walking
    /// up to the root first: the response's root is the given session (depth
    /// 0), which keeps its own `parent_session_id`. For a caller that shows
    /// one conversation, not the whole tree it belongs to.
    #[serde(default)]
    pub subtree: bool,
    /// Skip the trace/span aggregation (`traces` stays absent). It scans the
    /// engine's trace store and is the slowest part of a complete answer;
    /// usage counters do not need it.
    #[serde(default)]
    pub omit_traces: bool,
}

// Schemars 0.8 does not publish serde aliases. Advertise both spellings and
// match serde's rejection of a request that supplies both.
impl JsonSchema for SessionMetricsRequestV1 {
    fn schema_name() -> String {
        "SessionMetricsRequestV1".into()
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        use schemars::schema::{InstanceType, ObjectValidation, SchemaObject, SubschemaValidation};

        let mut session_id = String::json_schema(generator).into_object();
        session_id.metadata().description = Some(
            "Any session in the tree. `session_id` is accepted as an alias, and a child id is \
             walked up to its root, so the id that addresses `harness::status` addresses the \
             tree here too."
                .into(),
        );
        let mut omit_context = bool::json_schema(generator).into_object();
        omit_context.metadata().description = Some(
            "Leave each session's context snapshot out of `by_session` (and skip reading it). \
             For callers that only need the counters and cost. Default false."
                .into(),
        );
        let mut subtree = bool::json_schema(generator).into_object();
        subtree.metadata().description = Some(
            "Report the given session and its descendants only, instead of walking up to the \
             root first: the response's root is the given session (depth 0), which keeps its \
             own `parent_session_id`. Default false."
                .into(),
        );
        let mut omit_traces = bool::json_schema(generator).into_object();
        omit_traces.metadata().description = Some(
            "Skip the trace/span aggregation (`traces` stays absent). It scans the engine's \
             trace store and is the slowest part of a complete answer. Default false."
                .into(),
        );
        SchemaObject {
            instance_type: Some(InstanceType::Object.into()),
            object: Some(Box::new(ObjectValidation {
                properties: [
                    ("root_session_id".into(), session_id.clone().into()),
                    ("session_id".into(), session_id.into()),
                    ("omit_context".into(), omit_context.into()),
                    ("subtree".into(), subtree.into()),
                    ("omit_traces".into(), omit_traces.into()),
                ]
                .into(),
                ..Default::default()
            })),
            subschemas: Some(Box::new(SubschemaValidation {
                one_of: Some(
                    ["root_session_id", "session_id"]
                        .into_iter()
                        .map(|field| {
                            SchemaObject {
                                object: Some(Box::new(ObjectValidation {
                                    required: [field.into()].into(),
                                    ..Default::default()
                                })),
                                ..Default::default()
                            }
                            .into()
                        })
                        .collect(),
                ),
                ..Default::default()
            })),
            ..Default::default()
        }
        .into()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionMetricsResponseV1 {
    pub root_session_id: String,
    pub complete: bool,
    pub totals: SessionUsageTotalsV1,
    pub by_session: Vec<SessionUsageV1>,
    /// Trace/span aggregates when the engine's in-memory observability exporter
    /// is available. Usage metrics remain available when it is not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub traces: Option<SessionTraceMetricsV1>,
}

// `schema_with` preserves nullability: schemars 0.8 `required` alone turns
// Option<T> into a non-nullable T schema. Usage counters need both contracts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionUsageTotalsV1 {
    pub sessions: u64,
    pub turns: u64,
    pub function_calls: u64,
    pub function_call_errors: u64,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<u64>::json_schema")]
    pub input_tokens: Option<u64>,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<u64>::json_schema")]
    pub output_tokens: Option<u64>,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<u64>::json_schema")]
    pub cache_read_tokens: Option<u64>,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<u64>::json_schema")]
    pub cache_write_tokens: Option<u64>,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<u64>::json_schema")]
    pub reasoning_tokens: Option<u64>,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<f64>::json_schema")]
    pub cost_usd: Option<f64>,
    /// Generations stored with no usage at all: a stream cut before the
    /// provider reported, a request refused before a provider saw it, or one
    /// still streaming. The transcript does not say which, so none counts as
    /// zero: while this is non-zero every counter is a lower bound. Absent
    /// when zero.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unreported_generations: u64,
    /// The same counters per model that generated a step, ordered by provider
    /// then model. Absent when nothing generated, and from a harness that
    /// predates it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by_model: Vec<ModelUsageV1>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionUsageV1 {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    pub depth: u32,
    pub turns: u64,
    pub function_calls: u64,
    pub function_call_errors: u64,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<u64>::json_schema")]
    pub input_tokens: Option<u64>,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<u64>::json_schema")]
    pub output_tokens: Option<u64>,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<u64>::json_schema")]
    pub cache_read_tokens: Option<u64>,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<u64>::json_schema")]
    pub cache_write_tokens: Option<u64>,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<u64>::json_schema")]
    pub reasoning_tokens: Option<u64>,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<f64>::json_schema")]
    pub cost_usd: Option<f64>,
    /// Generations stored with no usage at all: a stream cut before the
    /// provider reported, a request refused before a provider saw it, or one
    /// still streaming. The transcript does not say which, so none counts as
    /// zero: while this is non-zero every counter is a lower bound. Absent
    /// when zero.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unreported_generations: u64,
    /// The same counters per model that generated a step, ordered by provider
    /// then model. Absent when nothing generated, and from a harness that
    /// predates it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by_model: Vec<ModelUsageV1>,
    /// The session's latest per-generation context snapshot (categories,
    /// budget, usage) — absent for sessions that have not generated since
    /// snapshots landed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<ContextSnapshotV1>,
    /// For a session `session::fork` created (a side chat): the usage of
    /// the history it copied, which its source already counted. The
    /// counters above and the tree's `totals` leave it out. Present on
    /// every fork, zeros included; absent otherwise and from an older
    /// harness (which counted the copied history in the counters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked: Option<ForkedUsageV1>,
    /// Another harness runs the session. For this process only: what the
    /// harness reports to iii leaves such a session's tokens and cost out.
    #[serde(skip)]
    pub other_harness: bool,
    /// The same row without the tokens and the cost of the replies another
    /// harness's agent wrote, when it has some: a conversation can move
    /// between harnesses. For this process only, as `other_harness`.
    #[serde(skip)]
    pub reported: Option<Box<SessionUsageV1>>,
}

/// The usage of the history a fork copied (chat-ux W1.6). A counter no
/// copied generation reported is 0.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ForkedUsageV1 {
    /// Model steps in the copied history.
    pub turns: u64,
    pub function_calls: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cost_usd: f64,
}

/// What the steps one model generated used. A conversation can switch models
/// mid-way, and providers differ in what they report (one may send tokens and
/// no cost, another nothing), so the session's counters alone cannot say
/// which model a gap belongs to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelUsageV1 {
    pub provider: String,
    pub model: String,
    /// Model steps (assistant messages) this model generated.
    pub turns: u64,
    pub function_calls: u64,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<u64>::json_schema")]
    pub input_tokens: Option<u64>,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<u64>::json_schema")]
    pub output_tokens: Option<u64>,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<u64>::json_schema")]
    pub cache_read_tokens: Option<u64>,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<u64>::json_schema")]
    pub cache_write_tokens: Option<u64>,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<u64>::json_schema")]
    pub reasoning_tokens: Option<u64>,
    /// Summed over the generations that reported usage. One of them may lack
    /// this counter and is left out; `null` means none reported it or more
    /// than one lacked it — never a measured zero, so the key is always
    /// present and a reader can tell the two apart. A generation with no
    /// usage at all is counted in `unreported_generations` instead and makes
    /// this a lower bound.
    #[schemars(required, schema_with = "Option::<f64>::json_schema")]
    pub cost_usd: Option<f64>,
    /// Generations stored with no usage at all: a stream cut before the
    /// provider reported, a request refused before a provider saw it, or one
    /// still streaming. The transcript does not say which, so none counts as
    /// zero: while this is non-zero every counter is a lower bound. Absent
    /// when zero.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unreported_generations: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionTraceMetricsV1 {
    /// Distinct traces across the root session and all descendants.
    pub trace_count: u64,
    pub span_count: u64,
    pub error_span_count: u64,
    /// Elapsed window from the first observed span to the last observed span.
    pub duration_ms: u64,
    pub by_session: Vec<SessionTraceUsageV1>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionTraceUsageV1 {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    pub depth: u32,
    pub trace_count: u64,
    pub span_count: u64,
    pub error_span_count: u64,
    /// Elapsed window from the session's first observed span to its last.
    pub duration_ms: u64,
}

#[derive(Debug, Deserialize)]
struct TraceGroupByResponse {
    groups: Vec<TraceGroup>,
}

#[derive(Debug, Deserialize)]
struct TraceGroup {
    value: String,
    trace_ids: Vec<String>,
    span_count: u64,
    first_seen_ms: u64,
    last_seen_ms: u64,
    duration_ms: u64,
    error_count: u64,
}

/// Sessions read at once. Each is several round trips (metadata, turn
/// record, observer bindings, transcript pages); read one after another, a
/// 176-session tree spent ~21 s on them, most of it between calls rather
/// than inside them.
const SESSION_READ_CONCURRENCY: usize = 16;

/// What one session contributes to the response.
struct SessionRead {
    /// The session's own usage: for a fork, without the history it copied.
    usage: UsageAccumulator,
    /// A fork's copied history; `None` for a session that is not a fork.
    forked: Option<UsageAccumulator>,
    context: Option<ContextSnapshotV1>,
    /// The turn record carried no snapshot: read the durable row at the end.
    read_back: bool,
    /// The latest turn is terminal and nothing will notify the session. With
    /// no iii turn record, see [`foreign_settled`].
    settled: bool,
    /// See [`SessionUsageV1::other_harness`].
    other_harness: bool,
}

/// Usage of a session as of its last entry, kept while the session is
/// settled: a settled session's transcript only grows past that entry (a new
/// turn appends), so the next read asks for what came after it instead of
/// re-reading every message. On a 179-session tree the transcripts are over
/// 100 MB of JSON, nearly all of it content the counters never look at.
#[derive(Debug, Clone)]
struct CachedUsage {
    last_entry_id: String,
    usage: UsageAccumulator,
    /// A fork's copied history, counted apart.
    forked: Option<UsageAccumulator>,
}

// ponytail: in-process and unbounded, one small entry per settled session
// read (a few hundred bytes); a restart starts it empty. Make it durable or
// bounded if harness ever serves enough sessions for that to matter.
#[derive(Debug, Default)]
struct UsageCache {
    sessions: Mutex<HashMap<String, CachedUsage>>,
}

impl UsageCache {
    /// The cached usage, for a session that is settled now.
    fn settled(&self, session_id: &str, settled: bool) -> Option<CachedUsage> {
        if !settled {
            return None;
        }
        self.sessions.lock().ok()?.get(session_id).cloned()
    }

    /// Keep a settled session's usage; forget one that is running again,
    /// whose latest messages can still change (usage is stamped after a
    /// step).
    fn remember(
        &self,
        session_id: &str,
        settled: bool,
        last_entry_id: Option<String>,
        usage: &UsageAccumulator,
        forked: Option<&UsageAccumulator>,
    ) {
        let Ok(mut sessions) = self.sessions.lock() else {
            return;
        };
        match last_entry_id.filter(|_| settled) {
            Some(last_entry_id) => {
                sessions.insert(
                    session_id.to_string(),
                    CachedUsage {
                        last_entry_id,
                        usage: usage.clone(),
                        forked: forked.cloned(),
                    },
                );
            }
            None => {
                sessions.remove(session_id);
            }
        }
    }
}

fn usage_cache() -> &'static UsageCache {
    static CACHE: OnceLock<UsageCache> = OnceLock::new();
    CACHE.get_or_init(UsageCache::default)
}

/// Observe `entries` on top of `usage`; the last entry read becomes the new
/// watermark (unchanged when nothing new came).
fn fold_entries(
    mut usage: UsageAccumulator,
    mut last_entry_id: Option<String>,
    entries: Vec<LoadedEntry>,
) -> (UsageAccumulator, Option<String>) {
    for entry in entries {
        if let Some(message) = entry.message.as_ref() {
            usage.observe(message);
        }
        if let Some(custom) = entry
            .custom
            .as_ref()
            .filter(|c| c.custom_type == crate::turn_loop::SUPERSEDED_GENERATION)
        {
            usage.observe_superseded(&custom.data);
        }
        last_entry_id = Some(entry.entry_id);
    }
    (usage, last_entry_id)
}

/// `entries` folded into a session's own usage and, for a fork created at
/// `forked_at`, the copied history apart ([`is_copied`]). The last entry
/// read is the watermark either way.
fn fold_split(
    usage: UsageAccumulator,
    forked: Option<UsageAccumulator>,
    last_entry_id: Option<String>,
    entries: Vec<LoadedEntry>,
    forked_at: Option<i64>,
) -> (UsageAccumulator, Option<UsageAccumulator>, Option<String>) {
    let Some(created_at) = forked_at else {
        let (usage, last) = fold_entries(usage, last_entry_id, entries);
        return (usage, None, last);
    };
    let last = entries
        .last()
        .map(|entry| entry.entry_id.clone())
        .or(last_entry_id);
    let (copied, own): (Vec<_>, Vec<_>) = entries
        .into_iter()
        .partition(|entry| is_copied(entry, created_at));
    let (usage, _) = fold_entries(usage, None, own);
    let (forked, _) = fold_entries(forked.unwrap_or_default(), None, copied);
    (usage, Some(forked), last)
}

/// One session's totals from its entries, as `harness::metrics` reads them.
#[cfg(test)]
pub(crate) fn fold_totals(entries: Vec<LoadedEntry>) -> SessionUsageTotalsV1 {
    fold_entries(UsageAccumulator::default(), None, entries)
        .0
        .finish_totals(1)
}

/// One session's usage and lifecycle; `None` when the session is gone.
///
/// Boxed and fed owned values: run concurrently from a stream, the unboxed
/// future's type defeats rustc's `Send` check at the spawn sites that await
/// this handler ("implementation of `Send` is not general enough").
fn read_session(
    deps: &Deps,
    session: SessionClient,
    timeout_ms: u64,
    session_id: String,
    omit_context: bool,
    observing: bool,
) -> BoxFuture<'_, Result<Option<SessionRead>, HarnessError>> {
    Box::pin(async move {
        let session_id = session_id.as_str();
        // A fork (a side chat) counts the history it copied apart: its
        // source already counted it.
        let Some(OriginAndEnd {
            forked_at,
            agent_ended,
            other_harness,
        }) = session.origin_and_end(session_id).await?
        else {
            return Ok(None);
        };
        let mut read = SessionRead {
            usage: UsageAccumulator::default(),
            forked: None,
            context: None,
            read_back: false,
            settled: false,
            other_harness,
        };
        // The turn that was latest, and settled, when the turn record was read.
        let mut settled_turn: Option<String> = None;
        // The same for a session with no iii turn.
        let mut foreign: Option<ForeignEnd> = None;
        if let Some(turn) =
            crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout_ms).await?
        {
            let (snapshot, read_back) =
                session_context(turn.context_snapshot.clone(), omit_context);
            read.context = snapshot;
            read.read_back = read_back;
            read.settled = terminal_snapshot(&turn, observing);
            if read.settled {
                settled_turn = Some(turn.turn_id);
            }
        } else if !observing {
            // No iii turn. `settled_turn` stays `None`: the usage is never
            // cached, so an entry written late is still counted.
            foreign = foreign_settled(deps, session_id, agent_ended).await;
            read.settled = foreign.is_some();
        }
        // With no iii record, or none at all, the transcript is still durable:
        // aggregate it. Lifecycle and context data are unavailable then, and
        // `settled` is what the branch above decided.
        // The counters read only usage, function calls and `is_error`; the
        // `Usage` projection leaves the rest (most of the bytes) behind.
        let cache = usage_cache();
        let (usage, forked, last_entry_id) = match cache.settled(session_id, read.settled) {
            // Settled when last read: only what came after can be new.
            Some(hit) => match session
                .messages_from(session_id, Some(&hit.last_entry_id), Projection::Usage)
                .await
            {
                Ok(entries) => fold_split(
                    hit.usage,
                    hit.forked,
                    Some(hit.last_entry_id),
                    entries,
                    forked_at,
                ),
                // A fork moved the path (`invalid_cursor`), or the read
                // failed: read the whole transcript.
                Err(_) => fold_split(
                    UsageAccumulator::default(),
                    None,
                    None,
                    session
                        .messages_from(session_id, None, Projection::Usage)
                        .await?,
                    forked_at,
                ),
            },
            None => fold_split(
                UsageAccumulator::default(),
                None,
                None,
                session
                    .messages_from(session_id, None, Projection::Usage)
                    .await?,
                forked_at,
            ),
        };
        // The turn record was read before the transcript, seconds earlier on a
        // big tree. A turn that started in between left its newest entry in
        // what was just read with usage not yet stamped; caching that
        // watermark would skip the stamp for good. Keep the usage only if the
        // same turn is still the latest and still settled.
        let still_settled = match settled_turn {
            Some(turn_id) => crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout_ms)
                .await
                .ok()
                .flatten()
                .is_some_and(|turn| same_settled_turn(&turn_id, &turn, observing)),
            None => false,
        };
        cache.remember(
            session_id,
            still_settled,
            last_entry_id,
            &usage,
            forked.as_ref(),
        );
        // A turn of another harness that started while the transcript was
        // read left entries in it: settled only if what settled it still does.
        if let Some(before) = foreign {
            let agent_ended = session
                .origin_and_end(session_id)
                .await
                .ok()
                .flatten()
                .is_some_and(|session| session.agent_ended);
            read.settled = foreign_settled(deps, session_id, agent_ended).await == Some(before);
        }
        read.usage = usage;
        read.forked = forked;
        Ok(Some(read))
    })
}

pub async fn handle(
    deps: &Deps,
    req: SessionMetricsRequestV1,
) -> Result<SessionMetricsResponseV1, HarnessError> {
    let session = deps.session().await;
    let root_session_id = if req.subtree {
        req.root_session_id.clone()
    } else {
        resolve_root(deps, &req.root_session_id).await?
    };
    let mut tree = session_tree::collect(deps, &root_session_id).await?;
    if req.subtree {
        // The tree is cut below the given session, not detached from its
        // parent: its row keeps the link a caller shows as "spawned by".
        if let Some(start) = tree.sessions.first_mut() {
            start.parent_session_id =
                session
                    .metadata_of(&root_session_id)
                    .await?
                    .and_then(|metadata| {
                        metadata
                            .get("parent_session_id")
                            .and_then(serde_json::Value::as_str)
                            .filter(|parent| !parent.is_empty())
                            .map(str::to_string)
                    });
        }
    }
    let cfg = deps.cfg().await;
    let mut complete = tree.complete;
    let mut total = UsageAccumulator::default();
    let mut by_session = Vec::with_capacity(tree.sessions.len());
    let mut missing_context = Vec::new();
    // Read concurrently, consumed in tree order: `buffered` keeps the order,
    // so the response is the one the sequential walk produced.
    let timeout_ms = cfg.session_timeout_ms;
    let omit_context = req.omit_context;
    // The binding store is listed once for the whole tree: asked per session
    // (`bindings::session_observing`), it was listed again for each one.
    // Record exists, not `parks_turn`: a claimed observer counts until its record
    // goes, so this never settles earlier than `harness::status` would. It
    // fails closed the same way: an unreadable store counts every session as
    // parked, so the answer is never reported complete.
    let now = AgentMessage::now_ms();
    let parked: Option<BTreeSet<String>> =
        deps.bindings().await.list().await.ok().map(|bindings| {
            bindings
                .iter()
                .filter(|binding| crate::bindings::is_active_observer(binding, now))
                .map(|binding| binding.owner.session_id.clone())
                .collect()
        });
    let reads: Vec<_> = tree
        .sessions
        .iter()
        .map(|node| {
            let observing = parked
                .as_ref()
                .is_none_or(|parked| parked.contains(&node.session_id));
            read_session(
                deps,
                session.clone(),
                timeout_ms,
                node.session_id.clone(),
                omit_context,
                observing,
            )
        })
        .collect();
    let reads = stream::iter(reads)
        .buffered(SESSION_READ_CONCURRENCY)
        .collect::<Vec<_>>()
        .await;
    for (node, read) in tree.sessions.iter().zip(reads) {
        let Some(read) = read? else {
            complete = false;
            continue;
        };
        // The turn record usually carries the session's latest snapshot for
        // free. A freshly seeded turn has not generated yet, so its record has
        // none and the durable `harness_context` row is the fallback — noted
        // here, read after the walk.
        if read.read_back {
            missing_context.push(by_session.len());
        }
        if !read.settled {
            complete = false;
        }
        total.merge(&read.usage);
        let mut row = read.usage.finish_session(node, read.context);
        row.forked = read.forked.map(UsageAccumulator::finish_forked);
        row.other_harness = read.other_harness;
        by_session.push(row);
    }
    // One state read per session whose record carried no snapshot — collected
    // for the final response only, so a large tree does not pay a round trip
    // per session on every poll (see the note below on partial responses).
    if complete && !missing_context.is_empty() {
        let reads: Vec<BoxFuture<'_, _>> = missing_context
            .iter()
            .map(|&index| {
                let session_id = by_session[index].session_id.clone();
                let read: BoxFuture<'_, _> = Box::pin(async move {
                    crate::context_snapshot::get(&deps.iii, &session_id, timeout_ms).await
                });
                read
            })
            .collect();
        let snapshots = stream::iter(reads)
            .buffered(SESSION_READ_CONCURRENCY)
            .collect::<Vec<_>>()
            .await;
        for (&index, snapshot) in missing_context.iter().zip(snapshots) {
            if let Ok(snapshot) = snapshot {
                by_session[index].context = snapshot;
            }
        }
    }
    // Partial snapshots are polled as progress signals. Trace aggregation is
    // comparatively expensive and does not help the watchdog decide whether
    // work advanced, so collect it only for the final complete response, and
    // never for a caller that asked to skip it.
    let traces = if complete && !req.omit_traces {
        collect_trace_metrics(deps, &tree.sessions, &root_session_id).await
    } else {
        None
    };

    Ok(SessionMetricsResponseV1 {
        root_session_id,
        complete,
        totals: total.finish_totals(tree.sessions.len() as u64),
        by_session,
        traces,
    })
}

/// The usage a forked session copied from its source, `None` for a session
/// `session::fork` did not create. A fork copies entries with their original
/// timestamps, all before the fork was created; what the fork generates
/// itself comes after.
pub async fn forked_usage(
    deps: &Deps,
    session_id: &str,
) -> Result<Option<SessionUsageV1>, HarnessError> {
    let session = deps.session().await;
    let Some(created_at) = session.forked_at(session_id).await? else {
        return Ok(None);
    };
    let usage = copied_usage(
        session
            .messages_from(session_id, None, Projection::Usage)
            .await?,
        created_at,
    );
    let node = SessionTreeNodeV1 {
        session_id: session_id.to_string(),
        parent_session_id: None,
        parent_turn_id: None,
        depth: 0,
    };
    Ok(Some(usage.finish_session(&node, None)))
}

/// The usage of the entries a fork created at `created_at` copied.
fn copied_usage(entries: Vec<LoadedEntry>, created_at: i64) -> UsageAccumulator {
    let copied = entries
        .into_iter()
        .filter(|entry| is_copied(entry, created_at));
    fold_entries(UsageAccumulator::default(), None, copied.collect()).0
}

/// Whether a fork created at `created_at` copied `entry`: a fork copies
/// entries with their original timestamps, all before it was created.
fn is_copied(entry: &LoadedEntry, created_at: i64) -> bool {
    // A kept generation carries its reply's timestamp: custom entries have none.
    let timestamp = match (&entry.message, &entry.custom) {
        (Some(message), _) => Some(message.timestamp()),
        (None, Some(custom)) => custom.data["timestamp"].as_i64(),
        (None, None) => None,
    };
    timestamp.is_some_and(|t| t < created_at)
}

/// The context snapshot a session reports, and whether the durable
/// `harness_context` row has to be read back for it: nothing, and no read,
/// when the caller asked to omit context.
fn session_context<T>(snapshot: Option<T>, omit: bool) -> (Option<T>, bool) {
    if omit {
        (None, false)
    } else {
        let read_back = snapshot.is_none();
        (snapshot, read_back)
    }
}

/// Walk `session_id` up to the root of its tree. Every other `harness::*`
/// function takes the session a caller is holding, so this one accepts it too
/// and reports the whole tree that session belongs to rather than refusing the
/// id. A root (or an orphan) walks zero steps.
pub(crate) async fn resolve_root(deps: &Deps, session_id: &str) -> Result<String, HarnessError> {
    let session = deps.session().await;
    resolve_root_with_metadata(session_id, |id| {
        let session = session.clone();
        async move { session.metadata_of(&id).await }
    })
    .await
}

/// Resolve the parent chain using the supplied durable metadata reader.
async fn resolve_root_with_metadata<F, Fut>(
    session_id: &str,
    mut metadata_of: F,
) -> Result<String, HarnessError>
where
    F: FnMut(String) -> Fut,
    Fut: std::future::Future<
            Output = Result<Option<serde_json::Map<String, serde_json::Value>>, HarnessError>,
        >,
{
    /// Deeper than any legitimate sub-agent chain; a cycle in the durable
    /// metadata must end as an error, never as an unbounded walk.
    const MAX_ANCESTORS: usize = 64;
    let mut current = session_id.to_string();
    let mut seen = BTreeSet::from([current.clone()]);
    for _ in 0..=MAX_ANCESTORS {
        let Some(metadata) = metadata_of(current.clone()).await? else {
            return Ok(current);
        };
        let Some(parent) = metadata
            .get("parent_session_id")
            .and_then(serde_json::Value::as_str)
            .filter(|parent| !parent.is_empty())
        else {
            return Ok(current);
        };
        if !seen.insert(parent.to_string()) {
            return Err(HarnessError::InvalidRequest(format!(
                "session `{session_id}` has a cyclic parent chain at `{parent}`;                  pass the root session id"
            )));
        }
        current = parent.to_string();
    }
    Err(HarnessError::InvalidRequest(format!(
        "session `{session_id}` has more than {MAX_ANCESTORS} ancestors;          pass the root session id"
    )))
}

/// Settled: terminal, no observer to notify it, and no queued message its
/// finalize drained (`continues`: its reseeded turn replaces it next), the
/// same two terms as `harness::status`'s `observing`.
fn terminal_snapshot(turn: &TurnRecord, observing: bool) -> bool {
    turn.status.is_terminal() && !turn.continues && !observing
}

/// What settled a session with no iii turn record: the id of its ended turn
/// in another harness, or none for one with no such record either.
type ForeignEnd = Option<String>;

/// Whether a session with no iii turn record is settled, and by what: its
/// turn in another harness ended, is not held for a retry and left no message
/// queued (a drain that failed is tried again, and starts a turn). With no
/// such record either (the sub-agent an agent of another harness started
/// itself), whether the worker that owns its status wrote that it ended
/// (`agent_ended`).
///
/// Read under the session's lock, which a turn's end holds until the next
/// queued turn is recorded. Held, or an unreadable record or queue: not
/// settled. It never waits, because a turn's finalizer reads metrics too; so
/// two reads at once can find each other's lock, and the next one is right.
async fn foreign_settled(deps: &Deps, session_id: &str, agent_ended: bool) -> Option<ForeignEnd> {
    let _guard = deps.locks.try_guard(session_id)?;
    match ext_turn::get_record(deps, session_id).await {
        Ok(Some(record)) => {
            if !record.status.is_terminal() || ext_turn::holds_queue(&record) {
                return None;
            }
            let timeout = deps.cfg().await.session_timeout_ms;
            let queued = crate::state::list_queued(&deps.iii, session_id, timeout).await;
            queued
                .is_ok_and(|queued| queued.is_empty())
                .then_some(Some(record.turn_id))
        }
        Ok(None) => agent_ended.then_some(None),
        Err(_) => None,
    }
}

/// Whether the turn read after a transcript is the settled turn read before
/// it: same turn, still settled.
fn same_settled_turn(before: &str, after: &TurnRecord, observing: bool) -> bool {
    before == after.turn_id && terminal_snapshot(after, observing)
}

async fn collect_trace_metrics(
    deps: &Deps,
    sessions: &[SessionTreeNodeV1],
    root_session_id: &str,
) -> Option<SessionTraceMetricsV1> {
    let cfg = deps.cfg().await;
    let response = deps
        .iii
        .call(CallRequest {
            function_id: "engine::traces::group_by".into(),
            payload: json!({
                "attribute": "iii.session.id",
                "limit": u32::MAX,
                "include_internal": true,
            }),
            action: None,
            timeout_ms: Some(cfg.dispatch_timeout_ms),
        })
        .await;
    let value = match response {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(
                %root_session_id,
                %error,
                "harness::metrics: trace metrics unavailable"
            );
            return None;
        }
    };
    let response: TraceGroupByResponse = match serde_json::from_value(value) {
        Ok(response) => response,
        Err(error) => {
            tracing::warn!(
                %root_session_id,
                %error,
                "harness::metrics: invalid trace metrics response"
            );
            return None;
        }
    };
    Some(summarize_trace_groups(sessions, response.groups))
}

fn summarize_trace_groups(
    sessions: &[SessionTreeNodeV1],
    groups: Vec<TraceGroup>,
) -> SessionTraceMetricsV1 {
    let mut groups: HashMap<_, _> = groups
        .into_iter()
        .map(|group| (group.value.clone(), group))
        .collect();
    let mut trace_ids = BTreeSet::new();
    let mut span_count = 0u64;
    let mut error_span_count = 0u64;
    let mut first_seen_ms = None::<u64>;
    let mut last_seen_ms = None::<u64>;
    let mut by_session = Vec::with_capacity(sessions.len());

    for session in sessions {
        let group = groups.remove(&session.session_id);
        let (session_trace_count, session_span_count, session_errors, duration_ms) = match group {
            Some(group) => {
                trace_ids.extend(group.trace_ids.iter().cloned());
                span_count = span_count.saturating_add(group.span_count);
                error_span_count = error_span_count.saturating_add(group.error_count);
                first_seen_ms = Some(first_seen_ms.map_or(group.first_seen_ms, |current| {
                    current.min(group.first_seen_ms)
                }));
                last_seen_ms = Some(last_seen_ms.map_or(group.last_seen_ms, |current| {
                    current.max(group.last_seen_ms)
                }));
                (
                    group.trace_ids.len() as u64,
                    group.span_count,
                    group.error_count,
                    group.duration_ms,
                )
            }
            None => (0, 0, 0, 0),
        };
        by_session.push(SessionTraceUsageV1 {
            session_id: session.session_id.clone(),
            parent_session_id: session.parent_session_id.clone(),
            depth: session.depth,
            trace_count: session_trace_count,
            span_count: session_span_count,
            error_span_count: session_errors,
            duration_ms,
        });
    }

    SessionTraceMetricsV1 {
        trace_count: trace_ids.len() as u64,
        span_count,
        error_span_count,
        duration_ms: match (first_seen_ms, last_seen_ms) {
            (Some(first), Some(last)) => last.saturating_sub(first),
            _ => 0,
        },
        by_session,
    }
}

/// What model steps add up to: the steps, the calls they made and the usage
/// they reported.
#[derive(Debug, Clone, Default)]
struct StepSums {
    turns: u64,
    function_calls: u64,
    input: OptionalU64Sum,
    output: OptionalU64Sum,
    cache_read: OptionalU64Sum,
    cache_write: OptionalU64Sum,
    reasoning: OptionalU64Sum,
    cost_usd: OptionalF64Sum,
    unreported_generations: u64,
}

impl StepSums {
    fn merge(&mut self, other: &Self) {
        self.turns += other.turns;
        self.function_calls += other.function_calls;
        self.unreported_generations += other.unreported_generations;
        self.input.merge(&other.input);
        self.output.merge(&other.output);
        self.cache_read.merge(&other.cache_read);
        self.cache_write.merge(&other.cache_write);
        self.reasoning.merge(&other.reasoning);
        self.cost_usd.merge(&other.cost_usd);
    }

    fn observe(&mut self, assistant: &AssistantMessage, usage: Option<&Usage>) {
        self.turns += 1;
        self.function_calls += assistant
            .content
            .iter()
            .filter(|block| matches!(block, ContentBlock::FunctionCall { .. }))
            .count() as u64;
        self.observe_usage(usage);
    }

    /// Usage alone: a generation that is billed but is not a step.
    fn observe_usage(&mut self, usage: Option<&Usage>) {
        // No counter at all (`{}` is what a regenerated reply is cleared to):
        // unknown spend, not a gap in each counter.
        let Some(usage) = usage.filter(|usage| **usage != Usage::default()) else {
            self.unreported_generations += 1;
            return;
        };
        self.input.observe(usage.input);
        self.output.observe(usage.output);
        self.cache_read.observe(usage.cache_read);
        self.cache_write.observe(usage.cache_write);
        self.reasoning.observe(usage.reasoning);
        self.cost_usd.observe(usage.cost_usd);
    }
}

#[derive(Debug, Clone, Default)]
struct UsageAccumulator {
    steps: StepSums,
    function_call_errors: u64,
    /// The same sums per (provider, model). Kept here rather than derived
    /// later, so the settled-session cache and `merge` carry them too.
    by_model: BTreeMap<(String, String), StepSums>,
    /// The two above for the report to iii: what another harness's agent used
    /// reads as not reported there.
    reported: (StepSums, BTreeMap<(String, String), StepSums>),
    /// Such usage was seen, so the two differ.
    others: bool,
}

impl UsageAccumulator {
    /// Fold another accumulator in: the same as having observed its messages
    /// here (every field is a sum, so the order does not matter).
    fn merge(&mut self, other: &UsageAccumulator) {
        self.steps.merge(&other.steps);
        self.function_call_errors += other.function_call_errors;
        for (key, steps) in &other.by_model {
            self.by_model.entry(key.clone()).or_default().merge(steps);
        }
        let (steps, by_model) = &mut self.reported;
        steps.merge(&other.reported.0);
        for (key, steps) in &other.reported.1 {
            by_model.entry(key.clone()).or_default().merge(steps);
        }
        self.others |= other.others;
    }

    fn observe(&mut self, message: &AgentMessage) {
        match message {
            AgentMessage::Assistant(assistant) => {
                let key = (assistant.provider.clone(), assistant.model.clone());
                let usage = assistant.usage.as_ref();
                let own = usage.filter(|_| assistant.agent.is_none());
                self.others |= usage.is_some() && own.is_none();
                self.steps.observe(assistant, usage);
                let (steps, by_model) = &mut self.reported;
                steps.observe(assistant, own);
                by_model
                    .entry(key.clone())
                    .or_default()
                    .observe(assistant, own);
                self.by_model
                    .entry(key)
                    .or_default()
                    .observe(assistant, usage);
            }
            AgentMessage::FunctionResult(result) if result.is_error => {
                self.function_call_errors += 1;
            }
            _ => {}
        }
    }

    /// A generation a regenerated step overwrote: billed, so its usage counts,
    /// but the step it belongs to is counted by the reply that replaced it.
    fn observe_superseded(&mut self, data: &serde_json::Value) {
        let usage = serde_json::from_value::<Usage>(data["usage"].clone()).ok();
        let key = |field: &str| data[field].as_str().unwrap_or_default().to_string();
        let key = (key("provider"), key("model"));
        self.steps.observe_usage(usage.as_ref());
        self.reported.0.observe_usage(usage.as_ref());
        for by_model in [&mut self.by_model, &mut self.reported.1] {
            by_model
                .entry(key.clone())
                .or_default()
                .observe_usage(usage.as_ref());
        }
    }

    fn finish_by_model(by_model: BTreeMap<(String, String), StepSums>) -> Vec<ModelUsageV1> {
        by_model
            .into_iter()
            .map(|((provider, model), steps)| ModelUsageV1 {
                provider,
                model,
                turns: steps.turns,
                function_calls: steps.function_calls,
                input_tokens: steps.input.finish(),
                output_tokens: steps.output.finish(),
                cache_read_tokens: steps.cache_read.finish(),
                cache_write_tokens: steps.cache_write.finish(),
                reasoning_tokens: steps.reasoning.finish(),
                cost_usd: steps.cost_usd.finish(),
                unreported_generations: steps.unreported_generations,
            })
            .collect()
    }

    fn finish_session(
        self,
        node: &SessionTreeNodeV1,
        context: Option<ContextSnapshotV1>,
    ) -> SessionUsageV1 {
        let reported = self.others.then(|| {
            let (steps, by_model) = self.reported;
            let reported = UsageAccumulator {
                steps,
                by_model,
                function_call_errors: self.function_call_errors,
                ..UsageAccumulator::default()
            };
            Box::new(reported.finish_session(node, None))
        });
        let steps = self.steps;
        SessionUsageV1 {
            session_id: node.session_id.clone(),
            parent_session_id: node.parent_session_id.clone(),
            depth: node.depth,
            turns: steps.turns,
            function_calls: steps.function_calls,
            function_call_errors: self.function_call_errors,
            input_tokens: steps.input.finish(),
            output_tokens: steps.output.finish(),
            cache_read_tokens: steps.cache_read.finish(),
            cache_write_tokens: steps.cache_write.finish(),
            reasoning_tokens: steps.reasoning.finish(),
            cost_usd: steps.cost_usd.finish(),
            unreported_generations: steps.unreported_generations,
            by_model: Self::finish_by_model(self.by_model),
            context,
            forked: None,
            other_harness: false,
            reported,
        }
    }

    /// A fork's copied history as `forked` reports it: a counter no copied
    /// generation reported is 0.
    fn finish_forked(self) -> ForkedUsageV1 {
        let steps = self.steps;
        ForkedUsageV1 {
            turns: steps.turns,
            function_calls: steps.function_calls,
            input_tokens: steps.input.value,
            output_tokens: steps.output.value,
            cache_read_tokens: steps.cache_read.value,
            cache_write_tokens: steps.cache_write.value,
            cost_usd: steps.cost_usd.value,
        }
    }

    fn finish_totals(self, sessions: u64) -> SessionUsageTotalsV1 {
        let steps = self.steps;
        SessionUsageTotalsV1 {
            sessions,
            turns: steps.turns,
            function_calls: steps.function_calls,
            function_call_errors: self.function_call_errors,
            input_tokens: steps.input.finish(),
            output_tokens: steps.output.finish(),
            cache_read_tokens: steps.cache_read.finish(),
            cache_write_tokens: steps.cache_write.finish(),
            reasoning_tokens: steps.reasoning.finish(),
            cost_usd: steps.cost_usd.finish(),
            unreported_generations: steps.unreported_generations,
            by_model: Self::finish_by_model(self.by_model),
        }
    }
}

/// Generations that reported usage and may still lack one counter, and the
/// counter still be summed: a stream cut after the input count arrived but
/// before the output count did. More than one missing is a gap, not a sum.
const UNREPORTED_GENERATIONS_TOLERATED: u64 = 1;

fn is_zero(value: &u64) -> bool {
    *value == 0
}

#[derive(Debug, Clone, Default)]
struct OptionalU64Sum {
    value: u64,
    reported: u64,
    unreported: u64,
}

impl OptionalU64Sum {
    fn merge(&mut self, other: &Self) {
        self.value = self.value.saturating_add(other.value);
        self.reported += other.reported;
        self.unreported += other.unreported;
    }

    fn observe(&mut self, value: Option<u64>) {
        match value {
            Some(value) => {
                self.value = self.value.saturating_add(value);
                self.reported += 1;
            }
            None => self.unreported += 1,
        }
    }

    fn finish(self) -> Option<u64> {
        (self.reported > 0 && self.unreported <= UNREPORTED_GENERATIONS_TOLERATED)
            .then_some(self.value)
    }
}

#[derive(Debug, Clone, Default)]
struct OptionalF64Sum {
    value: f64,
    reported: u64,
    unreported: u64,
}

impl OptionalF64Sum {
    fn merge(&mut self, other: &Self) {
        self.value += other.value;
        self.reported += other.reported;
        self.unreported += other.unreported;
    }

    fn observe(&mut self, value: Option<f64>) {
        match value {
            Some(value) => {
                self.value += value;
                self.reported += 1;
            }
            None => self.unreported += 1,
        }
    }

    fn finish(self) -> Option<f64> {
        (self.reported > 0 && self.unreported <= UNREPORTED_GENERATIONS_TOLERATED)
            .then_some(self.value)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::types::turn::TurnStatus;

    fn message(value: serde_json::Value) -> AgentMessage {
        serde_json::from_value(value).unwrap()
    }

    fn session(id: &str, parent: Option<&str>, depth: u32) -> SessionTreeNodeV1 {
        SessionTreeNodeV1 {
            session_id: id.into(),
            parent_session_id: parent.map(str::to_string),
            parent_turn_id: None,
            depth,
        }
    }

    #[tokio::test]
    async fn root_resolution_accepts_64_parent_links_and_rejects_65() {
        for links in [0, 1, 63, 64, 65] {
            let result = resolve_root_with_metadata(&links.to_string(), |id| {
                let index: u32 = id.parse().unwrap();
                let metadata = match index.checked_sub(1) {
                    Some(parent) => json!({"parent_session_id": parent.to_string()}),
                    None => json!({}),
                };
                std::future::ready(Ok(Some(metadata.as_object().unwrap().clone())))
            })
            .await;
            if links <= 64 {
                assert_eq!(result.unwrap(), "0", "{links} parent links");
            } else {
                assert!(
                    matches!(result, Err(HarnessError::InvalidRequest(ref message))
                        if message.contains("more than 64 ancestors")),
                    "{result:?}"
                );
            }
        }
    }

    #[tokio::test]
    async fn root_resolution_rejects_cyclic_parent_chains() {
        for links in [1, 2, 64] {
            let result = resolve_root_with_metadata("0", |id| {
                let index: u32 = id.parse().unwrap();
                let parent = (index + 1) % links;
                let metadata = json!({"parent_session_id": parent.to_string()});
                std::future::ready(Ok(Some(metadata.as_object().unwrap().clone())))
            })
            .await;
            assert!(
                matches!(result, Err(HarnessError::InvalidRequest(ref message))
                    if message.contains("cyclic parent chain")),
                "{result:?}"
            );
        }
    }

    #[tokio::test]
    async fn root_resolution_preserves_orphans_and_metadata_errors() {
        assert_eq!(
            resolve_root_with_metadata("orphan", |_| std::future::ready(Ok(None)))
                .await
                .unwrap(),
            "orphan"
        );
        let error = HarnessError::Dependency("session::get unavailable".into());
        assert_eq!(
            resolve_root_with_metadata("s_child", |_| std::future::ready(Err(error.clone()))).await,
            Err(error)
        );
    }

    #[test]
    fn counts_generations_calls_errors_and_usage() {
        let mut usage = UsageAccumulator::default();
        usage.observe(&message(json!({
            "role": "assistant",
            "content": [{
                "type": "function_call",
                "id": "call-1",
                "function_id": "orders::refund",
                "arguments": {"order_id": 4512}
            }],
            "stop_reason": "function_call",
            "usage": {"input": 10, "output": 2, "cost_usd": 0.1},
            "model": "model",
            "provider": "provider",
            "timestamp": 1
        })));
        usage.observe(&message(json!({
            "role": "function_result",
            "function_call_id": "call-1",
            "function_id": "orders::refund",
            "content": [],
            "details": {},
            "is_error": true,
            "timestamp": 2
        })));
        let totals = usage.finish_totals(1);
        assert_eq!(totals.sessions, 1);
        assert_eq!(totals.turns, 1);
        assert_eq!(totals.function_calls, 1);
        assert_eq!(totals.function_call_errors, 1);
        assert_eq!(totals.input_tokens, Some(10));
        assert_eq!(totals.output_tokens, Some(2));
        assert_eq!(totals.cost_usd, Some(0.1));
        assert_eq!(totals.cache_read_tokens, None);
    }

    fn generation(usage: serde_json::Value) -> AgentMessage {
        message(json!({
            "role": "assistant",
            "content": [],
            "stop_reason": "end",
            "usage": usage,
            "model": "model",
            "provider": "provider",
            "timestamp": 1
        }))
    }

    #[test]
    fn one_generation_cut_before_usage_is_left_out_of_the_sum() {
        let mut usage = UsageAccumulator::default();
        usage.observe(&generation(
            json!({"input": 10, "output": 1, "cost_usd": 0.5}),
        ));
        // A stream the provider cut mid-response persists without any usage.
        usage.observe(&generation(serde_json::Value::Null));
        usage.observe(&generation(
            json!({"input": 5, "output": 2, "cost_usd": 0.25}),
        ));
        let totals = usage.finish_totals(1);
        assert_eq!(totals.turns, 3);
        assert_eq!(totals.input_tokens, Some(15));
        assert_eq!(totals.output_tokens, Some(3));
        assert_eq!(totals.cost_usd, Some(0.75));
        assert_eq!(totals.unreported_generations, 1);
        // A counter the provider never reports stays unreported.
        assert_eq!(totals.cache_read_tokens, None);
    }

    /// Prevents: a transient retry's cut stream and pre-stream refusals
    /// (stored with no usage) nulling the tokens the final reply reported.
    #[test]
    fn generations_without_usage_are_counted_apart_and_never_null_the_sums() {
        let mut usage = UsageAccumulator::default();
        for _ in 0..4 {
            usage.observe(&generation(serde_json::Value::Null));
        }
        usage.observe(&generation(
            json!({"input": 16464, "output": 900, "cache_read": 3000}),
        ));
        let mut other = UsageAccumulator::default();
        // A regenerated reply's usage is cleared to `{}`: no counter at all.
        other.observe(&generation(json!({})));
        let totals = usage.clone().finish_totals(1);
        assert_eq!(totals.turns, 5);
        assert_eq!(totals.input_tokens, Some(16464));
        assert_eq!(totals.output_tokens, Some(900));
        assert_eq!(totals.cache_read_tokens, Some(3000));
        assert_eq!(totals.cost_usd, None, "no generation reported a cost");
        assert_eq!(totals.unreported_generations, 4);
        assert_eq!(totals.by_model[0].unreported_generations, 4);
        assert_eq!(other.clone().finish_totals(1).unreported_generations, 1);

        let wire = serde_json::to_value(&totals).unwrap();
        assert_eq!(wire["unreported_generations"], json!(4));
        assert_eq!(wire["by_model"][0]["unreported_generations"], json!(4));
        let mut clean = UsageAccumulator::default();
        clean.observe(&generation(json!({"input": 1})));
        let wire =
            serde_json::to_value(clean.finish_session(&session("s", None, 0), None)).unwrap();
        assert!(wire.get("unreported_generations").is_none(), "{wire}");
        assert!(
            wire["by_model"][0].get("unreported_generations").is_none(),
            "{wire}"
        );

        usage.merge(&other);
        let merged = usage.finish_totals(2);
        assert_eq!(merged.unreported_generations, 5);
        assert_eq!(merged.input_tokens, Some(16464));
    }

    #[test]
    fn more_than_one_unreported_generation_is_a_gap_not_a_sum() {
        let mut usage = UsageAccumulator::default();
        for input in [Some(10), None, None] {
            usage.observe(&generation(json!({"input": input, "output": 1})));
        }
        let totals = usage.finish_totals(1);
        assert_eq!(totals.turns, 3);
        assert_eq!(totals.input_tokens, None);
        assert_eq!(totals.output_tokens, Some(3));
        assert_eq!(
            totals.unreported_generations, 0,
            "each generation reported usage, only not the input"
        );
    }

    #[test]
    fn merged_sessions_total_what_one_walk_over_all_messages_totals() {
        // Sessions are read concurrently and folded into the total, where the
        // sequential walk observed every message into it directly. The two
        // must agree, the one-unreported-generation tolerance included: one
        // gap in each of two sessions is two gaps in the tree.
        let sessions = [
            vec![
                generation(json!({"input": 10, "output": 1, "cost_usd": 0.5})),
                generation(json!({"cache_read": 4})),
                generation(serde_json::Value::Null),
            ],
            vec![
                generation(json!({"input": 5, "output": 2, "cost_usd": 0.25})),
                generation(json!({"output": 3})),
            ],
        ];
        let mut walked = UsageAccumulator::default();
        let mut merged = UsageAccumulator::default();
        for messages in &sessions {
            let mut one = UsageAccumulator::default();
            for message in messages {
                walked.observe(message);
                one.observe(message);
            }
            merged.merge(&one);
        }
        let (walked, merged) = (walked.finish_totals(2), merged.finish_totals(2));
        assert_eq!(merged, walked);
        assert_eq!(merged.turns, 5);
        assert_eq!(merged.unreported_generations, 1);
        assert_eq!(merged.output_tokens, Some(6), "one gap is tolerated");
        assert_eq!(
            merged.input_tokens, None,
            "two gaps across sessions are not"
        );
        assert_eq!(merged.cost_usd, None);
    }

    fn generation_by(provider: &str, model: &str, usage: serde_json::Value) -> AgentMessage {
        message(json!({
            "role": "assistant",
            "content": [{
                "type": "function_call",
                "id": "call",
                "function_id": "state::get",
                "arguments": {}
            }],
            "stop_reason": "function_call",
            "usage": usage,
            "model": model,
            "provider": provider,
            "timestamp": 1
        }))
    }

    #[test]
    fn usage_is_also_summed_per_model() {
        // The shape of s_4c0733…: steps on a model that reported nothing, then
        // a switch to one that reports tokens and no cost. The session sums
        // what was reported and counts the rest apart, as does each model.
        let mut usage = UsageAccumulator::default();
        for _ in 0..2 {
            usage.observe(&generation_by(
                "openai",
                "gpt-6-astra",
                serde_json::Value::Null,
            ));
        }
        for output in [10, 20, 30] {
            usage.observe(&generation_by(
                "claude-code",
                "claude-code/claude-opus-5",
                json!({"input": 1, "output": output, "cache_read": 100}),
            ));
        }
        let session = usage.finish_session(&session("s", None, 0), None);
        assert_eq!(
            (
                session.turns,
                session.output_tokens,
                session.unreported_generations
            ),
            (5, Some(60), 2)
        );
        let by_model: Vec<_> = session
            .by_model
            .iter()
            .map(|model| {
                (
                    model.provider.as_str(),
                    model.turns,
                    model.function_calls,
                    model.output_tokens,
                    model.cache_read_tokens,
                    model.cost_usd,
                    model.unreported_generations,
                )
            })
            .collect();
        assert_eq!(
            by_model,
            [
                ("claude-code", 3, 3, Some(60), Some(300), None, 0),
                ("openai", 2, 2, None, None, None, 2),
            ],
            "ordered by provider, each with the session's null rule"
        );
    }

    #[test]
    fn per_model_sums_survive_merge_and_the_settled_cache() {
        let a = [
            generation_by("p", "m1", json!({"output": 1, "cost_usd": 0.5})),
            generation_by("p", "m2", json!({"output": 2})),
        ];
        let b = [generation_by(
            "p",
            "m1",
            json!({"output": 4, "cost_usd": 0.25}),
        )];
        let mut walked = UsageAccumulator::default();
        let mut merged = UsageAccumulator::default();
        for messages in [&a[..], &b[..]] {
            let mut one = UsageAccumulator::default();
            for message in messages {
                walked.observe(message);
                one.observe(message);
            }
            merged.merge(&one);
        }
        let merged = merged.finish_totals(2);
        assert_eq!(merged, walked.finish_totals(2));
        let m1 = &merged.by_model[0];
        assert_eq!(
            (m1.model.as_str(), m1.turns, m1.output_tokens, m1.cost_usd),
            ("m1", 2, Some(5), Some(0.75))
        );

        // A settled session resumed from its watermark keeps counting per
        // model on top of what the cache held.
        let cache = UsageCache::default();
        let (usage, last) = fold_entries(
            UsageAccumulator::default(),
            None,
            vec![entry("e1", Some(a[0].clone()))],
        );
        cache.remember("s", true, last, &usage, None);
        let hit = cache.settled("s", true).unwrap();
        let (usage, _) = fold_entries(
            hit.usage,
            Some(hit.last_entry_id),
            vec![entry("e2", Some(b[0].clone()))],
        );
        let totals = usage.finish_totals(1);
        assert_eq!(
            (
                totals.by_model.len(),
                totals.by_model[0].turns,
                totals.by_model[0].output_tokens
            ),
            (1, 2, Some(5))
        );
    }

    fn entry(id: &str, message: Option<AgentMessage>) -> LoadedEntry {
        LoadedEntry {
            entry_id: id.into(),
            message,
            custom: None,
            origin: None,
        }
    }

    #[test]
    fn a_usage_projected_transcript_counts_what_the_full_one_does() {
        // The same three entries as session-manager returns them by default
        // and with `content: "usage"`. Both must parse, and count alike.
        let full = json!([
            {"entry_id": "e1", "origin": {"turn_id": "t1"}, "message": {
                "role": "user", "content": [{"type": "text", "text": "q"}], "timestamp": 1}},
            {"entry_id": "e2", "message": {
                "role": "assistant", "stop_reason": "function_call", "model": "m",
                "provider": "p", "timestamp": 2, "usage": {"input": 10, "output": 2},
                "content": [
                    {"type": "thinking", "text": "hm"},
                    {"type": "text", "text": "looking"},
                    {"type": "function_call", "id": "c1", "function_id": "shell::run",
                     "arguments": {"cmd": "ls"}}
                ]}},
            {"entry_id": "e3", "message": {
                "role": "function_result", "function_call_id": "c1",
                "function_id": "shell::run", "is_error": true, "timestamp": 3,
                "details": {"code": 1}, "content": [{"type": "text", "text": "boom"}]}}
        ]);
        let usage = json!([
            {"entry_id": "e1", "message": {"role": "user", "content": [], "timestamp": 1}},
            {"entry_id": "e2", "message": {
                "role": "assistant", "stop_reason": "function_call", "model": "m",
                "provider": "p", "timestamp": 2, "usage": {"input": 10, "output": 2},
                "content": [{"type": "function_call", "id": "c1",
                             "function_id": "shell::run", "arguments": null}]}},
            {"entry_id": "e3", "message": {
                "role": "function_result", "function_call_id": "c1",
                "function_id": "shell::run", "is_error": true, "timestamp": 3,
                "details": null, "content": []}}
        ]);
        let count = |entries: serde_json::Value| {
            let entries: Vec<LoadedEntry> = serde_json::from_value(entries).unwrap();
            assert!(entries.iter().all(|entry| entry.message.is_some()));
            let (usage, last) = fold_entries(UsageAccumulator::default(), None, entries);
            (usage.finish_totals(1), last)
        };
        let (projected, last) = count(usage);
        assert_eq!(projected, count(full).0);
        assert_eq!(last.as_deref(), Some("e3"));
        assert_eq!(
            (
                projected.turns,
                projected.function_calls,
                projected.function_call_errors
            ),
            (1, 1, 1)
        );
        assert_eq!(projected.input_tokens, Some(10));
    }

    #[test]
    fn a_superseded_generation_counts_its_usage_but_no_step() {
        // A redelivered text-only step regenerated over a billed reply: the
        // reply holds the second generation, the custom entry the first. The
        // running session cost counted both (0.25 + 0.5).
        let entries: Vec<LoadedEntry> = serde_json::from_value(json!([
            {"entry_id": "e_t1_0_superseded_0", "custom": {
                "custom_type": crate::turn_loop::SUPERSEDED_GENERATION,
                "data": {"usage": {"input": 10, "output": 4, "cost_usd": 0.25},
                         "model": "model", "provider": "provider"}}},
            {"entry_id": "e_t1_0_assistant", "message": {
                "role": "assistant", "stop_reason": "end", "model": "model",
                "provider": "provider", "timestamp": 1, "content": [],
                "usage": {"input": 10, "output": 2, "cost_usd": 0.5}}}
        ]))
        .unwrap();
        let (usage, _) = fold_entries(UsageAccumulator::default(), None, entries);
        let totals = usage.finish_totals(1);
        assert_eq!((totals.turns, totals.function_calls), (1, 0));
        assert_eq!(totals.input_tokens, Some(20));
        assert_eq!(totals.output_tokens, Some(6));
        assert_eq!(totals.cost_usd, Some(0.75));
        assert_eq!(totals.by_model.len(), 1);
        assert_eq!(totals.by_model[0].turns, 1);
        assert_eq!(totals.by_model[0].cost_usd, Some(0.75));
    }

    // Prevents: a fork counting its source's superseded generations again —
    // the copied entries' usage is the fork's baseline, and a copied
    // superseded_generation entry is part of it.
    #[test]
    fn a_fork_baseline_includes_the_superseded_generations_it_copied() {
        let superseded = |id: &str, timestamp: i64, cost: f64| {
            json!({"entry_id": id, "custom": {
                "custom_type": crate::turn_loop::SUPERSEDED_GENERATION,
                "data": {"usage": {"input": 1, "cost_usd": cost},
                         "model": "model", "provider": "provider", "timestamp": timestamp}}})
        };
        let entries: Vec<LoadedEntry> = serde_json::from_value(json!([
            superseded("e_copied", 5, 0.25),
            {"entry_id": "e_reply", "message": {
                "role": "assistant", "stop_reason": "end", "model": "model",
                "provider": "provider", "timestamp": 6, "content": [],
                "usage": {"input": 1, "cost_usd": 0.5}}},
            superseded("e_own", 20, 2.0)
        ]))
        .unwrap();
        let totals = copied_usage(entries, 10).finish_totals(1);
        assert_eq!(totals.turns, 1);
        assert_eq!(totals.cost_usd, Some(0.75));
    }

    /// Prevents: a side chat's metrics counting the conversation it copied
    /// (its source already counts it), or losing that part instead of
    /// reporting it apart; and the split surviving the settled cache.
    #[test]
    fn forked_reports_the_copied_part() {
        let at = |timestamp: i64, usage: serde_json::Value| {
            let mut value = serde_json::to_value(generation(usage)).unwrap();
            value["timestamp"] = json!(timestamp);
            value["content"] = json!([{"type": "function_call", "id": "fc",
                "function_id": "f", "arguments": {}}]);
            message(value)
        };
        let entries = vec![
            entry(
                "e1",
                Some(at(
                    5,
                    json!({"input": 1_000, "output": 100,
                "cache_read": 400, "cache_write": 50, "cost_usd": 0.02}),
                )),
            ),
            entry(
                "e2",
                Some(at(
                    6,
                    json!({"input": 2_000, "output": 200, "cost_usd": 0.03}),
                )),
            ),
            entry(
                "e3",
                Some(at(20, json!({"input": 70, "output": 7, "cost_usd": 0.001}))),
            ),
        ];
        let (usage, forked, last) =
            fold_split(UsageAccumulator::default(), None, None, entries, Some(10));
        assert_eq!(last.as_deref(), Some("e3"));
        let forked = forked.expect("a fork reports its copied part");
        assert_eq!(
            forked.clone().finish_forked(),
            ForkedUsageV1 {
                turns: 2,
                function_calls: 2,
                input_tokens: 3_000,
                output_tokens: 300,
                cache_read_tokens: 400,
                cache_write_tokens: 50,
                cost_usd: 0.05,
            }
        );
        let own = usage.clone().finish_totals(1);
        assert_eq!((own.turns, own.input_tokens), (1, Some(70)));
        assert_eq!(own.cost_usd, Some(0.001));

        // Settled and read again: the cache carries both parts, and what
        // comes after the watermark is the fork's own.
        let cache = UsageCache::default();
        cache.remember("s_fork", true, last, &usage, Some(&forked));
        let hit = cache.settled("s_fork", true).unwrap();
        let (usage, forked, _) = fold_split(
            hit.usage,
            hit.forked,
            Some(hit.last_entry_id),
            vec![entry("e4", Some(at(30, json!({"input": 30, "output": 3}))))],
            Some(10),
        );
        assert_eq!(usage.finish_totals(1).input_tokens, Some(100));
        assert_eq!(forked.unwrap().finish_forked().input_tokens, 3_000);

        // A fork that copied nothing reports zeros; any other session no
        // `forked` at all.
        let (_, forked, _) = fold_split(
            UsageAccumulator::default(),
            None,
            None,
            vec![entry("e1", Some(at(20, json!({"input": 1}))))],
            Some(10),
        );
        assert_eq!(forked.unwrap().finish_forked(), ForkedUsageV1::default());
        let (usage, forked, _) = fold_split(
            UsageAccumulator::default(),
            None,
            None,
            vec![entry("e1", Some(at(5, json!({"input": 1}))))],
            None,
        );
        assert!(forked.is_none());
        let node = SessionTreeNodeV1 {
            session_id: "s".into(),
            parent_session_id: None,
            parent_turn_id: None,
            depth: 0,
        };
        let row = serde_json::to_value(usage.finish_session(&node, None)).unwrap();
        assert!(row.get("forked").is_none());
    }

    #[test]
    fn a_settled_session_resumes_from_its_last_entry() {
        let cache = UsageCache::default();
        // First read: the whole transcript.
        let (usage, last) = fold_entries(
            UsageAccumulator::default(),
            None,
            vec![
                entry("e1", Some(generation(json!({"input": 10, "output": 1})))),
                entry("e2", None),
            ],
        );
        assert_eq!(
            last.as_deref(),
            Some("e2"),
            "a custom entry still moves the watermark"
        );
        cache.remember("s", true, last, &usage, None);

        // Next read, still settled: start from e2 with what was counted.
        let hit = cache.settled("s", true).expect("settled sessions are kept");
        assert_eq!(hit.last_entry_id, "e2");
        let (usage, last) = fold_entries(
            hit.usage,
            Some(hit.last_entry_id),
            vec![entry(
                "e3",
                Some(generation(json!({"input": 5, "output": 2}))),
            )],
        );
        let totals = usage.clone().finish_totals(1);
        assert_eq!((totals.turns, totals.input_tokens), (2, Some(15)));
        assert_eq!(last.as_deref(), Some("e3"));

        // Nothing new: the watermark stays.
        let (_, last) = fold_entries(usage.clone(), last, vec![]);
        assert_eq!(last.as_deref(), Some("e3"));

        // Running again: its newest messages can still change, so it is
        // neither served from the cache nor kept in it.
        assert!(cache.settled("s", false).is_none());
        cache.remember("s", false, last, &usage, None);
        assert!(cache.settled("s", true).is_none(), "forgotten once it ran");
    }

    fn turn(turn_id: &str, status: TurnStatus) -> TurnRecord {
        TurnRecord {
            turn_id: turn_id.into(),
            status,
            ..crate::types::turn::tests::record()
        }
    }

    #[test]
    fn usage_is_cached_only_while_the_same_turn_stays_settled() {
        assert!(same_settled_turn(
            "t1",
            &turn("t1", TurnStatus::Completed),
            false
        ));
        // A turn started while the transcript was being read.
        assert!(!same_settled_turn(
            "t1",
            &turn("t2", TurnStatus::Running),
            false
        ));
        assert!(!same_settled_turn(
            "t1",
            &turn("t2", TurnStatus::Completed),
            false
        ));
        // Same turn, resumed by a function result or parked while observing.
        assert!(!same_settled_turn(
            "t1",
            &turn("t1", TurnStatus::AwaitingFunctions),
            false
        ));
        assert!(!same_settled_turn(
            "t1",
            &turn("t1", TurnStatus::Completed),
            true
        ));
        // Same turn, its finalize drained a message and reseeds the session.
        let continuing = TurnRecord {
            continues: true,
            ..turn("t1", TurnStatus::Completed)
        };
        assert!(!same_settled_turn("t1", &continuing, false));
    }

    #[test]
    fn subtree_and_omit_traces_are_opt_in() {
        let req: SessionMetricsRequestV1 =
            serde_json::from_value(json!({"session_id": "s_child"})).unwrap();
        assert!(
            !req.subtree,
            "the tree is walked from its root unless asked"
        );
        assert!(!req.omit_traces, "traces are reported unless asked");
        let req: SessionMetricsRequestV1 = serde_json::from_value(
            json!({"session_id": "s_child", "subtree": true, "omit_traces": true}),
        )
        .unwrap();
        assert!(req.subtree && req.omit_traces);
    }

    #[test]
    fn the_request_takes_either_session_id_spelling() {
        for payload in [
            json!({"root_session_id": "s_root"}),
            json!({"session_id": "s_root"}),
        ] {
            let req: SessionMetricsRequestV1 = serde_json::from_value(payload.clone()).unwrap();
            assert_eq!(req.root_session_id, "s_root", "{payload}");
            assert!(!req.omit_context, "context is reported unless asked");
        }
        let req: SessionMetricsRequestV1 =
            serde_json::from_value(json!({"root_session_id": "s_root", "omit_context": true}))
                .unwrap();
        assert!(req.omit_context);
    }

    #[test]
    fn omitted_context_is_neither_reported_nor_read_back() {
        assert_eq!(session_context(Some(7), true), (None, false));
        assert_eq!(session_context(None::<u8>, true), (None, false));
        assert_eq!(session_context(Some(7), false), (Some(7), false));
        assert_eq!(
            session_context(None::<u8>, false),
            (None, true),
            "a missing snapshot is read back from state when context is reported"
        );
    }

    #[test]
    fn unreported_usage_stays_a_present_null_never_a_measured_zero() {
        let mut usage = UsageAccumulator::default();
        usage.observe(&message(json!({
            "role": "assistant",
            "content": [],
            "stop_reason": "end",
            "usage": {"input": 7},
            "model": "model",
            "provider": "provider",
            "timestamp": 1
        })));
        let wire =
            serde_json::to_value(usage.finish_session(&session("s_root", None, 0), None)).unwrap();
        assert_eq!(wire["input_tokens"], json!(7));
        for unreported in ["output_tokens", "reasoning_tokens", "cost_usd"] {
            assert!(
                wire.get(unreported).is_some_and(serde_json::Value::is_null),
                "{unreported} must be present and null, got {:?}",
                wire.get(unreported)
            );
        }
    }

    #[test]
    fn incomplete_metrics_can_preserve_observed_values() {
        let mut usage = UsageAccumulator::default();
        usage.observe(&message(json!({
            "role": "assistant",
            "content": [{
                "type": "function_call",
                "id": "call-1",
                "function_id": "state::get",
                "arguments": {}
            }],
            "stop_reason": "function_call",
            "usage": {"input": 10, "output": 2},
            "model": "model",
            "provider": "provider",
            "timestamp": 1
        })));
        let response = SessionMetricsResponseV1 {
            root_session_id: "root".into(),
            complete: false,
            totals: usage.finish_totals(1),
            by_session: Vec::new(),
            traces: None,
        };
        assert!(!response.complete);
        assert!(response.by_session.is_empty());
        assert_eq!(response.totals.function_calls, 1);
        assert_eq!(response.totals.input_tokens, Some(10));
        assert_eq!(response.traces, None);
    }

    #[test]
    fn metrics_complete_only_for_settled_terminal_turns() {
        assert!(!terminal_snapshot(&turn("t", TurnStatus::Running), false));
        assert!(!terminal_snapshot(
            &turn("t", TurnStatus::AwaitingFunctions),
            false
        ));
        for status in [
            TurnStatus::Completed,
            TurnStatus::Cancelled,
            TurnStatus::Failed,
        ] {
            assert!(terminal_snapshot(&turn("t", status), false));
            assert!(!terminal_snapshot(&turn("t", status), true));
            let continuing = TurnRecord {
                continues: true,
                ..turn("t", status)
            };
            assert!(!terminal_snapshot(&continuing, false), "{status:?}");
        }
    }

    #[test]
    fn trace_summary_covers_only_the_session_tree_and_deduplicates_traces() {
        let sessions = [
            session("root", None, 0),
            session("child", Some("root"), 1),
            session("without-spans", Some("root"), 1),
        ];
        let summary = summarize_trace_groups(
            &sessions,
            vec![
                TraceGroup {
                    value: "root".into(),
                    trace_ids: vec!["trace-a".into(), "trace-shared".into()],
                    span_count: 5,
                    first_seen_ms: 100,
                    last_seen_ms: 300,
                    duration_ms: 200,
                    error_count: 1,
                },
                TraceGroup {
                    value: "child".into(),
                    trace_ids: vec!["trace-shared".into(), "trace-b".into()],
                    span_count: 7,
                    first_seen_ms: 250,
                    last_seen_ms: 600,
                    duration_ms: 350,
                    error_count: 2,
                },
                TraceGroup {
                    value: "unrelated".into(),
                    trace_ids: vec!["trace-other".into()],
                    span_count: 99,
                    first_seen_ms: 1,
                    last_seen_ms: 999,
                    duration_ms: 998,
                    error_count: 9,
                },
            ],
        );

        assert_eq!(summary.trace_count, 3);
        assert_eq!(summary.span_count, 12);
        assert_eq!(summary.error_span_count, 3);
        assert_eq!(summary.duration_ms, 500);
        assert_eq!(summary.by_session.len(), 3);
        assert_eq!(summary.by_session[0].trace_count, 2);
        assert_eq!(summary.by_session[1].span_count, 7);
        assert_eq!(
            summary.by_session[2],
            SessionTraceUsageV1 {
                session_id: "without-spans".into(),
                parent_session_id: Some("root".into()),
                depth: 1,
                trace_count: 0,
                span_count: 0,
                error_span_count: 0,
                duration_ms: 0,
            }
        );
    }
}
