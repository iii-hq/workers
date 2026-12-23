//! The registered function surface and its schema catalog.
//!
//! Internal handlers — the queue step, the observer targets, the
//! configuration doorbell — carry `internal: true` so they stay off the
//! catalog agents browse, and `trace_hidden: true` so their spans do not
//! clutter the trace views of the very pipeline they observe
//! (`docs/sops/trace-hidden-functions.md`).

use std::sync::Arc;

use iii_sdk::{IIIClient, RegisterFunction};
use schemars::{JsonSchema, schema::RootSchema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::asker::{self, Agent, Gate};
use crate::configuration::ConfigCell;
use crate::events::Emitter;
use crate::handover::Handover;
use crate::iii_runtime::IiiDb;
use crate::ingest::{Ingest, IngestJob};
use crate::investigation::proxies::Proxies;
use crate::investigation::record::Caller;
use crate::investigation::{Announcement, Investigations};
use crate::registry::EngineRegistry;
use crate::service::Service;
use crate::store::{Actor, Db, Store};
use crate::{
    ActivityRequestV1, ActivityResponseV1, Counters, DiagnosesListRequestV1,
    DiagnosesListResponseV1, DiagnosisNoteRequestV1, DiagnosisNoteResponseV1,
    DiagnosisRecordRequestV1, DiagnosisRecordResponseV1, DoorbellResponseV1, EvidenceGetRequestV1,
    EvidenceGetResponseV1, GroupActionRequestV1, GroupChangedEventV1, GroupChangedOpV1,
    GroupGetRequestV1, GroupGetResponseV1, GroupHistoryRequestV1, GroupHistoryResponseV1,
    GroupLinkRequestV1, GroupLinkResponseV1, GroupOptionsRequestV1, GroupOptionsResponseV1,
    GroupStateResponseV1, GroupsListRequestV1, GroupsListResponseV1, IgnoreRequestV1,
    InvestigateRequestV1, InvestigateResponseV1, InvestigationCancelRequestV1,
    InvestigationChangedEventV1, InvestigationGetRequestV1, InvestigationGetResponseV1,
    InvestigationModelsRequestV1, InvestigationModelsResponseV1, InvestigationSummaryV1,
    InvestigationsListRequestV1, InvestigationsListResponseV1, LogsListRequestV1,
    LogsListResponseV1, OccurrencesListRequestV1, OccurrencesListResponseV1, ResolveRequestV1,
    StatusRequestV1, StatusResponseV1, TraceGetRequestV1, TraceGetResponseV1, TurnCompletedEventV1,
    ids,
};

pub const STATUS_ID: &str = "sentinel::status";
pub const STATUS_DESC: &str = "Health and counters: whether ingest is enabled, the state of the engine's telemetry stores, per-source ingest counters (including values redacted on capture and traces lost before capture), group and investigation counts, and which mapped repositories are present on this machine.";

pub const GROUPS_LIST_ID: &str = "sentinel::groups::list";
pub const GROUPS_LIST_DESC: &str = "List error groups, regressions first. Filters by state, worker, time window and a search over title, message, function id and worker; defaults to the open states.";
pub const GROUPS_GET_ID: &str = "sentinel::groups::get";
pub const GROUPS_GET_DESC: &str = "Read one error group with its latest occurrence, and whether that occurrence's trace is still readable in the engine or only as the frozen snapshot.";
pub const GROUPS_RESOLVE_ID: &str = "sentinel::groups::resolve";
pub const GROUPS_RESOLVE_DESC: &str = "Mark a group resolved. With until_version_change, occurrences on the resolved version keep counting without reopening it — the fix is not deployed there yet.";
pub const GROUPS_IGNORE_ID: &str = "sentinel::groups::ignore";
pub const GROUPS_IGNORE_DESC: &str = "Ignore a group forever, for a number of further occurrences, or until the worker version changes. Occurrences keep counting either way.";
pub const GROUPS_UNIGNORE_ID: &str = "sentinel::groups::unignore";
pub const GROUPS_UNIGNORE_DESC: &str =
    "Take a group off the ignore list and back into the open list.";
pub const GROUPS_REOPEN_ID: &str = "sentinel::groups::reopen";
pub const GROUPS_REOPEN_DESC: &str =
    "Reopen a resolved or ignored group, clearing the rule that closed it.";
pub const OCCURRENCES_LIST_ID: &str = "sentinel::occurrences::list";
pub const OCCURRENCES_LIST_DESC: &str = "List the recorded occurrences of one group, newest first, each saying whether its frozen evidence is still kept.";
pub const EVIDENCE_GET_ID: &str = "sentinel::evidence::get";
pub const EVIDENCE_GET_DESC: &str = "Read the frozen evidence of one occurrence: the span tree, the logs of that trace and the session tags, captured before the engine's ring discarded them. Reports pruned when retention has removed it.";

pub const INGEST_ID: &str = "sentinel::ingest";
pub const INGEST_DESC: &str =
    "Internal durable queue step: reads one trace or log and records what failed.";
pub const ON_TRACE_ACTIVITY_ID: &str = "sentinel::on-trace-activity";
pub const ON_TRACE_ACTIVITY_DESC: &str = "Internal observer of observability::on-span; reads the tick's traces in one call and queues those that hold an error.";
pub const ON_LOG_ID: &str = "sentinel::on-log";
pub const ON_LOG_DESC: &str =
    "Internal observer of observability::on-log, filtered to ERROR records and above.";
pub const ON_TURN_COMPLETED_ID: &str = "sentinel::on-turn-completed";
pub const ON_TURN_COMPLETED_DESC: &str = "Internal doorbell for a finished investigation turn; the status is re-read rather than trusted.";
pub const ON_SCHEDULE_ID: &str = "sentinel::on-schedule";
pub const ON_SCHEDULE_DESC: &str = "Internal daily prune of buckets and archived groups.";

pub const GROUPS_HISTORY_ID: &str = "sentinel::groups::history";
pub const GROUPS_HISTORY_DESC: &str = "Every move a group has made, newest first: what changed it, why, and whether it came from the pipeline, from an agent or from a person.";

pub const DIAGNOSES_LIST_ID: &str = "sentinel::diagnoses::list";
pub const DIAGNOSES_LIST_DESC: &str = "List every diagnosis recorded against a group, newest first. Each recording is a version and none are overwritten, so the same failure diagnosed twice can be compared.";

pub const INVESTIGATE_MANY_ID: &str = "sentinel::investigate_many";
pub const INVESTIGATE_MANY_DESC: &str = "Investigate 2 to 5 issues in one read-only session using an installed profile and a required idempotency request_id. Overlapping active investigations are refused atomically.";
pub const SOURCE_READ_ID: &str = "sentinel::source::read";
pub const SOURCE_READ_DESC: &str = "Read up to 200 lines of a regular source file jailed to a Sentinel project mapped to an authorized investigation member. Session identity is mandatory; absolute paths, traversal and symlinks are refused.";

pub const INVESTIGATE_ID: &str = "sentinel::investigate";
pub const INVESTIGATE_DESC: &str = "Open an investigation on a group: a harness session beside the page that starts from the frozen evidence. Mode assisted runs a first pass immediately; mode chat only seats the evidence and waits for a person. A first pass already running is returned rather than duplicated.";
pub const INVESTIGATE_MODELS_ID: &str = "sentinel::investigate::models";
pub const INVESTIGATE_MODELS_DESC: &str = "The models an investigation can run on, as the `model` and `provider` that sentinel::investigate takes, with a name to show: for a person to pick one when the configuration names none. The one the latest investigation ran on comes first. Reads only.";
pub const INVESTIGATIONS_GET_ID: &str = "sentinel::investigations::get";
pub const INVESTIGATIONS_GET_DESC: &str =
    "Read one investigation and every diagnosis it recorded, newest first.";
pub const INVESTIGATIONS_LIST_ID: &str = "sentinel::investigations::list";
pub const INVESTIGATIONS_LIST_DESC: &str =
    "List investigations, newest first, optionally narrowed to one group or a set of states.";
pub const INVESTIGATIONS_CANCEL_ID: &str = "sentinel::investigations::cancel";
pub const INVESTIGATIONS_CANCEL_DESC: &str = "Stop an investigation's first pass. The group returns to the state it was in unless a diagnosis was already recorded.";

pub const TRACE_GET_ID: &str = "sentinel::trace::get";
pub const TRACE_GET_DESC: &str = "Read a trace from the live engine through the redactor, for an investigation comparing the frozen snapshot with what is there now. Answers null once the trace has left the engine's ring.";
pub const LOGS_LIST_ID: &str = "sentinel::logs::list";
pub const LOGS_LIST_DESC: &str =
    "Read logs from the live engine through the redactor, for an investigation.";

/// The one write an investigation may make.
pub const DIAGNOSIS_RECORD_ID: &str = "sentinel::diagnosis::record";
pub const DIAGNOSIS_RECORD_DESC: &str = "Record what an investigation concluded about a group. Called by the agent from inside its own investigation session; the session's identity comes from the invocation, never from the payload. Each call is a new version and the most recent one stands.";

pub use crate::configuration::{CONFIG_CHANGE_DESC, CONFIG_CHANGE_ID};

pub const GROUPS_OPTIONS_ID: &str = "sentinel::groups::options";
pub const GROUPS_OPTIONS_DESC: &str = "The open and ignored groups as choices (`value`, `label`, `detail`), for the settings of a widget that shows one of them. Reads only.";

pub const GROUPS_ACTIVITY_ID: &str = "sentinel::groups::activity";
pub const GROUPS_ACTIVITY_DESC: &str = "When the errors came: the count of every hour that had any, per group, for up to the 30 days the counts are kept, and with `times` the moment of each error still on record. Says where the range begins when it had to be cut, and carries the clock of `viewer_timezone` so the reader can write local times. Reads only.";

pub const GROUPS_UNDO_ID: &str = "sentinel::groups::undo";
pub const GROUPS_UNDO_DESC: &str = "Take back the last decision a person made on a group (resolve, ignore, unignore, reopen): everything it changed returns to what it was. Refused once anything else moved the group since.";
pub const GROUPS_LINK_ID: &str = "sentinel::groups::link";
pub const GROUPS_LINK_DESC: &str = "Write on a group where its fix is: the http or https address of a pull request, an issue or a page, and what to call it. It replaces the link the group had; without `url` it takes it off. It resolves nothing.";
pub const DIAGNOSIS_NOTE_ID: &str = "sentinel::diagnosis::note";
pub const DIAGNOSIS_NOTE_DESC: &str = "Leave one short sentence for the person waiting on an investigation: what was just ruled out, or found. Called by the agent from inside its own investigation while its first pass runs; the session's identity comes from the invocation, never from the payload. At most 20 per investigation.";

/// The `observability::on-span` event, delivered as output: trace ids only,
/// coalesced.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct TraceActivityEventV1 {
    #[serde(default)]
    pub trace_ids: Vec<String>,
}

