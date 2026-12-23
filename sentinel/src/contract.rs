//! Wire types.
//!
//! Requests tolerate the `_caller_worker_id` the engine injects while still
//! rejecting every other unknown field: a typo in an agent's payload is an
//! error the agent can read and fix, not a silently dropped argument.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatusRequestV1 {
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema.
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

/// Where an error event came from. Part of the fingerprint: the same text
/// seen as a span and as a log is two groups, because one has a trace to
/// investigate and the other does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ErrorSourceV1 {
    /// A span with status `error`.
    Trace,
    /// An OTel log record at ERROR.
    Log,
    /// Reserved for the adapters the spec designs but v1 does not implement.
    HarnessTurn,
    Report,
}

impl ErrorSourceV1 {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Log => "log",
            Self::HarnessTurn => "harness-turn",
            Self::Report => "report",
        }
    }
}

/// The lifecycle of a group. `resolved` and `ignored` are human decisions;
/// `regressed` is the one the ingest makes on its own, and the reason the
/// worker exists.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GroupStatusV1 {
    #[default]
    New,
    /// The first pass of an investigation is running.
    Investigating,
    Diagnosed,
    Resolved,
    /// A new occurrence after a resolve.
    Regressed,
    Ignored,
}

impl GroupStatusV1 {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Investigating => "investigating",
            Self::Diagnosed => "diagnosed",
            Self::Resolved => "resolved",
            Self::Regressed => "regressed",
            Self::Ignored => "ignored",
        }
    }

    /// Whether the group is one the open list shows.
    pub fn is_open(self) -> bool {
        matches!(
            self,
            Self::New | Self::Investigating | Self::Diagnosed | Self::Regressed
        )
    }
}

/// How long an ignore lasts. Every rule keeps counting occurrences; what
/// changes is when the group comes back to the open list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IgnoreRuleV1 {
    Forever,
    /// Reopens after this many further occurrences.
    Occurrences {
        count: u64,
    },
    /// Reopens when the worker version changes.
    VersionChange,
}

/// What the ignore rule is measured against, captured when it was set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IgnoreBaselineV1 {
    pub occurrence_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_version: Option<String>,
}

/// Why a group changed, as `sentinel::on-group-changed` tells its observers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GroupChangeReasonV1 {
    Regression,
    IgnoreExpired,
    Resolved,
    Ignored,
    Diagnosed,
    Reopened,
    Investigating,
    /// A person took their last decision back.
    Undone,
}

/// What kind of failure a group is, as triage reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TriageKindV1 {
    /// A bug the reporting worker's maintainer has to fix in code.
    Defect,
    /// The worker rejected bad input and said so: working as designed.
    CallerError,
    /// A dependency starting, restarting or timing out; it went away.
    Transient,
    /// Local setup: credentials, tokens, files, versions, a missing worker.
    Environment,
    /// Tests, probes and deliberately fake identifiers.
    TestTraffic,
}

impl TriageKindV1 {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Defect => "defect",
            Self::CallerError => "caller_error",
            Self::Transient => "transient",
            Self::Environment => "environment",
            Self::TestTraffic => "test_traffic",
        }
    }
}

/// Which side of triage the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RelevanceV1 {
    /// What needs a person: defects, persistent caller errors and
    /// environment problems, regressions, and anything not triaged yet.
    Relevant,
    /// Everything else.
    Noise,
}

/// Who decided a triage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TriageSourceV1 {
    /// A deterministic check: a missing function that is registered by the
    /// time the group is looked at.
    Rule,
    /// `judge::evaluate`.
    Judge,
}

/// A hint for ordering and filtering the list. It never moves a group:
/// resolving and ignoring stay human decisions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupTriageV1 {
    pub kind: TriageKindV1,
    /// Between 0 and 1, as the judge reports it; 1 for a rule.
    pub confidence: f64,
    pub source: TriageSourceV1,
    /// The judge model that answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub at_ms: i64,
}

