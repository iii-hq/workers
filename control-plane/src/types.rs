//! Requests and responses of the `control-plane::*` functions (ARCHITECTURE
//! §4.2). The schemas the engine shows come from these types. Shapes that a
//! later phase fills in (previews, commands, explain, the shared view) are
//! carried as JSON values until their phase defines them.

use schemars::JsonSchema;
use schemars::r#gen::SchemaGenerator;
use schemars::schema::{InstanceType, Schema, SchemaObject};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::PolicyConfig;

/// Whether the worker finished its start (§4.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Starting,
    Reconciling,
    Ready,
}

// --- inventory -------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActivityStateFilter {
    Active,
    Terminal,
    All,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ActivityFilter {
    pub project_id: Option<String>,
    pub kinds: Option<Vec<String>>,
    pub provider: Option<String>,
    pub owner_type: Option<String>,
    pub root_id: Option<String>,
    pub management: Option<String>,
    /// Default `active`; with `text`, `all`, what runs first.
    pub state: Option<ActivityStateFilter>,
    /// Part of the name.
    pub text: Option<String>,
    /// What started it, as its origin says: the activity id of a schedule
    /// finds the runs of that schedule.
    pub started_from_ref: Option<String>,
    /// What the caller may read; set by the control plane, never by the caller.
    #[serde(skip)]
    #[schemars(skip)]
    pub scope: Option<crate::authority::Scope>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ListOrder {
    #[default]
    Recent,
    Started,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListActivitiesRequest {
    #[serde(default)]
    pub filter: ActivityFilter,
    #[serde(default)]
    pub order: ListOrder,
    pub cursor: Option<String>,
    /// Up to 500.
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ActivitySummary {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub name: String,
    pub provider: String,
    pub project_id: Option<String>,
    pub parent_id: Option<String>,
    pub root_id: Option<String>,
    /// `{type, id}`.
    pub owner: Option<Value>,
    pub management: String,
    pub desired_state: String,
    pub observed_state: String,
    pub health: String,
    pub reason: Option<String>,
    pub capabilities: Vec<String>,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub cpu_percent: Option<f64>,
    pub rss_bytes: Option<u64>,
    pub ports: Option<Vec<u16>>,
    pub attention_count: u32,
    /// `true` on an activity created from an order of iii cloud (§7.11); absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_cloud: Option<bool>,
    pub cp_rev: i64,
    /// Active activities that use this one (through a port it listens on).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_by_count: Option<u32>,
    /// The ports it uses that another activity listens on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uses_ports: Option<Vec<u16>>,
    /// Whether the parent it was started by has ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_ended: Option<bool>,
    /// When a schedule runs next (ms), as its provider declares.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_run_at: Option<i64>,
    /// When its provider last said it exists (ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<i64>,
    /// Its place in the queue while it waits for a slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_position: Option<u32>,
    /// Where its root came from (`console`, `chat`, `slack`, ...): the type only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_from: Option<String>,
    /// The scope of a conversation: `company`, `project`, `activity` or `shared`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_scope: Option<String>,
    /// What runs outside iii (a port nobody owns, a heavy process, a container,
    /// an agent outside tmux) carries its attributes in the list, where the
    /// Console groups and names it (D-48): its compose project, its state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attributes: Option<Value>,
    /// The chat that made a schedule; absent on one a person or a worker made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<ScheduleChat>,
    /// What a command asked of it and it did not do, while that holds. A `degraded` without it is what its
    /// provider says: it stopped answering.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub did_not: Option<DidNot>,
    /// `true` when its source says it ended with the work undone: a ticket given back as `unfinished`, and the
    /// agents that had it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unfinished: Option<bool>,
    /// The last sentence of an agent that ended, read from its provider and never kept on disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
}

/// A command that was sent and not carried out: until the person dismisses its item, or the activity ends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DidNot {
    /// What was asked: `stop`, `close`, `restart`, `pause`... `settle` when it is not known any more.
    pub action: String,
    /// Since when (ms).
    pub since: i64,
    /// The item that says it in Needs you.
    pub item_id: String,
}

impl DidNot {
    /// Its two entries of the history have this `detail`.
    pub fn detail(&self) -> String {
        format!("did_not_{}", self.action)
    }
}

/// The chat a schedule belongs to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScheduleChat {
    /// The activity of its session; `null` when it is no longer here.
    pub activity_id: Option<String>,
    pub session_id: String,
    /// What that session is called.
    pub name: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListActivitiesResponse {
    pub activities: Vec<ActivitySummary>,
    pub cursor: Option<String>,
    pub cp_rev: i64,
    pub status: RunState,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ActivityIdRequest {
    pub activity_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetActivityRequest {
    /// The activity's id, or the session of a conversation.
    pub activity_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GraphRequest {
    pub activity_id: Option<String>,
    pub root_id: Option<String>,
    pub project_id: Option<String>,
    /// 1 to 16.
    pub depth: Option<u8>,
    pub relations: Option<Vec<String>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct GraphResponse {
    pub nodes: Vec<ActivitySummary>,
    pub edges: Vec<Relation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Relation {
    pub source_id: String,
    pub target_id: String,
    /// `spawned_by`, `owned_by`, `depends_on`, `uses`, `blocks`, `serves`, `replaces`.
    pub relation: String,
    /// `provider`, `derived` or `declared`.
    pub origin: String,
    pub created_at: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HistoryRequest {
    pub activity_id: Option<String>,
    pub project_id: Option<String>,
    pub types: Option<Vec<String>>,
    pub cursor: Option<String>,
    pub limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct HistoryResponse {
    pub entries: Vec<Value>,
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RelationRequest {
    pub source_id: String,
    pub target_id: String,
    /// `uses` or `depends_on`.
    pub relation: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RelationResponse {
    pub relation: Relation,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RemovedResponse {
    pub removed: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Empty {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectsResponse {
    pub projects: Vec<Value>,
}

// --- control ---------------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PreviewRequest {
    pub action: String,
    /// `{activity_id}`, `{project_id}`, `{root_id}` or `{selector}`.
    pub target: Value,
    pub include_shared: Option<bool>,
    pub args: Option<Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExecuteRequest {
    pub preview_id: String,
    /// Absent, the preview's own id: a preview runs once.
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommandIdRequest {
    pub command_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommandsListRequest {
    /// `local`, `agent` or `cloud`.
    pub origin: Option<String>,
    pub cursor: Option<String>,
    pub limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CommandsListResponse {
    pub commands: Vec<Value>,
    pub cursor: Option<String>,
}

// --- resources -------------------------------------------------------------

pub use crate::resources::ResourceCapabilities;

#[derive(Debug, Serialize, JsonSchema)]
pub struct ResourcesSummary {
    pub machine: Option<Value>,
    pub by_project: Vec<Value>,
    pub top: Vec<ActivitySummary>,
    /// What is heavy now, in iii or outside it, heaviest first.
    pub heavy: Vec<Heavy>,
    pub ports: Vec<Value>,
    pub cost_today: Option<Value>,
    pub capabilities: ResourceCapabilities,
    /// `present` or `missing`.
    pub system_worker: String,
}

/// A work that takes much of the machine: a tree counts as one, at its root.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Heavy {
    pub activity_id: String,
    pub name: String,
    pub kind: String,
    pub project_id: Option<String>,
    /// `cpu` or `memory`: what passed its limit.
    pub why: String,
    /// Percent of one core.
    pub cpu_percent: f64,
    pub rss_bytes: u64,
    /// Who started it, for a program outside iii, when the machine says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    pub capabilities: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UsageRequest {
    pub activity_id: Option<String>,
    pub project_id: Option<String>,
    /// `30m`, `24h` or `7d`.
    pub window: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct UsageResponse {
    pub series: Vec<Value>,
    pub resolution: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReservationsResponse {
    pub leases: Vec<Value>,
}

/// The admission wire format (contract C9).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct AdmissionActivityInput {
    pub provider: String,
    pub kind: String,
    pub external_id: String,
    pub command_name: Option<String>,
    pub subcommand: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ResourceRequest {
    pub activity: AdmissionActivityInput,
    pub context: Option<Value>,
    pub priority: Option<String>,
    pub amount: Option<Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ResourceDecision {
    /// `granted`, `queued`, `denied` or `requires_approval`.
    pub decision: String,
    pub lease_id: Option<String>,
    pub position: Option<u32>,
    pub reason: Option<String>,
    pub attention_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReleaseRequest {
    pub lease_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReleaseResponse {
    pub released: bool,
}

// --- attention -------------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AttentionListRequest {
    /// `open` (default), `resolved` or `all`.
    pub state: Option<String>,
    pub project_id: Option<String>,
    pub cursor: Option<String>,
    pub limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AttentionListResponse {
    /// Each says in `waits` whether it waits for the person, or is only something stuck.
    pub items: Vec<Value>,
    /// The open ones that wait for the person: `waiting_on_you` of the summary.
    pub open_count: u32,
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AttentionGetRequest {
    pub item_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AttentionRespondRequest {
    pub item_id: String,
    pub action_id: String,
    pub input: Option<Value>,
}

/// `attention::put_live`: the fix that waits, by the words of the person in its own chat.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct AttentionPutLiveRequest {
    pub handoff_id: String,
    /// The commit that was ready when they wrote: no other goes.
    pub commit: String,
}

// --- providers, policies, status --------------------------------------------

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ProviderRow {
    pub provider: String,
    pub namespace: String,
    pub version: String,
    pub worker_id: Option<String>,
    pub instance_id: Option<String>,
    /// `connected`, `disconnected` or `invalid`.
    pub status: String,
    pub kinds: Vec<Value>,
    pub last_event_at: Option<i64>,
    pub last_snapshot_at: Option<i64>,
    pub error: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProvidersResponse {
    pub providers: Vec<ProviderRow>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProviderSnapshotRequest {
    pub provider: String,
    pub namespace: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AppliedResponse {
    pub applied: u32,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PoliciesResponse {
    pub effective: PolicyConfig,
    pub enforceable: ResourceCapabilities,
    pub warnings: Vec<String>,
    /// Rules that wait for a limit to be set; not a problem.
    pub inactive: Vec<Inactive>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Inactive {
    pub when: String,
    pub action: String,
    pub kind: String,
    pub reason: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StatusResponse {
    pub state: RunState,
    pub machine_id: String,
    pub providers: u32,
    pub activities_active: u32,
    pub last_reconcile_at: Option<i64>,
    pub last_reconcile_ms: Option<u64>,
    pub schema_version: u32,
}

// --- federation ------------------------------------------------------------

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct CloudLink {
    /// What the `iii-cloud` worker says (`signed_out`, `off`, `linking`, `linked`,
    /// `offline`, `removed`, `error`), or `worker_missing` when it is not installed.
    pub state: String,
    /// iii cloud's address, as the `iii-cloud` worker is configured: the
    /// Console's "Open in iii cloud" links start here.
    pub url: Option<String>,
    pub machine_id: Option<String>,
    pub last_push_at: Option<String>,
    pub error: Option<String>,
    /// What waits for the connection: `machine_removal`, `history_deletion`.
    pub pending: Vec<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AcceptWork {
    pub enabled: bool,
    /// Every kind, instead of a list the person chose.
    pub all: bool,
    /// The kinds iii cloud may send, whether or not what starts them is connected.
    pub kinds: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FederationResponse {
    pub sharing: bool,
    pub machine_id: String,
    pub machine_name: String,
    pub public_key: Option<String>,
    pub projects: Vec<SharingProject>,
    /// `off`, `respond` or `respond_and_control`.
    pub remote_commands: String,
    pub accept_work: AcceptWork,
    /// The chat from iii cloud is on.
    pub chat: bool,
    pub fleet_budgets: bool,
    pub history_sync: bool,
    /// While sharing: when it was last turned on (ms since the epoch).
    pub sharing_since: Option<i64>,
    pub fleet_allowance: Option<Value>,
    /// The browsers that may read the chat through iii cloud (never their public keys).
    pub chat_keys: Vec<ChatKeyRow>,
    pub link: CloudLink,
}

/// A browser's key for the chat through iii cloud, as Sharing lists it.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ChatKeyRow {
    pub id: String,
    pub label: Option<String>,
    pub created_at: Option<i64>,
    /// When the person blocked it on this machine.
    pub blocked_at: Option<i64>,
    /// First 8 bytes of SHA-256 over the raw public key, hex, in four groups of four.
    pub fingerprint: String,
}

/// Blocks (or allows again) one browser's key on this machine.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChatKeyChange {
    pub id: String,
    pub blocked: bool,
}

/// A project of the harness, and whether it is shown to iii cloud.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SharingProject {
    pub id: String,
    pub name: String,
    pub shared: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AcceptWorkChange {
    pub enabled: Option<bool>,
    /// `true`: every kind, connected or not; `kinds` is not read.
    pub all: Option<bool>,
    /// These kinds only. One that was not allowed yet needs a connected provider that starts it.
    pub kinds: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FederationSetRequest {
    pub sharing: Option<bool>,
    pub machine_name: Option<String>,
    pub projects: Option<std::collections::BTreeMap<String, bool>>,
    pub remote_commands: Option<String>,
    pub accept_work: Option<AcceptWorkChange>,
    pub fleet_budgets: Option<bool>,
    pub history_sync: Option<bool>,
    /// The chat from iii cloud, on or off by itself.
    pub chat: Option<bool>,
    /// Block or allow one browser's chat key.
    pub chat_key: Option<ChatKeyChange>,
    /// The iii cloud projects a project of this machine is linked to, or is not, by the id of
    /// the machine's project. It holds against what the folders and their repositories say.
    pub cloud_links: Option<crate::federation::cloud::Changes>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SharedViewResponse {
    pub contract: u32,
    pub revision: u64,
    pub generated_at: i64,
    pub machine: Json,
    pub projects: Vec<Json>,
    pub activities: Vec<Json>,
    pub attention: Vec<Json>,
    /// The names of the work iii cloud lacks, sealed for each browser; only
    /// when the request says which ones it has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub names: Option<Vec<crate::federation::names::NamesSet>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FederationHistoryRequest {
    pub after_seq: i64,
    /// 1 to 500.
    pub limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FederationHistoryResponse {
    pub entries: Vec<Json>,
    pub last_seq: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FederationBudgetsRequest {
    pub allowance: Json,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AppliedFlag {
    pub applied: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RemoteExecuteRequest {
    pub command: Json,
}

/// `{status, reason?, result?}`: iii cloud's `FleetCommandResult`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RemoteExecuteResponse {
    /// `completed`, `refused` or `failed`.
    pub status: String,
    pub reason: Option<String>,
    pub result: Option<Json>,
}

/// `remote::order`: an order of iii cloud for an agent, or a press there that asked to check a fix again,
/// and the project of this machine it is for.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct RemoteOrderRequest {
    pub work_id: String,
    pub project_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RemoteOrderResponse {
    /// This machine took the order and began it.
    pub accepted: bool,
    /// The person lets iii cloud give agents work in this project now.
    pub permitted: bool,
}

// --- events ------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ActivityEvent {
    pub activity_id: String,
    pub cp_rev: i64,
    pub kind: String,
    pub project_id: Option<String>,
    pub observed_state: String,
    pub health: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct HealthEvent {
    pub activity_id: String,
    pub cp_rev: i64,
    pub health: String,
    pub previous: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PressureEvent {
    /// `normal`, `warning` or `critical`.
    pub level: String,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SampledEvent {
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AttentionEvent {
    pub item_id: String,
    /// `set` or `clear`.
    pub op: String,
    pub cp_rev: i64,
    pub kind: String,
    pub severity: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CommandCompletedEvent {
    pub command_id: String,
    pub status: String,
    pub origin: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FederationChangedEvent {
    pub revision: u64,
    pub history_seq: Option<i64>,
}

/// A JSON object whose members this release does not list in its schema (a
/// preview, an explanation, an event of another worker). The engine shows it
/// as `object`, never as "anything".
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Json(pub Value);

impl JsonSchema for Json {
    fn schema_name() -> String {
        "Json".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        Schema::Object(SchemaObject {
            instance_type: Some(InstanceType::Object.into()),
            ..SchemaObject::default()
        })
    }
}