/// One ERROR log as `observability::on-log` delivers it, as output.
///
/// Typed rather than taken as a free value: the published surface is what
/// interface capture records, and an untyped request there tells a reader
/// nothing. Every field is optional and anything unrecognised is carried
/// through, so a newer engine cannot break the handler.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct StoredLogEventV1 {
    #[serde(default)]
    pub timestamp_unix_nano: u64,
    #[serde(default)]
    pub observed_timestamp_unix_nano: u64,
    #[serde(default)]
    pub severity_number: i32,
    #[serde(default)]
    pub severity_text: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub attributes: serde_json::Map<String, Value>,
    #[serde(default)]
    pub trace_id: Option<String>,
    #[serde(default)]
    pub span_id: Option<String>,
    #[serde(default)]
    pub resource: serde_json::Map<String, Value>,
    #[serde(default)]
    pub service_name: String,
    #[serde(default)]
    pub instrumentation_scope_name: Option<String>,
    #[serde(default)]
    pub instrumentation_scope_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct QueuedResponseV1 {
    pub queued: u64,
    /// Ticks for this worker's own traces, dropped before the queue.
    pub phantom_dropped: u64,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct IngestResponseV1 {
    pub recorded: u64,
    pub deduped: u64,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ScheduleEventV1 {
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

/// What an observer target receives with `capture: ['output']`: the
/// activation envelope, the observed call's event as its `output`.
pub type ObservedEventV1<T> = iii_sdk::Observed<Value, T>;

/// The event an observer target was delivered. An activation without an
/// output (the observed call failed) reads as the empty event.
pub fn observed_event<T: Default>(observed: ObservedEventV1<T>) -> T {
    observed.output.unwrap_or_default()
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PruneResponseV1 {
    pub buckets_removed: u64,
    pub groups_archived: u64,
    pub evidence_pruned: u64,
}

pub struct Deps<E: EngineRegistry + 'static> {
    pub config: ConfigCell,
    pub config_error: crate::ConfigErrorCell,
    pub counters: Arc<Counters>,
    pub store: Arc<Store<IiiDb>>,
    pub service: Arc<Service<IiiDb>>,
    pub ingest: Arc<Ingest<IiiDb, E>>,
    pub investigations: Arc<Investigations<IiiDb>>,
    pub proxies: Arc<Proxies>,
    pub handover: Arc<Handover>,
    pub gate: Arc<dyn Gate>,
    pub emitter: Arc<Emitter>,
}

pub fn register_all<E: EngineRegistry + 'static>(iii: &IIIClient, deps: &Arc<Deps<E>>) {
    let current = deps.clone();
    iii.register_function(
        STATUS_ID,
        RegisterFunction::new_async(move |_request: StatusRequestV1| {
            let deps = current.clone();
            async move { Ok::<_, iii_sdk::errors::Error>(status(&deps).await) }
        })
        .description(STATUS_DESC)
        .metadata(json!({ "title": "Check that it is watching for errors" })),
    );

    let current = deps.clone();
    iii.register_function(
        GROUPS_LIST_ID,
        RegisterFunction::new_async(move |request: GroupsListRequestV1| {
            let deps = current.clone();
            async move { deps.service.list(request).await.map_err(Into::into) }
        })
        .description(GROUPS_LIST_DESC)
        .metadata(json!({ "title": "List the problems, returned ones first" })),
    );

    let current = deps.clone();
    iii.register_function(
        GROUPS_ACTIVITY_ID,
        RegisterFunction::new_async(move |request: ActivityRequestV1| {
            let deps = current.clone();
            async move {
                let kept_days = deps.config.read().await.retention.buckets_days;
                deps.service
                    .activity(request, kept_days)
                    .await
                    .map_err(iii_sdk::errors::Error::from)
            }
        })
        .description(GROUPS_ACTIVITY_DESC)
        .metadata(json!({ "title": "See how many errors came each hour" })),
    );

    let current = deps.clone();
    iii.register_function(
        GROUPS_OPTIONS_ID,
        RegisterFunction::new_async(move |_request: GroupOptionsRequestV1| {
            let deps = current.clone();
            async move { deps.service.options().await.map_err(Into::into) }
        })
        .description(GROUPS_OPTIONS_DESC)
        .metadata(json!({ "title": "List the problems a widget can show" })),
    );

    let current = deps.clone();
    iii.register_function(
        GROUPS_GET_ID,
        RegisterFunction::new_async(move |request: GroupGetRequestV1| {
            let deps = current.clone();
            async move { deps.service.get(request).await.map_err(Into::into) }
        })
        .description(GROUPS_GET_DESC)
        .metadata(json!({ "title": "See one problem and its last error" })),
    );

    let current = deps.clone();
    iii.register_function(
        GROUPS_RESOLVE_ID,
        RegisterFunction::new_async(move |request: ResolveRequestV1| {
            let deps = current.clone();
            async move {
                let arguments = json!({
                    "group_id": request.group_id,
                    "until_version_change": request.until_version_change,
                });
                let by = decides(&deps, GROUPS_RESOLVE_ID, arguments).await?;
                let response = deps.service.deciding_as(by).resolve(request).await?;
                announce(&deps, &response).await;
                Ok::<_, iii_sdk::errors::Error>(response)
            }
        })
        .description(GROUPS_RESOLVE_DESC)
        .metadata(json!({ "title": "Close a problem that is solved" })),
    );

    let current = deps.clone();
    iii.register_function(
        GROUPS_IGNORE_ID,
        RegisterFunction::new_async(move |request: IgnoreRequestV1| {
            let deps = current.clone();
            async move {
                let arguments = json!({ "group_id": request.group_id, "rule": request.rule });
                let by = decides(&deps, GROUPS_IGNORE_ID, arguments).await?;
                let response = deps.service.deciding_as(by).ignore(request).await?;
                announce(&deps, &response).await;
                Ok::<_, iii_sdk::errors::Error>(response)
            }
        })
        .description(GROUPS_IGNORE_DESC)
        .metadata(json!({ "title": "Silence a problem, and still count it" })),
    );

    let current = deps.clone();
    iii.register_function(
        GROUPS_UNIGNORE_ID,
        RegisterFunction::new_async(move |request: GroupActionRequestV1| {
            let deps = current.clone();
            async move {
                let response = unignore(&deps.service, request).await?;
                announce(&deps, &response).await;
                Ok::<_, iii_sdk::errors::Error>(response)
            }
        })
        .description(GROUPS_UNIGNORE_DESC)
        .metadata(json!({ "title": "Hear a silenced problem again" })),
    );

    let current = deps.clone();
    iii.register_function(
        GROUPS_REOPEN_ID,
        RegisterFunction::new_async(move |request: GroupActionRequestV1| {
            let deps = current.clone();
            async move {
                let response = reopen(&deps.service, request).await?;
                announce(&deps, &response).await;
                Ok::<_, iii_sdk::errors::Error>(response)
            }
        })
        .description(GROUPS_REOPEN_DESC)
        .metadata(json!({ "title": "Open a closed problem again" })),
    );

    let current = deps.clone();
    iii.register_function(
        GROUPS_UNDO_ID,
        RegisterFunction::new_async(move |request: GroupActionRequestV1| {
            let deps = current.clone();
            async move {
                // It may close again what a person reopened.
                let arguments = json!({ "group_id": request.group_id });
                let by = decides(&deps, GROUPS_UNDO_ID, arguments).await?;
                let response = deps.service.deciding_as(by).undo(request).await?;
                announce(&deps, &response).await;
                Ok::<_, iii_sdk::errors::Error>(response)
            }
        })
        .description(GROUPS_UNDO_DESC)
        .metadata(json!({ "title": "Take back the last decision on a problem" })),
    );

    let current = deps.clone();
    iii.register_function(
        GROUPS_LINK_ID,
        RegisterFunction::new_async(move |request: GroupLinkRequestV1| {
            let deps = current.clone();
            async move {
                let response = deps.service.link(request).await?;
                announce_link(&deps, &response.group_id).await;
                Ok::<_, iii_sdk::errors::Error>(response)
            }
        })
        .description(GROUPS_LINK_DESC)
        .metadata(json!({ "title": "Link a problem to its fix" })),
    );

    let current = deps.clone();
    iii.register_function(
        OCCURRENCES_LIST_ID,
        RegisterFunction::new_async(move |request: OccurrencesListRequestV1| {
            let deps = current.clone();
            async move { deps.service.occurrences(request).await.map_err(Into::into) }
        })
        .description(OCCURRENCES_LIST_DESC)
        .metadata(json!({ "title": "List a problem's errors, newest first" })),
    );

    let current = deps.clone();
    iii.register_function(
        EVIDENCE_GET_ID,
        RegisterFunction::new_async(move |request: EvidenceGetRequestV1| {
            let deps = current.clone();
            async move { deps.service.evidence(request).await.map_err(Into::into) }
        })
        .description(EVIDENCE_GET_DESC)
        .metadata(json!({ "title": "See what was kept about one error" })),
    );

    let current = deps.clone();
    iii.register_function(
        GROUPS_HISTORY_ID,
        RegisterFunction::new_async(move |request: GroupHistoryRequestV1| {
            let deps = current.clone();
            async move { deps.service.history(request).await.map_err(Into::into) }
        })
        .description(GROUPS_HISTORY_DESC)
        .metadata(json!({ "title": "See a problem's history" })),
    );

    let current = deps.clone();
    iii.register_function(
        DIAGNOSES_LIST_ID,
        RegisterFunction::new_async(move |request: DiagnosesListRequestV1| {
            let deps = current.clone();
            async move { deps.service.diagnoses(request).await.map_err(Into::into) }
        })
        .description(DIAGNOSES_LIST_DESC)
        .metadata(json!({ "title": "See what agents found about a problem" })),
    );

    let current = deps.clone();
    iii.register_function(
        SOURCE_READ_ID,
        RegisterFunction::new_async(
            move |request: crate::investigation::source::SourceReadRequest| {
                let deps = current.clone();
                async move {
                    let caller = Caller {
                        session_id: iii_helpers::observability::get_baggage_entry("iii.session.id"),
                        turn_id: iii_helpers::observability::get_baggage_entry("iii.message.id"),
                    };
                    deps.investigations
                        .source_read(caller, request)
                        .await
                        .map_err(iii_sdk::errors::Error::from)
                }
            },
        )
        .description(SOURCE_READ_DESC)
        .metadata(json!({ "title": "Read the code of a failing worker" })),
    );
    let current = deps.clone();
    iii.register_function(
        INVESTIGATE_MANY_ID,
        RegisterFunction::new_async(move |request: crate::InvestigateManyRequestV1| {
            let deps = current.clone();
            async move {
                let outcome = deps
                    .investigations
                    .investigate_many_for(request, Agent::calling())
                    .await?;
                broadcast(&deps, outcome.events).await;
                Ok::<crate::InvestigateManyResponseV1, iii_sdk::errors::Error>(outcome.value)
            }
        })
        .description(INVESTIGATE_MANY_DESC)
        .metadata(json!({ "title": "Ask an agent about 2 to 5 problems" })),
    );

    // ── investigation ───────────────────────────────────────────────────
    let current = deps.clone();
    iii.register_function(
        INVESTIGATE_ID,
        RegisterFunction::new_async(move |request: InvestigateRequestV1| {
            let deps = current.clone();
            async move {
                let outcome = deps
                    .investigations
                    .investigate_for(request, Agent::calling())
                    .await?;
                broadcast(&deps, outcome.events).await;
                Ok::<InvestigateResponseV1, iii_sdk::errors::Error>(outcome.value)
            }
        })
        .description(INVESTIGATE_DESC)
        .metadata(json!({ "title": "Ask an agent why a problem happens" })),
    );

    let current = deps.clone();
    iii.register_function(
        INVESTIGATE_MODELS_ID,
        RegisterFunction::new_async(move |_request: InvestigationModelsRequestV1| {
            let deps = current.clone();
            async move {
                deps.investigations
                    .models()
                    .await
                    .map_err(iii_sdk::errors::Error::from)
            }
        })
        .description(INVESTIGATE_MODELS_DESC)
        .metadata(json!({ "title": "List models that can look for a cause" })),
    );

    let current = deps.clone();
    iii.register_function(
        INVESTIGATIONS_GET_ID,
        RegisterFunction::new_async(move |request: InvestigationGetRequestV1| {
            let deps = current.clone();
            async move {
                deps.investigations
                    .get(request)
                    .await
                    .map_err(iii_sdk::errors::Error::from)
            }
        })
        .description(INVESTIGATIONS_GET_DESC)
        .metadata(json!({ "title": "See one investigation and what it found" })),
    );

    let current = deps.clone();
    iii.register_function(
        INVESTIGATIONS_LIST_ID,
        RegisterFunction::new_async(move |request: InvestigationsListRequestV1| {
            let deps = current.clone();
            async move {
                deps.investigations
                    .list(request)
                    .await
                    .map_err(iii_sdk::errors::Error::from)
            }
        })
        .description(INVESTIGATIONS_LIST_DESC)
        .metadata(json!({ "title": "List investigations, newest first" })),
    );

    let current = deps.clone();
    iii.register_function(
        INVESTIGATIONS_CANCEL_ID,
        RegisterFunction::new_async(move |request: InvestigationCancelRequestV1| {
            let deps = current.clone();
            async move {
                let outcome = deps.investigations.cancel(request).await?;
                broadcast(&deps, outcome.events).await;
                Ok::<InvestigationSummaryV1, iii_sdk::errors::Error>(outcome.value)
            }
        })
        .description(INVESTIGATIONS_CANCEL_DESC)
        .metadata(json!({ "title": "Stop the agent looking into a problem" })),
    );

    // The agent's record. Its identity comes from the invocation's
    // baggage — and *where* that is read is load-bearing. The SDK evaluates
    // `handler(request)` and only then wraps the future it returned with the
    // invocation's OTel context (`iii-sdk-0.23.0/src/iii.rs:2327`), so the
    // closure body runs **outside** that context and sees no baggage at all.
    // Reading it inside the async block is what puts the read under the
    // context; the same reason a bare `tokio::spawn` would lose it.
    let current = deps.clone();
    iii.register_function(
        DIAGNOSIS_RECORD_ID,
        RegisterFunction::new_async(move |request: DiagnosisRecordRequestV1| {
            let deps = current.clone();
            async move {
                let caller = Caller {
                    session_id: iii_helpers::observability::get_baggage_entry("iii.session.id"),
                    turn_id: iii_helpers::observability::get_baggage_entry("iii.message.id"),
                };
                let outcome = deps.investigations.record(caller, request).await?;
                broadcast(&deps, outcome.events).await;
                Ok::<DiagnosisRecordResponseV1, iii_sdk::errors::Error>(outcome.value)
            }
        })
        .description(DIAGNOSIS_RECORD_DESC)
        .metadata(json!({ "title": "Write down the cause an agent found" })),
    );

    // The baggage is read inside the async block, for the reason above.
    let current = deps.clone();
    iii.register_function(
        DIAGNOSIS_NOTE_ID,
        RegisterFunction::new_async(move |request: DiagnosisNoteRequestV1| {
            let deps = current.clone();
            async move {
                let caller = Caller {
                    session_id: iii_helpers::observability::get_baggage_entry("iii.session.id"),
                    turn_id: iii_helpers::observability::get_baggage_entry("iii.message.id"),
                };
                let outcome = deps.investigations.note(caller, request).await?;
                broadcast(&deps, outcome.events).await;
                Ok::<DiagnosisNoteResponseV1, iii_sdk::errors::Error>(outcome.value)
            }
        })
        .description(DIAGNOSIS_NOTE_DESC)
        .metadata(json!({ "title": "Leave a note while looking for the cause" })),
    );

    let current = deps.clone();
    iii.register_function(
        TRACE_GET_ID,
        RegisterFunction::new_async(move |request: TraceGetRequestV1| {
            let deps = current.clone();
            async move {
                deps.proxies
                    .trace(request)
                    .await
                    .map_err(iii_sdk::errors::Error::from)
            }
        })
        .description(TRACE_GET_DESC)
        .metadata(json!({ "title": "Read one trace, with secrets hidden" })),
    );

    let current = deps.clone();
    iii.register_function(
        LOGS_LIST_ID,
        RegisterFunction::new_async(move |request: LogsListRequestV1| {
            let deps = current.clone();
            async move {
                deps.proxies
                    .logs(request)
                    .await
                    .map_err(iii_sdk::errors::Error::from)
            }
        })
        .description(LOGS_LIST_DESC)
        .metadata(json!({ "title": "Read the logs, with secrets hidden" })),
    );

    // ── internal: the pipeline's own plumbing ───────────────────────────
    let current = deps.clone();
    iii.register_function(
        ON_TRACE_ACTIVITY_ID,
        RegisterFunction::new_async(move |observed: ObservedEventV1<TraceActivityEventV1>| {
            let deps = current.clone();
            let event = observed_event(observed);
            async move { Ok::<_, iii_sdk::errors::Error>(on_trace_activity(&deps, event).await) }
        })
        .description(ON_TRACE_ACTIVITY_DESC)
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let current = deps.clone();
    iii.register_function(
        ON_LOG_ID,
        RegisterFunction::new_async(move |observed: ObservedEventV1<StoredLogEventV1>| {
            let deps = current.clone();
            let log = observed_event(observed);
            async move { Ok::<_, iii_sdk::errors::Error>(on_log(&deps, log).await) }
        })
        .description(ON_LOG_DESC)
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let current = deps.clone();
    iii.register_function(
        INGEST_ID,
        RegisterFunction::new_async(move |job: IngestJob| {
            let deps = current.clone();
            // Off the connection thread: the pipeline's own calls come back
            // over the socket it would otherwise be holding. See `offload`.
            crate::offload::offload(async move { ingest(&deps, job).await.map_err(Into::into) })
        })
        .description(INGEST_DESC)
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let current = deps.clone();
    iii.register_function(
        ON_TURN_COMPLETED_ID,
        RegisterFunction::new_async(move |observed: ObservedEventV1<TurnCompletedEventV1>| {
            let deps = current.clone();
            let event = observed_event(observed);
            async move {
                let outcome = deps.investigations.on_turn_completed(event).await?;
                broadcast(&deps, outcome.events).await;
                Ok::<DoorbellResponseV1, iii_sdk::errors::Error>(outcome.value)
            }
        })
        .description(ON_TURN_COMPLETED_DESC)
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let current = deps.clone();
    iii.register_function(
        ON_SCHEDULE_ID,
        RegisterFunction::new_async(move |_tick: ObservedEventV1<ScheduleEventV1>| {
            let deps = current.clone();
            async move { prune(&deps).await.map_err(Into::into) }
        })
        .description(ON_SCHEDULE_DESC)
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );
}

/// Stops a decision that is a person's, asked for by an agent alone.
async fn decides<E: EngineRegistry>(
    deps: &Deps<E>,
    function_id: &str,
    arguments: Value,
) -> Result<Actor, crate::SentinelError> {
    let agent = Agent::calling();
    asker::may_decide(deps.gate.as_ref(), agent.as_ref(), function_id, &arguments).await
}

/// Whoever is calling. For what silences nothing: no person is asked first.
fn caller() -> Actor {
    Agent::calling().map_or(Actor::Console, |agent| agent.decides(false))
}

pub async fn unignore<D: Db>(
    service: &Service<D>,
    request: GroupActionRequestV1,
) -> Result<GroupStateResponseV1, crate::SentinelError> {
    service.deciding_as(caller()).unignore(request).await
}

pub async fn reopen<D: Db>(
    service: &Service<D>,
    request: GroupActionRequestV1,
) -> Result<GroupStateResponseV1, crate::SentinelError> {
    service.deciding_as(caller()).reopen(request).await
}

async fn status<E: EngineRegistry>(deps: &Deps<E>) -> StatusResponseV1 {
    let config = deps.config.read().await.clone();
    let config_error = deps.config_error.read().await.clone();
    let groups = deps.store.group_counts().await.unwrap_or_default();
    let investigations = deps.store.investigation_counts().await.unwrap_or_default();
    if let Ok(pending) = deps.store.pending_log_count().await {
        deps.counters.set_logs_pending_join(pending);
    }
    if let Ok(groups) = deps.store.same_as_count().await {
        deps.counters
            .set_pass(|pass| pass.groups_same_as_another = groups);
    }
    deps.counters
        .set_tick_backlog(deps.ingest.tick_backlog_len());
    deps.counters
        .snapshot(&config, ids::now_ms(), groups, investigations, config_error)
}

/// The tick handler does as little as possible: the engine ignores its result,
/// and a slow one holds an in-flight slot of the observer. Its one read is worth
/// it because nearly every trace that ticks is clean, and a durable job for each
/// costs far more than reading them all together.
async fn on_trace_activity<E: EngineRegistry + 'static>(
    deps: &Arc<Deps<E>>,
    event: TraceActivityEventV1,
) -> QueuedResponseV1 {
    if !deps.counters.is_ready() {
        deps.counters.add_dropped_not_ready(1);
        return QueuedResponseV1 {
            queued: 0,
            phantom_dropped: 0,
        };
    }
    let (wanted, phantom_dropped) = deps.ingest.filter_tick(&event.trace_ids).await;
    let queued = queue_traces(deps, wanted).await;
    drain_tick_backlog_later(deps);
    QueuedResponseV1 {
        queued,
        phantom_dropped,
    }
}

async fn queue_traces<E: EngineRegistry>(deps: &Deps<E>, trace_ids: Vec<String>) -> u64 {
    let mut queued = 0;
    for trace_id in trace_ids {
        queued += u64::from(deps.handover.hand(IngestJob::Trace { trace_id }).await);
    }
    queued
}

/// Ids a tick read leaves behind (a failed or busy read, or the handler's
/// batch cap) wait for the next tick, which may never come once the traces
/// that failed have gone quiet. This reads them once they are due, one
/// scheduled read at a time and at least one read window apart, so a handler
/// still busy with the backlog is not polled in a loop.
fn drain_tick_backlog_later<E: EngineRegistry + 'static>(deps: &Arc<Deps<E>>) {
    let Some(due) = deps.ingest.tick_backlog_due() else {
        return;
    };
    if !deps.ingest.claim_tick_drain() {
        return;
    }
    let deps = deps.clone();
    // Stay in the activation's trace: the engine does not tick on-span for
    // it, so the reads and jobs below are not ingested back as new activity.
    let activation = iii_helpers::observability::capture_otel_context();
    tokio::spawn(activation.attach(async move {
        let earliest = tokio::time::Instant::now() + crate::ingest::TICK_READ_DELAY;
        tokio::time::sleep_until(due.max(earliest)).await;
        deps.ingest.release_tick_drain();
        if deps.counters.is_ready() {
            let (wanted, _) = deps.ingest.filter_tick(&[]).await;
            queue_traces(&deps, wanted).await;
        }
        drain_tick_backlog_later(&deps);
    }));
}

async fn on_log<E: EngineRegistry>(deps: &Deps<E>, log: StoredLogEventV1) -> QueuedResponseV1 {
    if !deps.counters.is_ready() {
        deps.counters.add_dropped_not_ready(1);
        return QueuedResponseV1 {
            queued: 0,
            phantom_dropped: 0,
        };
    }
    let trace_id = log
        .trace_id
        .clone()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "-".into());
    let log = serde_json::to_value(log).unwrap_or(Value::Null);
    let taken = deps.handover.hand(IngestJob::Log { trace_id, log }).await;
    QueuedResponseV1 {
        queued: u64::from(taken),
        phantom_dropped: 0,
    }
}

async fn ingest<E: EngineRegistry>(
    deps: &Deps<E>,
    job: IngestJob,
) -> Result<IngestResponseV1, crate::SentinelError> {
    let report = deps.ingest.take(job, &deps.config).await?;
    deps.counters.sub_queued(1);

    for event in &report.events {
        let op = if event.created {
            GroupChangedOpV1::Created
        } else if event.reason.is_some() {
            GroupChangedOpV1::Status
        } else {
            GroupChangedOpV1::Occurrence
        };
        deps.emitter
            .group_changed(crate::events::group_event(
                op,
                &event.group_id,
                event.status,
                occurrence_count(deps, &event.group_id).await,
                event.reason,
            ))
            .await;
    }
    for follow_up in report.follow_up {
        deps.handover.hand(follow_up).await;
    }
    Ok(IngestResponseV1 {
        recorded: report.recorded,
        deduped: report.deduped,
    })
}

async fn prune<E: EngineRegistry>(deps: &Deps<E>) -> Result<PruneResponseV1, crate::SentinelError> {
    let config = deps.config.read().await.clone();
    let outcome = crate::retention::prune(&deps.store, &config).await?;
    Ok(PruneResponseV1 {
        buckets_removed: outcome.buckets_removed,
        groups_archived: outcome.groups_archived,
        evidence_pruned: outcome.evidence_pruned,
    })
}

/// Deliver whatever an investigation decided. The decision logic returns
/// events rather than emitting them, so every path through it is testable
/// without a live client.
pub async fn broadcast<E: EngineRegistry>(deps: &Arc<Deps<E>>, events: Vec<Announcement>) {
    for event in events {
        match event {
            Announcement::Group(state) => announce(deps, &state).await,
            Announcement::Investigation(event) => {
                deps.emitter.investigation_changed(event).await;
            }
        }
    }
}

/// Tell the console a human decision landed.
async fn announce<E: EngineRegistry>(deps: &Arc<Deps<E>>, response: &GroupStateResponseV1) {
    if response.reason.is_none() {
        return;
    }
    deps.emitter
        .group_changed(crate::events::group_event(
            GroupChangedOpV1::Status,
            &response.group_id,
            response.status,
            occurrence_count(deps, &response.group_id).await,
            response.reason,
        ))
        .await;
}

/// A link changes what a group shows and not where it is: the event says the
/// status it has, without a reason.
async fn announce_link<E: EngineRegistry>(deps: &Arc<Deps<E>>, group_id: &str) {
    if let Ok(Some(group)) = deps.store.group_by_id(group_id).await {
        deps.emitter
            .group_changed(crate::events::group_event(
                GroupChangedOpV1::Status,
                group_id,
                group.state.status,
                group.state.occurrence_count,
                None,
            ))
            .await;
    }
}

async fn occurrence_count<E: EngineRegistry>(deps: &Deps<E>, group_id: &str) -> u64 {
    deps.store
        .group_by_id(group_id)
        .await
        .ok()
        .flatten()
        .map(|group| group.state.occurrence_count)
        .unwrap_or_default()
}

pub struct FunctionSpec {
    pub function_id: &'static str,
    pub description: &'static str,
    pub request_schema: RootSchema,
    pub response_schema: RootSchema,
}

fn schema_of<T: JsonSchema>() -> RootSchema {
    schemars::r#gen::SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<T>()
}

fn spec<Req: JsonSchema, Resp: JsonSchema>(
    function_id: &'static str,
    description: &'static str,
) -> FunctionSpec {
    FunctionSpec {
        function_id,
        description,
        request_schema: schema_of::<Req>(),
        response_schema: schema_of::<Resp>(),
    }
}

/// Every function this worker registers, with its published schemas. Golden
/// tested: a surface change that is not deliberate fails the build.
pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<StatusRequestV1, StatusResponseV1>(STATUS_ID, STATUS_DESC),
        spec::<GroupsListRequestV1, GroupsListResponseV1>(GROUPS_LIST_ID, GROUPS_LIST_DESC),
        spec::<ActivityRequestV1, ActivityResponseV1>(GROUPS_ACTIVITY_ID, GROUPS_ACTIVITY_DESC),
        spec::<GroupOptionsRequestV1, GroupOptionsResponseV1>(
            GROUPS_OPTIONS_ID,
            GROUPS_OPTIONS_DESC,
        ),
        spec::<GroupGetRequestV1, GroupGetResponseV1>(GROUPS_GET_ID, GROUPS_GET_DESC),
        spec::<ResolveRequestV1, GroupStateResponseV1>(GROUPS_RESOLVE_ID, GROUPS_RESOLVE_DESC),
        spec::<IgnoreRequestV1, GroupStateResponseV1>(GROUPS_IGNORE_ID, GROUPS_IGNORE_DESC),
        spec::<GroupActionRequestV1, GroupStateResponseV1>(
            GROUPS_UNIGNORE_ID,
            GROUPS_UNIGNORE_DESC,
        ),
        spec::<GroupActionRequestV1, GroupStateResponseV1>(GROUPS_REOPEN_ID, GROUPS_REOPEN_DESC),
        spec::<GroupActionRequestV1, GroupStateResponseV1>(GROUPS_UNDO_ID, GROUPS_UNDO_DESC),
        spec::<GroupLinkRequestV1, GroupLinkResponseV1>(GROUPS_LINK_ID, GROUPS_LINK_DESC),
        spec::<OccurrencesListRequestV1, OccurrencesListResponseV1>(
            OCCURRENCES_LIST_ID,
            OCCURRENCES_LIST_DESC,
        ),
        spec::<EvidenceGetRequestV1, EvidenceGetResponseV1>(EVIDENCE_GET_ID, EVIDENCE_GET_DESC),
        spec::<GroupHistoryRequestV1, GroupHistoryResponseV1>(
            GROUPS_HISTORY_ID,
            GROUPS_HISTORY_DESC,
        ),
        spec::<DiagnosesListRequestV1, DiagnosesListResponseV1>(
            DIAGNOSES_LIST_ID,
            DIAGNOSES_LIST_DESC,
        ),
        spec::<InvestigateRequestV1, InvestigateResponseV1>(INVESTIGATE_ID, INVESTIGATE_DESC),
        spec::<crate::InvestigateManyRequestV1, crate::InvestigateManyResponseV1>(
            INVESTIGATE_MANY_ID,
            INVESTIGATE_MANY_DESC,
        ),
        spec::<
            crate::investigation::source::SourceReadRequest,
            crate::investigation::source::SourceReadResponse,
        >(SOURCE_READ_ID, SOURCE_READ_DESC),
        spec::<InvestigationModelsRequestV1, InvestigationModelsResponseV1>(
            INVESTIGATE_MODELS_ID,
            INVESTIGATE_MODELS_DESC,
        ),
        spec::<InvestigationGetRequestV1, InvestigationGetResponseV1>(
            INVESTIGATIONS_GET_ID,
            INVESTIGATIONS_GET_DESC,
        ),
        spec::<InvestigationsListRequestV1, InvestigationsListResponseV1>(
            INVESTIGATIONS_LIST_ID,
            INVESTIGATIONS_LIST_DESC,
        ),
        spec::<InvestigationCancelRequestV1, InvestigationSummaryV1>(
            INVESTIGATIONS_CANCEL_ID,
            INVESTIGATIONS_CANCEL_DESC,
        ),
        spec::<DiagnosisRecordRequestV1, DiagnosisRecordResponseV1>(
            DIAGNOSIS_RECORD_ID,
            DIAGNOSIS_RECORD_DESC,
        ),
        spec::<DiagnosisNoteRequestV1, DiagnosisNoteResponseV1>(
            DIAGNOSIS_NOTE_ID,
            DIAGNOSIS_NOTE_DESC,
        ),
        spec::<TraceGetRequestV1, TraceGetResponseV1>(TRACE_GET_ID, TRACE_GET_DESC),
        spec::<LogsListRequestV1, LogsListResponseV1>(LOGS_LIST_ID, LOGS_LIST_DESC),
        spec::<ObservedEventV1<TraceActivityEventV1>, QueuedResponseV1>(
            ON_TRACE_ACTIVITY_ID,
            ON_TRACE_ACTIVITY_DESC,
        ),
        spec::<ObservedEventV1<StoredLogEventV1>, QueuedResponseV1>(ON_LOG_ID, ON_LOG_DESC),
        spec::<IngestJob, IngestResponseV1>(INGEST_ID, INGEST_DESC),
        spec::<ObservedEventV1<TurnCompletedEventV1>, DoorbellResponseV1>(
            ON_TURN_COMPLETED_ID,
            ON_TURN_COMPLETED_DESC,
        ),
        spec::<ObservedEventV1<ScheduleEventV1>, PruneResponseV1>(ON_SCHEDULE_ID, ON_SCHEDULE_DESC),
        spec::<iii_config_client::OnConfigChangeEvent, iii_config_client::OnConfigChangeResponse>(
            CONFIG_CHANGE_ID,
            CONFIG_CHANGE_DESC,
        ),
        spec::<GroupChangedEventV1, GroupChangedEventV1>(
            crate::events::ON_GROUP_CHANGED_FN,
            crate::events::ON_GROUP_CHANGED_DESC,
        ),
        spec::<InvestigationChangedEventV1, InvestigationChangedEventV1>(
            crate::events::ON_INVESTIGATION_CHANGED_FN,
            crate::events::ON_INVESTIGATION_CHANGED_DESC,
        ),
    ]
}

/// Function ids a joint investigation may call.
pub const JOINT_ALLOW: [&str; 2] = [DIAGNOSIS_RECORD_ID, SOURCE_READ_ID];

/// Function ids an investigation session may call. There is no approval gate
/// in this design, so this list is the whole permission model.
///
/// The agent reads error text that a stranger may have written, so what it
/// may do is what that text could talk it into. It reads the code of one
/// checkout ([`investigation_allow`]). Of GitHub it has the searches alone:
/// their words go to GitHub, under the login of `gh` on this machine, and
/// nowhere else.
///
/// Nothing here may take an address, or a name that can hold one. There is no
/// `web::*`, where a plain GET carries a file, and no GitHub read that takes a
/// `repo` or an `owner`: `gh` reads `HOST/OWNER/REPO`, and asks that host.
///
/// A github worker that refuses a host (`github::info`, `repo_boundary`) is not
/// enough to list them here. This list names functions and not what they are
/// called with, so the agent would read every repository the login of `gh` can
/// see, and another worker can register `github::info` first and say so. They
/// come back as a function of this worker's, that names the repository of the
/// project by itself and asks `engine::functions::info` whose the reads are.
/// Never `github::*`, which also holds `github::exec`, `github::api`, the
/// comments and the merge.
pub const INVESTIGATION_ALLOW: [&str; 16] = [
    "coder::info",
    "coder::read-file",
    "coder::search",
    "coder::list-folder",
    "coder::tree",
    "engine::functions::info",
    "engine::functions::list",
    EVIDENCE_GET_ID,
    TRACE_GET_ID,
    LOGS_LIST_ID,
    DIAGNOSIS_RECORD_ID,
    DIAGNOSIS_NOTE_ID,
    "github::search::code",
    "github::search::issues",
    "github::search::prs",
    "github::search::repos",
];

/// What one investigation is allowed. `coder::*` only when it `reads_code`:
/// a checkout is mapped to the worker that failed, and the harness holds the
/// session to it. Without both, those functions reach whatever folders the
/// machine has open to them.
pub fn investigation_allow(reads_code: bool) -> Vec<&'static str> {
    INVESTIGATION_ALLOW
        .into_iter()
        .filter(|id| reads_code || !id.starts_with("coder::"))
        .collect()
}