/// A group as the list shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupSummaryV1 {
    pub id: String,
    pub fingerprint: String,
    pub source: ErrorSourceV1,
    pub namespace: String,
    /// The worker that owns the failing function.
    pub service_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exception_type: Option<String>,
    pub title: String,
    pub status: GroupStatusV1,
    pub occurrence_count: u64,
    /// Distinct sessions this failure touched. Counted from its own table, so
    /// it stays true after occurrence rows are pruned.
    pub sessions_affected: u64,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_version: Option<String>,
    /// Occurrences per hour for the last day, oldest first.
    pub sparkline: Vec<u64>,
    pub has_diagnosis: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignore_rule: Option<IgnoreRuleV1>,
    /// What the rule counts from: how many occurrences there were, and which
    /// version ran, when it was set. `occurrence_count` less the one here is
    /// how many came since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignore_baseline: Option<IgnoreBaselineV1>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regressed_at_ms: Option<i64>,
    /// When the group was last resolved and on which version — what a
    /// regression is measured against, so the page can say what came back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_version: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resolve_until_version_change: bool,
    /// Absent until the group has been triaged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub triage: Option<GroupTriageV1>,
    /// Whether the default list shows it; see [`RelevanceV1::Relevant`].
    pub relevant: bool,
    /// Where its fix is, once somebody linked one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<GroupLinkV1>,
    /// The diagnosis in force, in short: only when the request asked for it
    /// with `with_diagnosis`. The whole of it is in `sentinel::groups::get`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnosis: Option<DiagnosisBriefV1>,
}

/// The fix of a group: a pull request, an issue, a page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupLinkV1 {
    pub url: String,
    pub title: String,
    /// When it was linked.
    pub at_ms: i64,
}