/// Denied outright. Deny wins over allow in the harness policy, so a function
/// added to this worker later is refused until somebody decides otherwise.
pub const INVESTIGATION_DENY: [&str; 24] = [
    SOURCE_READ_ID,
    "shell::*",
    "state::*",
    "queue::*",
    "worktree::*",
    "harness::*",
    "configuration::*",
    "storage::*",
    "database::*",
    "engine::traces::*",
    "engine::logs::*",
    "web::*",
    "session::*",
    "router::*",
    "sentinel::groups::*",
    "sentinel::investigate",
    INVESTIGATE_MODELS_ID,
    INVESTIGATE_MANY_ID,
    "sentinel::investigations::*",
    "sentinel::on-*",
    "sentinel::ingest",
    // The agent works from the evidence it was handed and the code it can
    // read. The worker's own health surface and the list of every other
    // occurrence are the console's, not the investigation's.
    "sentinel::status",
    "sentinel::occurrences::list",
    // An investigation reasons from the evidence it was handed. Reading what
    // an earlier one concluded would anchor it to that answer, which is the
    // opposite of what a second opinion is for.
    DIAGNOSES_LIST_ID,
];

#[cfg(test)]
mod tests {
    use super::*;
    /// What iii delivers to an observer target with `capture: ['output']`:
    /// the activation envelope, the observed call's event as `output`.
    fn envelope(function_id: &str, output: Value) -> Value {
        json!({
            "observer_id": "obs-1",
            "activation_id": "act-1",
            "function_id": function_id,
            "invocation_id": "inv-1",
            "status": "success",
            "started_at_ms": 1,
            "duration_ms": 0.5,
            "output": output,
        })
    }

    #[test]
    fn observer_targets_read_their_event_from_the_observed_envelope() {
        let spans: ObservedEventV1<TraceActivityEventV1> = serde_json::from_value(envelope(
            "observability::on-span",
            json!({ "trace_ids": ["t1", "t2"] }),
        ))
        .unwrap();
        assert_eq!(observed_event(spans).trace_ids, vec!["t1", "t2"]);

        let log: ObservedEventV1<StoredLogEventV1> = serde_json::from_value(envelope(
            "observability::on-log",
            json!({ "severity_number": 17, "body": "boom", "trace_id": "t1", "service_name": "api" }),
        ))
        .unwrap();
        let log = observed_event(log);
        assert_eq!(log.severity_number, 17);
        assert_eq!(log.body, "boom");
        assert_eq!(log.trace_id.as_deref(), Some("t1"));
        assert_eq!(log.service_name, "api");

        // The turn's own status, never the envelope's `status: success`.
        let turn: ObservedEventV1<TurnCompletedEventV1> = serde_json::from_value(envelope(
            "harness::on-turn-completed",
            json!({ "session_id": "s1", "turn_id": "t9", "status": "failed", "terminal": true }),
        ))
        .unwrap();
        let turn = observed_event(turn);
        assert_eq!(turn.session_id, "s1");
        assert_eq!(turn.turn_id.as_deref(), Some("t9"));
        assert_eq!(turn.status.as_deref(), Some("failed"));
        assert_eq!(turn.terminal, Some(true));

        let tick: ObservedEventV1<ScheduleEventV1> = serde_json::from_value(envelope(
            "cron::on-tick",
            json!({ "expression": "0 0 3 * * *" }),
        ))
        .unwrap();
        let _ = observed_event(tick);

        // An activation without an output (an error) reads as an empty event.
        let mut empty = envelope("harness::on-turn-completed", Value::Null);
        empty.as_object_mut().unwrap().remove("output");
        let turn: ObservedEventV1<TurnCompletedEventV1> = serde_json::from_value(empty).unwrap();
        assert_eq!(observed_event(turn).session_id, "");
    }