/// What a list needs of a diagnosis: whether there is a cause, how sure the
/// agent was, and whether something can be done about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiagnosisBriefV1 {
    pub id: String,
    pub investigation_id: String,
    pub created_ms: i64,
    /// Cut at 400 characters.
    pub summary: String,
    pub category: DiagnosisCategoryV1,
    pub confidence: ConfidenceV1,
    /// Whether the agent proposed a fix.
    pub has_fix: bool,
    /// Groups the agent believes share this cause.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related_groups: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupsListRequestV1 {
    /// Defaults to the open states.
    #[serde(default)]
    pub status: Option<Vec<GroupStatusV1>>,
    #[serde(default)]
    pub service_name: Option<String>,
    /// Only groups seen since this moment.
    #[serde(default)]
    pub since_ms: Option<i64>,
    /// Matches the title, the message sample, the function id and the worker.
    #[serde(default)]
    pub search: Option<String>,
    /// Absent lists both sides.
    #[serde(default)]
    pub relevance: Option<RelevanceV1>,
    /// Also return each group's diagnosis in short.
    #[serde(default)]
    pub with_diagnosis: bool,
    #[serde(default)]
    pub offset: Option<u32>,
    #[serde(default)]
    pub limit: Option<u32>,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupsListResponseV1 {
    pub groups: Vec<GroupSummaryV1>,
    pub total: u64,
    /// Both sides under the same filters, whatever `relevance` asked for.
    pub relevant_total: u64,
    pub noise_total: u64,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupGetRequestV1 {
    pub group_id: String,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

impl GroupGetRequestV1 {
    pub fn new(group_id: impl Into<String>) -> Self {
        Self {
            group_id: group_id.into(),
            _caller_worker_id: None,
        }
    }
}

/// The groups to choose from, for a widget's settings.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupOptionsRequestV1 {
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupOptionsResponseV1 {
    /// `any` first, then the open and silenced groups, the latest first.
    pub options: Vec<GroupOptionV1>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupOptionV1 {
    /// A group's id, or `any`: whichever needs a person first.
    pub value: String,
    pub label: String,
    /// The worker it is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// When errors came, for one group, some of them or all.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ActivityRequestV1 {
    /// At most 200. Absent is every group with errors in the range.
    #[serde(default)]
    #[schemars(length(max = 200))]
    pub group_ids: Option<Vec<String>>,
    /// Defaults to a day before `to_ms`. Hourly counts are kept for
    /// `retention.buckets_days`.
    #[serde(default)]
    pub from_ms: Option<i64>,
    /// Defaults to now.
    #[serde(default)]
    pub to_ms: Option<i64>,
    /// Also return the moment of each error still on record.
    #[serde(default)]
    pub times: bool,
    /// The IANA timezone `clock` is for. UTC when absent or unknown.
    #[serde(default)]
    pub viewer_timezone: Option<String>,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ActivityResponseV1 {
    /// The viewer's clock, for a reader with no timezone data of its own.
    pub clock: crate::zone::ClockV1,
    /// Where the answer begins, on an hour: every group is whole from here.
    pub from_ms: i64,
    pub to_ms: i64,
    /// `from_ms` is later than asked: older counts are gone, or the range
    /// held more than one answer carries. Ask for fewer groups to go back
    /// further.
    pub cut: bool,
    /// Only the groups with errors in the range, the latest first.
    pub groups: Vec<GroupActivityV1>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupActivityV1 {
    pub group_id: String,
    /// Oldest first, without the hours that had none.
    pub hours: Vec<HourCountV1>,
    /// With `times`: the moment of each error on record, oldest first, epoch
    /// ms.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub times: Vec<i64>,
    /// `times` has fewer than `hours` counted: older errors keep their count
    /// and not their moment.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub times_cut: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HourCountV1 {
    /// The start of the hour, in UTC.
    pub at_ms: i64,
    pub count: u64,
}

/// One recorded instance of a group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OccurrenceSummaryV1 {
    pub id: String,
    pub at_ms: i64,
    pub source: ErrorSourceV1,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_version: Option<String>,
    pub message: String,
    /// The message is longer: it was cut at `message_max_chars`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub message_cut: bool,
    /// Whether the frozen bundle is still kept for this one.
    pub has_evidence: bool,
    /// Whether the trace was re-read after the ancestors closed.
    pub settled: bool,
    /// The owner could not be pinned to one namespace.
    pub namespace_ambiguous: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupGetResponseV1 {
    pub group: GroupSummaryV1,
    /// The message exactly as it was captured, after redaction.
    pub message_sample: String,
    /// The group that counts the failures of this one from now on. The two read
    /// the same since a secret went from what was stored of this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_as: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_occurrence: Option<OccurrenceSummaryV1>,
    /// The diagnosis in force, when an investigation recorded one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnosis: Option<DiagnosisRecordV1>,
    /// The first pass running right now, if one is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_investigation: Option<InvestigationSummaryV1>,
    /// The most recent investigation of any state — what "Continue in chat"
    /// reopens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_investigation: Option<InvestigationSummaryV1>,
    /// Whether the trace behind the latest occurrence is still in the
    /// engine's ring. False means the frozen snapshot is all there is.
    pub trace_available: bool,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OccurrencesListRequestV1 {
    pub group_id: String,
    #[serde(default)]
    pub offset: Option<u32>,
    #[serde(default)]
    pub limit: Option<u32>,
    /// Cut each message at this many characters. Left out, each comes whole:
    /// up to 64 KiB of them, 200 times.
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub message_max_chars: Option<u32>,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OccurrencesListResponseV1 {
    pub occurrences: Vec<OccurrenceSummaryV1>,
    pub total: u64,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceGetRequestV1 {
    pub occurrence_id: String,
    /// Answer with what the error said too, whole.
    #[serde(default)]
    pub with_message: bool,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceGetResponseV1 {
    /// Absent when retention has pruned it: the row stays, the bundle goes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<crate::evidence::EvidenceBundleV1>,
    pub pruned: bool,
    /// What the error said, whole; only when `with_message` asked for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResolveRequestV1 {
    pub group_id: String,
    /// Occurrences on the version that was resolved keep counting without
    /// reopening the group — the fix is not deployed here yet. Refused
    /// (`invalid_request`) for a group without a `last_version`.
    #[serde(default)]
    pub until_version_change: bool,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IgnoreRequestV1 {
    pub group_id: String,
    pub rule: IgnoreRuleV1,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupActionRequestV1 {
    pub group_id: String,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

impl GroupActionRequestV1 {
    pub fn new(group_id: impl Into<String>) -> Self {
        Self {
            group_id: group_id.into(),
            _caller_worker_id: None,
        }
    }
}

/// Puts a link to its fix on a group, in place of the one it had. Without
/// `url` it takes the link off.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupLinkRequestV1 {
    pub group_id: String,
    /// An http or https address, at most 2000 bytes.
    #[serde(default)]
    #[schemars(length(max = 2000))]
    pub url: Option<String>,
    /// What to call it, at most 200 characters. The address when absent.
    #[serde(default)]
    #[schemars(length(max = 200))]
    pub title: Option<String>,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupLinkResponseV1 {
    pub group_id: String,
    /// The link the group has now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<GroupLinkV1>,
}

/// The state a group was left in, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupStateResponseV1 {
    pub group_id: String,
    pub status: GroupStatusV1,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<GroupChangeReasonV1>,
}

/// `sentinel::on-group-changed`: the event siblings and the console observe.
/// Unknown fields are ignored on input, so a call routed through the engine
/// (which stamps `_caller_worker_id`) still parses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GroupChangedEventV1 {
    pub op: GroupChangedOpV1,
    pub group_id: String,
    pub status: GroupStatusV1,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_status: Option<GroupStatusV1>,
    pub occurrence_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<GroupChangeReasonV1>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GroupChangedOpV1 {
    Created,
    /// A new occurrence on a group that is otherwise unchanged. Coalesced.
    Occurrence,
    Status,
}

/// State of the engine's in-memory telemetry stores, as the worker last
/// observed them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TraceStoreStateV1 {
    /// Spans are being served.
    Memory,
    /// `engine::traces::*` reports its memory exporter is off: the worker
    /// runs on logs alone and the console shows the same empty state the
    /// traces page does.
    Disabled,
    /// Not observed yet.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EngineStatusV1 {
    pub trace_store: TraceStoreStateV1,
    pub logs: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourcesStatusV1 {
    pub trace: bool,
    pub log: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IngestStatusV1 {
    /// Jobs handed to the durable queue and not yet completed: errors that
    /// were seen and are not on record yet. The queue's own count, once a
    /// minute, and what was handed over and done since.
    pub queued: u64,
    /// What waits in this worker before the queue: traces still to be read,
    /// and jobs the queue did not take, which are handed over again.
    #[serde(default)]
    pub tick_backlog: u64,
    pub processed_total: u64,
    pub deduped: u64,
    /// Traces whose root is this worker — the cut that stops the monitor from
    /// monitoring itself.
    pub dropped_own_trace: u64,
    /// Traces tagged with an investigation session.
    pub dropped_investigation: u64,
    pub dropped_ignored_service: u64,
    /// Ticks for the ingest's own traces, filtered before the queue.
    pub phantom_ticks_dropped: u64,
    /// ERROR logs currently waiting for the error span of their trace.
    pub logs_pending_join: u64,
    /// Logs promoted without resolving their trace: a bounded, visible gap.
    pub logs_unattributed: u64,
    /// Values rewritten as `[redacted:<kind>]` on capture, all sources.
    pub redactions: u64,
    /// Traces that had already left the engine's ring when the tick read them
    /// or the job ran, whether or not they held an error.
    pub lost_before_capture: u64,
    /// Tick trace ids dropped, oldest first, because the engine stayed too
    /// slow to read them and the backlog reached its cap. A number that climbs
    /// means the engine's trace store, not its ring, is the bottleneck.
    pub tick_backlog_dropped: u64,
    /// Deliveries refused because the durable dependencies were not claimed
    /// yet. They are redelivered, not lost.
    pub dropped_not_ready: u64,
    /// Jobs that exhausted their retries since this run began.
    pub dropped_failed: u64,
    /// Jobs given up, oldest first, because the queue stayed away for longer
    /// than this worker can hold them. A job is a trace, whatever its errors,
    /// or an error log: at least this many errors, then.
    #[serde(default)]
    pub dropped_unqueued: u64,
    /// Errors of a trace too big to read whole that were left out: of one
    /// trace at most 200 are read.
    #[serde(default)]
    pub cut_from_traces: u64,
    /// Everything this run knows it lost: `lost_before_capture`,
    /// `tick_backlog_dropped`, `dropped_failed`, `dropped_unqueued` and
    /// `cut_from_traces`. At zero, every error since `reading_since_ms` is on
    /// record or still waiting (`queued`, `tick_backlog`).
    #[serde(default)]
    pub lost_total: u64,
    /// When this run lost the first of them, epoch ms, and the last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lost_since_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lost_last_ms: Option<i64>,
    /// Set while the queue does not answer, epoch ms: nothing seen since then
    /// is on record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_down_since_ms: Option<i64>,
    /// Errors recorded without their trace, because the day's evidence had
    /// taken the room it may (`retention.evidence_mb_per_day`).
    #[serde(default)]
    pub evidence_left_out: u64,
    /// Since when this run watches every source that is on, epoch ms. Absent
    /// while it watches none. What failed before it was not read: only from
    /// here on does no error mean that there was none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading_since_ms: Option<i64>,
    /// Since when, epoch ms, the workers are heard that this run took off
    /// `ignore_services`. What one of them did before it was not recorded.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub heard_since_ms: BTreeMap<String, i64>,
    /// Set while the ingest breaker is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_until: Option<i64>,
}

/// The pass over what is already stored, after each start and once a day: what
/// an older version let in goes through the redactor again.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StoredPassV1 {
    /// Rows gone through by the pass that is running, or by the last one.
    pub rows_read: u64,
    /// Rows that lost something since this worker started.
    pub rows_rewritten: u64,
    /// Groups that read the same as another since then, which counts their
    /// failures now. `sentinel::groups::get` says which one, as `same_as`.
    #[serde(default)]
    pub groups_same_as_another: u64,
    /// New failures wait in the queue until the groups are through, for ten
    /// minutes at most after a start.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failures_wait: bool,
    /// When a pass last ended well. Absent: none has since this worker started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_ms: Option<i64>,
    /// Why the last try ended before the end. It is tried again by itself,
    /// within minutes, and this goes once one ends well.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupCountsV1 {
    pub open: u64,
    pub regressed: u64,
    pub ignored: u64,
    pub resolved: u64,
    /// The newest occurrence across every group: when ingest last recorded
    /// something.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvestigationCountsV1 {
    /// First passes running right now.
    pub running: u64,
    /// Investigation sessions that are still open for conversation.
    pub open_sessions: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RepositoryStatusV1 {
    pub id: String,
    pub path: String,
    /// Whether the checkout is on this machine right now. False disables code
    /// access for its workers; grouping and evidence are unaffected.
    pub exists: bool,
    pub workers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatusResponseV1 {
    /// True once the configuration says so *and* the durable dependencies are
    /// claimed. False means nothing is being ingested.
    pub enabled: bool,
    pub engine: EngineStatusV1,
    pub sources: SourcesStatusV1,
    pub ingest: IngestStatusV1,
    #[serde(default)]
    pub stored: StoredPassV1,
    pub groups: GroupCountsV1,
    pub investigations: InvestigationCountsV1,
    pub repositories: Vec<RepositoryStatusV1>,
    /// Workers whose failures are never read, as configured.
    pub ignore_services: Vec<String>,
    /// Why the stored configuration was refused, when it was. The worker runs
    /// on shipped defaults and stays disabled until a valid value arrives, so
    /// a typo reads as a named field here instead of a silent idle worker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_error: Option<String>,
}

// ── investigation ────────────────────────────────────────────────────────

/// How an investigation was opened.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InvestigationModeV1 {
    /// A first pass runs automatically, then the conversation continues.
    #[default]
    Assisted,
    /// The session is created with the evidence and nothing runs until a
    /// person speaks.
    Chat,
}

impl InvestigationModeV1 {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Assisted => "assisted",
            Self::Chat => "chat",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InvestigationStatusV1 {
    /// The first pass is in flight.
    #[default]
    Running,
    /// The first pass ended.
    Completed,
    Failed,
    Cancelled,
    /// A chat-mode session: no first pass ever ran, the conversation is the
    /// investigation.
    Open,
}

impl InvestigationStatusV1 {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Open => "open",
        }
    }

    /// Parse a stored value, defaulting to `running` — the state a row is
    /// in before anything else was decided about it.
    pub fn parse(value: &str) -> Self {
        match value {
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            "open" => Self::Open,
            _ => Self::Running,
        }
    }

    /// Whether the harness still owes this investigation an answer.
    pub fn is_running(self) -> bool {
        matches!(self, Self::Running)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvestigationSummaryV1 {
    pub id: String,
    pub group_id: String,
    pub occurrence_id: String,
    /// The harness session. The console opens this beside the page.
    pub session_id: String,
    pub mode: InvestigationModeV1,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_pass_turn_id: Option<String>,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<String>,
    /// The commit the mapped checkout was on when the pass started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout_ref: Option<String>,
    /// Whether the agent had a checkout to read. False with `repository_id`
    /// set: the harness is too old to hold a session to one folder, and is to
    /// be updated. Absent on those from before this was asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reads_code: Option<bool>,
    /// The worker version the investigated occurrence ran on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub investigated_version: Option<String>,
    pub status: InvestigationStatusV1,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Observed after the fact, and informative only: this worker imposes no
    /// ceiling on an investigation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turns: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    pub created_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_ms: Option<i64>,
    /// It is running and stands still: approval-gate holds a call of its agent
    /// until somebody answers, in the conversation `session_id` names.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub awaits_person: bool,
}

// ── the diagnosis an agent records ───────────────────────────────────────
//
// Every struct below denies unknown fields on purpose. The harness does not
// validate an `agent_call` payload against the function's schema — it only
// checks the policy globs — so *this* is the validation: a model that invents
// a field gets a readable error back and corrects itself.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosisCategoryV1 {
    Bug,
    Configuration,
    Dependency,
    /// Real, but it went away on its own: a timeout, a restart, a race.
    Transient,
    /// The failure is the designed behaviour of the code.
    Expected,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConfidenceV1 {
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKindV1 {
    /// A place in the repository, as a path relative to its root.
    Code,
    Trace,
    Log,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RiskV1 {
    Low,
    Medium,
    High,
}

/// One thing the agent is pointing at, and why it matters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiagnosisEvidenceV1 {
    pub kind: EvidenceKindV1,
    /// Relative to the repository root, for `code`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// The span this points at, for `trace`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span_id: Option<String>,
    /// At most 400 characters of the thing itself.
    pub excerpt: String,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RootCauseV1 {
    pub description: String,
    pub evidence: Vec<DiagnosisEvidenceV1>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProposedFixV1 {
    pub description: String,
    pub files: Vec<String>,
    pub risk: RiskV1,
    pub steps: Vec<String>,
}

/// What an investigation concluded. Written by the agent, never by this
/// worker, and kept verbatim: a later version supersedes it without erasing
/// it, so the same failure diagnosed twice can be compared.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiagnosisV1 {
    /// One to three sentences, written for a person.
    pub summary: String,
    pub category: DiagnosisCategoryV1,
    pub confidence: ConfidenceV1,
    pub root_cause: RootCauseV1,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_fix: Option<ProposedFixV1>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reproduction: Option<String>,
    /// What would have raised the confidence. An honest `low` with this
    /// filled in is a better answer than a guess.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_evidence: Vec<String>,
    /// Drift between the checkout that was read and the version that failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_note: Option<String>,
    /// Groups the agent believes share this cause. A suggestion the console
    /// shows; nothing is merged on the strength of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related_groups: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosisSourceV1 {
    /// Recorded while the automatic first pass was running.
    FirstPass,
    /// Recorded later, in the conversation.
    Conversation,
}

impl DiagnosisSourceV1 {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FirstPass => "first_pass",
            Self::Conversation => "conversation",
        }
    }
}

/// A recorded diagnosis with its provenance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiagnosisRecordV1 {
    pub id: String,
    pub investigation_id: String,
    pub group_id: String,
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    pub source: DiagnosisSourceV1,
    pub model: String,
    pub created_ms: i64,
    /// False when the stored payload no longer parses as a `DiagnosisV1` —
    /// the raw text is kept so nothing is lost silently.
    pub valid: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnosis: Option<DiagnosisV1>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_result: Option<String>,
}
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvestigateManyRequestV1 {
    #[schemars(length(min = 2, max = 5))]
    pub group_ids: Vec<String>,
    pub profile_id: String,
    #[serde(default)]
    #[schemars(length(max = 2000))]
    pub hypothesis: Option<String>,
    #[schemars(length(min = 1, max = 128))]
    pub request_id: String,
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvestigateManyResponseV1 {
    pub investigation_id: String,
    pub session_id: String,
    pub group_ids: Vec<String>,
    pub profile_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_pass_turn_id: Option<String>,
    pub existing: bool,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvestigateRequestV1 {
    pub group_id: String,
    /// Defaults to `assisted`.
    #[serde(default)]
    pub mode: Option<InvestigationModeV1>,
    /// Catalog id, or a raw model id alongside `provider`. Falls back to the
    /// configured one.
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    /// Defaults to the most recent occurrence that still has evidence.
    #[serde(default)]
    pub occurrence_id: Option<String>,
    /// Something the person asking already knows or suspects, at most 2000
    /// bytes. The agent reads it as unverified. Ignored when `existing`.
    #[serde(default)]
    #[schemars(length(max = 2000))]
    pub hypothesis: Option<String>,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvestigateResponseV1 {
    pub investigation_id: String,
    /// What the console opens beside the page.
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_pass_turn_id: Option<String>,
    /// A first pass was already running: this is that one, not a second.
    pub existing: bool,
}

/// The agent's one write. There is no `investigation_id` and no `session_id`
/// here on purpose: identity comes from the invocation's baggage, which the
/// agent does not control, so no payload can point a diagnosis at somebody
/// else's investigation.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiagnosisRecordRequestV1 {
    pub group_id: String,
    pub diagnosis: DiagnosisV1,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiagnosisRecordResponseV1 {
    pub diagnosis_id: String,
    /// 1 on this investigation's first recording, and up from there.
    pub version: u64,
    /// Where the group was left. A resolved, ignored or regressed group keeps
    /// its state and takes the diagnosis anyway.
    pub group_status: GroupStatusV1,
}

/// One recorded move of a group, for the History tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupTransitionV1 {
    pub id: String,
    /// Absent on the row that records the group's own beginning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_status: Option<GroupStatusV1>,
    pub to_status: GroupStatusV1,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<GroupChangeReasonV1>,
    /// A role rather than a person: `ingest`, `agent`, `investigation` or
    /// `console`. The console hands this worker no user identity, and a
    /// worker uuid here would read as one. `agent` is who recorded a
    /// diagnosis, and who asked for a decision.
    pub actor: String,
    /// The chat of the agent that asked for this decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_in: Option<String>,
    /// A person approved that very call of the agent's. Without it they had
    /// said they need not be asked, or it was not theirs to approve.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub approved_by_person: bool,
    pub at_ms: i64,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupHistoryRequestV1 {
    pub group_id: String,
    #[serde(default)]
    pub offset: Option<u32>,
    #[serde(default)]
    pub limit: Option<u32>,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupHistoryResponseV1 {
    /// Newest first.
    pub transitions: Vec<GroupTransitionV1>,
    pub total: u64,
}

/// Every diagnosis recorded against one group, across investigations.
///
/// Separate from `groups::get`, which carries only the one in force: the
/// history is what the Diagnosis tab opens, and most readers never ask for
/// it.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiagnosesListRequestV1 {
    pub group_id: String,
    #[serde(default)]
    pub offset: Option<u32>,
    #[serde(default)]
    pub limit: Option<u32>,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiagnosesListResponseV1 {
    /// Newest first: the head is the one in force.
    pub diagnoses: Vec<DiagnosisRecordV1>,
    pub total: u64,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvestigationGetRequestV1 {
    pub investigation_id: String,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvestigationGetResponseV1 {
    pub investigation: InvestigationSummaryV1,
    /// Newest first.
    pub diagnoses: Vec<DiagnosisRecordV1>,
    /// What the agent noted while it worked, oldest first. Its own words, and
    /// nothing anybody checked.
    pub notes: Vec<InvestigationNoteV1>,
}

/// One line an investigating agent left for whoever is waiting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvestigationNoteV1 {
    pub at_ms: i64,
    pub text: String,
}

/// Like the diagnosis, it names no investigation: that comes from the
/// invocation's baggage.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiagnosisNoteRequestV1 {
    /// One short sentence, at most 300 characters.
    #[schemars(length(min = 1, max = 300))]
    pub text: String,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiagnosisNoteResponseV1 {
    /// How many more notes this investigation takes.
    pub left: u32,
}

/// The models a person can start an investigation with.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvestigationModelsRequestV1 {
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvestigationModelsResponseV1 {
    /// The one the latest investigation ran on first, then by name.
    pub models: Vec<InvestigationModelV1>,
}

/// `model` and `provider` are what `sentinel::investigate` takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvestigationModelV1 {
    pub model: String,
    pub provider: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvestigationsListRequestV1 {
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub status: Option<Vec<InvestigationStatusV1>>,
    #[serde(default)]
    pub offset: Option<u32>,
    #[serde(default)]
    pub limit: Option<u32>,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvestigationsListResponseV1 {
    pub investigations: Vec<InvestigationSummaryV1>,
    pub total: u64,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvestigationCancelRequestV1 {
    pub investigation_id: String,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

/// `sentinel::on-investigation-changed`: what an investigation changed to,
/// for the console and for siblings. Unknown fields are ignored on input, as
/// for `sentinel::on-group-changed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InvestigationChangedEventV1 {
    pub op: InvestigationChangedOpV1,
    pub investigation_id: String,
    pub group_id: String,
    pub session_id: String,
    pub status: InvestigationStatusV1,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InvestigationChangedOpV1 {
    Created,
    /// A diagnosis was recorded in it.
    Recorded,
    Finished,
    /// The agent left a note.
    Noted,
}

/// The harness doorbell. Only a wake-up: the truth is re-read from
/// `harness::status`, never taken from this payload.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct TurnCompletedEventV1 {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub turn_id: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub terminal: Option<bool>,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DoorbellResponseV1 {
    /// Whether this doorbell named an investigation of this worker's.
    pub handled: bool,
}

// ── the redacted windows onto the live engine ────────────────────────────

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TraceGetRequestV1 {
    pub trace_id: String,
    /// Also return the flat span list, for a trace whose shape matters more
    /// than its tree.
    #[serde(default)]
    pub include_spans: bool,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TraceGetResponseV1 {
    /// Null when the trace has already left the engine's ring: the frozen
    /// evidence is then all there is.
    pub trace: Option<serde_json::Value>,
    /// Values rewritten before the response left this worker.
    pub redactions: u64,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LogsListRequestV1 {
    #[serde(default)]
    pub trace_id: Option<String>,
    #[serde(default)]
    pub service_name: Option<String>,
    /// `error`, `warn`, `info`, … Matched by the engine.
    #[serde(default)]
    pub level: Option<String>,
    #[serde(default)]
    pub since_ms: Option<i64>,
    #[serde(default)]
    pub limit: Option<u32>,
    /// Injected by the iii engine. Accepted on the wire, absent from the
    /// published schema, and never part of a request's meaning.
    #[serde(default)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LogsListResponseV1 {
    pub logs: Vec<serde_json::Value>,
    pub redactions: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_accepts_engine_metadata_but_not_a_typo() {
        serde_json::from_value::<StatusRequestV1>(serde_json::json!({
            "_caller_worker_id": "console"
        }))
        .expect("engine metadata is accepted");

        serde_json::from_value::<StatusRequestV1>(serde_json::json!({ "verbose": true }))
            .expect_err("an unknown field is rejected");
    }

    #[test]
    fn the_caller_id_stays_out_of_the_published_schema() {
        let schema = serde_json::to_value(schemars::schema_for!(StatusRequestV1))
            .expect("schema serializes");
        assert!(
            !schema.to_string().contains("_caller_worker_id"),
            "engine metadata must not be advertised as a request field: {schema}"
        );
        assert_eq!(schema["type"], "object");
    }
}