    #[test]
    fn the_only_writes_an_investigation_can_make_are_its_diagnosis_and_its_notes() {
        let own: Vec<&str> = INVESTIGATION_ALLOW
            .iter()
            .copied()
            .filter(|id| id.starts_with("sentinel::"))
            .collect();
        assert_eq!(
            own,
            vec![
                EVIDENCE_GET_ID,
                TRACE_GET_ID,
                LOGS_LIST_ID,
                DIAGNOSIS_RECORD_ID,
                DIAGNOSIS_NOTE_ID
            ],
            "three reads and what it writes about its own work, nothing else of this worker's \
             surface"
        );
        assert!(
            !INVESTIGATION_ALLOW
                .iter()
                .any(|id| id.starts_with("shell::")),
            "an investigation reads code; it does not run it"
        );
    }

    #[test]
    fn every_registered_function_is_either_allowed_or_denied_to_an_agent() {
        // A function added later must not become silently reachable from
        // inside an investigation.
        for spec in catalog() {
            let id = spec.function_id;
            let allowed = INVESTIGATION_ALLOW.contains(&id);
            let denied = INVESTIGATION_DENY
                .iter()
                .any(|pattern| match pattern.strip_suffix('*') {
                    Some(prefix) => id.starts_with(prefix),
                    None => *pattern == id,
                });
            assert!(
                allowed || denied,
                "{id} is neither allowed nor denied to an investigation"
            );
        }
    }
}
