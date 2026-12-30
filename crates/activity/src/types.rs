//! The JSON of the provider contract. Field names are `snake_case`; the JSON,
//! not these types, is the contract (a Node worker can produce it by hand).
//!
//! Free-text vocabularies (`kind`, `capabilities`, `action`, attention `kind`)
//! are strings: a newer provider may use values this version has never seen.
//! The closed enums that have an "unknown" member (`ObservedState`, `Health`,
//! `EventOp`) read any other value as that member.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Metadata key on the snapshot function that carries the [`ProviderManifest`].
pub const MANIFEST_METADATA_KEY: &str = "iii.activity_provider";
/// Version of this contract, written in every manifest.
pub const CONTRACT_VERSION: u32 = 1;

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_true(value: &bool) -> bool {
    *value
}

fn yes() -> bool {
    true
}

// --- Activity -------------------------------------------------------------

/// Who an activity belongs to (ARCHITECTURE §1.2). Providers usually leave it
/// out: the control plane computes it from the context and the parent chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Owner {
    /// `user`, `agent`, `worker` or `system`.
    #[serde(rename = "type")]
    pub kind: OwnerKind,
    pub id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OwnerKind {
    User,
    Agent,
    Worker,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Management {
    /// Created and managed by iii. Everything a provider publishes.
    #[default]
    Managed,
    Adopted,
    Observed,
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DesiredState {
    #[default]
    Running,
    Paused,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ObservedState {
    Pending,
    Starting,
    Running,
    Waiting,
    Paused,
    Stopping,
    Stopped,
    Completed,
    Failed,
    /// Also what a value from a newer provider reads as.
    #[default]
    #[serde(other)]
    Unknown,
}

impl ObservedState {
    /// `stopped`, `completed` or `failed`.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Stopped | Self::Completed | Self::Failed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    Healthy,
    Degraded,
    Unhealthy,
    #[default]
    #[serde(other)]
    Unknown,
}

/// Identity of an operating-system process: never the PID alone (§1.1.2).
/// `start_time` is seconds since the epoch, read with `sysinfo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub start_time: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pgid: Option<u32>,
}

/// What the provider knows of the work done (the harness). All optional.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Usage {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub cost_usd: Option<f64>,
}

/// The ids an activity was created under (a copy of what the provider
/// received, §2). Only opaque ids, never paths or text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecordContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_node_id: Option<String>,
    /// Where the work came from (`console`, `chat`, `terminal`, `slack`, `telegram`,
    /// `email`, `whatsapp`, `kanban`, `cron`, `cloud`; free text). Only a root
    /// needs it: the control plane gives a child the value of its root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_from: Option<String>,
    /// An opaque id of the origin; it never leaves the machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_from_ref: Option<String>,
}

/// What a provider publishes (snapshot and events) and the control plane
/// keeps (ARCHITECTURE §1.1). Only the first five fields are required in the
/// JSON; every other field has the default shown by [`ActivityRecord::new`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ActivityRecord {
    /// `<namespace>:<provider>:<kind>:<external_id>`, see [`crate::activity_id`].
    pub id: String,
    pub provider: String,
    /// Free text `<domain>.<type>`; there is no global enum.
    pub kind: String,
    pub external_id: String,
    /// Local label made of safe parts only: never argv, env, URL, prompt.
    pub name: String,
    /// Filled by the runtime when published through [`crate::ProviderRuntime`].
    #[serde(default)]
    pub instance_id: String,
    #[serde(default)]
    pub namespace: String,
    /// Safe label of the kind: the only name iii cloud reads. `name` leaves
    /// the machine too, sealed for the person's browsers, when the project is
    /// shared.
    #[serde(default)]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_id: Option<String>,
    #[serde(default)]
    pub context: RecordContext,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<Owner>,
    #[serde(default)]
    pub management: Management,
    #[serde(default)]
    pub desired_state: DesiredState,
    #[serde(default)]
    pub observed_state: ObservedState,
    #[serde(default)]
    pub health: Health,
    /// Short code of the current state: `awaiting_approval`, `exit_1`, ...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// What can be done now (free text; see ARCHITECTURE §1.4).
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<ProcessIdentity>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub local_port_targets: Vec<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// Short scalar values for the keys the manifest declares. Local only.
    #[serde(default)]
    pub attributes: BTreeMap<String, Value>,
    /// `seq` of the event that changed this activity last. Set by the runtime.
    #[serde(default)]
    pub revision: u64,
    /// Milliseconds since the epoch.
    #[serde(default)]
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<i64>,
    #[serde(default)]
    pub last_seen_at: i64,
}

impl ActivityRecord {
    /// A running, managed activity created now, with the id minted from its
    /// parts. `label` stays empty until the caller sets it.
    pub fn new(
        namespace: &str,
        provider: &str,
        kind: &str,
        external_id: &str,
        name: impl Into<String>,
    ) -> Self {
        let now = crate::now_ms();
        Self {
            id: crate::activity_id(namespace, provider, kind, external_id),
            provider: provider.to_owned(),
            kind: kind.to_owned(),
            external_id: external_id.to_owned(),
            name: name.into(),
            instance_id: String::new(),
            namespace: namespace.to_owned(),
            label: String::new(),
            description: None,
            parent_id: None,
            root_id: None,
            context: RecordContext::default(),
            owner: None,
            management: Management::Managed,
            desired_state: DesiredState::Running,
            observed_state: ObservedState::Running,
            health: Health::Unknown,
            reason: None,
            capabilities: Vec::new(),
            process: None,
            local_port_targets: Vec::new(),
            usage: None,
            attributes: BTreeMap::new(),
            revision: 0,
            created_at: now,
            started_at: Some(now),
            finished_at: None,
            last_seen_at: now,
        }
    }
}

// --- Attention ------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttentionSubject {
    /// `function_id` is the only type that may leave the machine.
    #[serde(rename = "type")]
    pub kind: String,
    pub value: String,
    /// What an approval does, and to what, in one line. It may carry a
    /// command or a path: it leaves the machine only sealed for the person's
    /// own browsers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
    /// It does something `words` does not say, or says shortened.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub words_cut: bool,
}

/// Input an action asks for (`choice`, `text` or `questions`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttentionInput {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub multiple: bool,
    /// Several questions answered together, of `questions` only. The answer is
    /// `{"answers": [...]}`, one for each in this order: an option or the
    /// person's own words, a list of them, or null to leave it to the agent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<AttentionQuestion>,
}

/// One of several questions asked together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttentionQuestion {
    /// Its short name, in the agent's words.
    pub header: String,
    pub question: String,
    /// None: the person writes the answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<AttentionOption>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub multiple: bool,
    /// `false` when it takes only its options, and no words of the person's.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub free_text: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttentionOption {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// A page of the Console an action opens instead of answering (§1.3 of the
/// company view): the Console handles it, the control plane never calls
/// `respond` for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AttentionOpen {
    pub page_id: String,
    /// What the page selects (`{pane}` for the tmux page). Local only.
    #[serde(default)]
    pub context: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AttentionAction {
    pub id: String,
    pub label: String,
    /// `primary`, `danger`, ... free text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<AttentionInput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<AttentionOpen>,
}

impl AttentionAction {
    pub fn new(id: &str, label: &str) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
            style: None,
            input: None,
            open: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AttentionSeverity {
    Info,
    #[default]
    Warning,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AttentionState {
    #[default]
    Open,
    Resolved,
    Dismissed,
}

/// An item that needs the person, as a provider publishes it (§6.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AttentionRecord {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// The provider id, or `control-plane`.
    pub source: String,
    /// `approval`, `question`, `failure`, `action_required`, ... free text.
    pub kind: String,
    #[serde(default)]
    pub severity: AttentionSeverity,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<AttentionSubject>,
    #[serde(default)]
    pub actions: Vec<AttentionAction>,
    #[serde(default)]
    pub state: AttentionState,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<i64>,
    /// The [`Authority`] of whoever answered, as JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_by: Option<Value>,
}

// --- Manifest -------------------------------------------------------------

/// One kind of activity a provider publishes (§3.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KindManifest {
    pub kind: String,
    /// Safe label of the kind: the only name iii cloud reads.
    pub label: String,
    /// The snapshot lists every live activity of this kind of this instance.
    #[serde(default)]
    pub snapshot_complete: bool,
    /// Activities of this kind carry a [`ProcessIdentity`].
    #[serde(default)]
    pub process: bool,
    /// The set of capabilities this kind can have.
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// Keys allowed in `attributes`.
    #[serde(default)]
    pub attributes: Vec<String>,
    /// The kind accepts new work from iii cloud (§7.11): a closed JSON Schema
    /// for the input, in the subset [`crate::validate_start_input`] checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_input: Option<Value>,
    /// `false`: the control plane never offers `adopt` on this kind (an agent
    /// open in a terminal, shown but not controlled). Absent means adoptable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adoptable: Option<bool>,
}

impl KindManifest {
    pub fn new(kind: &str, label: &str) -> Self {
        Self {
            kind: kind.to_owned(),
            label: label.to_owned(),
            snapshot_complete: true,
            process: false,
            capabilities: Vec::new(),
            attributes: Vec::new(),
            start_input: None,
            adoptable: None,
        }
    }

    /// Declares that the control plane must never offer `adopt` on this kind.
    pub fn not_adoptable(mut self) -> Self {
        self.adoptable = Some(false);
        self
    }

    /// Declares that this kind accepts work started from iii cloud.
    pub fn start_input(mut self, schema: Value) -> Self {
        self.start_input = Some(schema);
        self
    }

    pub fn capabilities<I, S>(mut self, capabilities: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.capabilities = capabilities.into_iter().map(Into::into).collect();
        self
    }

    pub fn attributes<I, S>(mut self, attributes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.attributes = attributes.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_process(mut self) -> Self {
        self.process = true;
        self
    }
}

/// What goes in the `metadata` of `<p>::activities::snapshot`, under
/// [`MANIFEST_METADATA_KEY`]. [`crate::ProviderRuntime::register`] fills the
/// function names from `provider` and the handlers it is given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderManifest {
    /// Contract version; a reader ignores (and logs) one it does not know.
    pub contract: u32,
    pub provider: String,
    /// Version of the worker, only for display.
    #[serde(default)]
    pub version: String,
    pub snapshot: String,
    pub events: String,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub respond: Option<String>,
    #[serde(default)]
    pub inspect: Option<String>,
    /// `<p>::activities::start`, when some kind declares `start_input`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    /// `<p>::activities::message`: a message to a running activity (`message` capability).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// `<p>::activities::transcript`: the messages of an activity, text only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
    #[serde(default)]
    pub kinds: Vec<KindManifest>,
}

impl ProviderManifest {
    pub fn new(provider: &str, version: &str) -> Self {
        Self {
            contract: CONTRACT_VERSION,
            provider: provider.to_owned(),
            version: version.to_owned(),
            snapshot: format!("{provider}::activities::snapshot"),
            events: format!("{provider}::activities::on-changed"),
            command: None,
            respond: None,
            inspect: None,
            start: None,
            message: None,
            transcript: None,
            kinds: Vec::new(),
        }
    }

    pub fn kind(mut self, kind: KindManifest) -> Self {
        self.kinds.push(kind);
        self
    }

    /// The function `metadata` value: `{"iii.activity_provider": <manifest>}`.
    pub fn to_metadata(&self) -> Value {
        let mut metadata = serde_json::Map::new();
        metadata.insert(
            MANIFEST_METADATA_KEY.to_owned(),
            serde_json::to_value(self).unwrap_or(Value::Null),
        );
        Value::Object(metadata)
    }

    /// Reads the manifest out of a function's `metadata`; `None` when the
    /// function is not a provider or the manifest does not parse.
    pub fn from_metadata(metadata: &Value) -> Option<Self> {
        serde_json::from_value(metadata.get(MANIFEST_METADATA_KEY)?.clone()).ok()
    }
}

// --- Events ---------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EventOp {
    Upsert,
    /// A fix a person began changed a file, or sent itself, with nobody asked: the press of its button
    /// covers it, or a rule, a mode or a policy let it. A line in the history of `activity_id`, never an
    /// approval.
    FileChangedByTheFix,
    SentByTheFix,
    AttentionSet,
    AttentionClear,
    /// A person approved what the item asked, wherever they did it. It closes
    /// nothing (the item's clear does) and says nothing of what was asked.
    AttentionApproved,
    /// A person denied it.
    AttentionDenied,
    /// A person answered a question of an item, wherever they did it. Like the
    /// two above, it closes nothing and does not say what they answered.
    AttentionAnswered,
    /// The answer was to leave every question of the item to the agent. It
    /// comes before `AttentionAnswered`, which is all that an older control
    /// plane reads.
    AttentionLeft,
    /// A person dismissed it.
    AttentionDismissed,
    /// An operation of a newer contract: counted in `seq`, otherwise ignored.
    #[serde(other)]
    Unknown,
}

/// The input of `<p>::activities::on-changed` (§3.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderEvent {
    pub instance_id: String,
    pub instance_started_at: i64,
    /// +1 per event, from 1 in each instance.
    pub seq: u64,
    /// Milliseconds since the epoch.
    pub at: i64,
    pub op: EventOp,
    /// The whole record (`revision == seq`) for `upsert`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<ActivityRecord>,
    /// The activity it happened in, for what a fix did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_id: Option<String>,
    /// The item for `attention_set`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attention: Option<AttentionRecord>,
    /// The item id, for every `attention_*`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attention_id: Option<String>,
}

// --- Snapshot -------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SnapshotRequest {
    /// Also send the activities that ended after this instant.
    #[serde(default)]
    pub since_ms: Option<i64>,
    /// Opaque, from the previous page.
    #[serde(default)]
    pub cursor: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// What a snapshot handler returns: one page. The runtime adds the header.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SnapshotPage {
    #[serde(default)]
    pub activities: Vec<ActivityRecord>,
    /// Every open item, whatever `since_ms`: the control plane closes the ones
    /// a complete snapshot leaves out.
    #[serde(default)]
    pub attention: Vec<AttentionRecord>,
    /// Next page, `None` on the last.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Identifies the provider run and where its event sequence stood when the
/// snapshot began (§3.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SnapshotHeader {
    pub instance_id: String,
    pub instance_started_at: i64,
    /// The last `seq` emitted before the snapshot was built.
    pub as_of_seq: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SnapshotResponse {
    pub instance_id: String,
    pub instance_started_at: i64,
    pub as_of_seq: u64,
    #[serde(default)]
    pub activities: Vec<ActivityRecord>,
    #[serde(default)]
    pub attention: Vec<AttentionRecord>,
    #[serde(default)]
    pub cursor: Option<String>,
}

impl SnapshotResponse {
    pub fn new(header: SnapshotHeader, page: SnapshotPage) -> Self {
        Self {
            instance_id: header.instance_id,
            instance_started_at: header.instance_started_at,
            as_of_seq: header.as_of_seq,
            activities: page.activities,
            attention: page.attention,
            cursor: page.cursor,
        }
    }
}

// --- Authority, command, respond, inspect ----------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Local,
    Agent,
    Cloud,
    /// The person, answering in a paired channel (Slack, Telegram, WhatsApp,
    /// e-mail). It only answers approvals and questions.
    Channel,
}

/// Who acts (§5.2). `kind` is `user`, `agent`, `cloud_user`, `policy` or
/// `system` (the control plane closing what ended on its own); the other
/// fields are the ones that kind carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Actor {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_grant: Option<String>,
}

impl Actor {
    pub fn user() -> Self {
        Self {
            kind: "user".into(),
            id: Some("local".into()),
            session_id: None,
            activity_id: None,
            person: None,
            machine_grant: None,
        }
    }
}

/// The engine-stamped caller the authority was derived from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Via {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_id: Option<String>,
}

/// The authority context the control plane builds for each call (§5.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Authority {
    pub origin: Origin,
    pub actor: Actor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<Via>,
}

impl Authority {
    /// The person at the console or the CLI.
    pub fn local_user() -> Self {
        Self {
            origin: Origin::Local,
            actor: Actor::user(),
            via: None,
        }
    }
}

/// The input of `<p>::activities::command` (§5.5, §6.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CommandRequest {
    pub command_id: String,
    pub activity_id: String,
    pub external_id: String,
    pub kind: String,
    /// `stop`, `pause`, `resume`, `restart`, `close`, ... or `admit` (§6.4).
    pub action: String,
    #[serde(default)]
    pub args: Value,
    /// Children in shared use that the provider must not take along (stop).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keep_external_ids: Vec<String>,
    /// The lease being granted, for `action: "admit"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_id: Option<String>,
    pub authority: Authority,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CommandStatus {
    Completed,
    /// The provider finishes later; the final state arrives as events.
    Accepted,
    Refused,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CommandResponse {
    pub status: CommandStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl CommandResponse {
    fn with(status: CommandStatus, reason: Option<&str>, message: Option<&str>) -> Self {
        Self {
            status,
            reason: reason.map(str::to_owned),
            message: message.map(str::to_owned),
        }
    }
    pub fn completed() -> Self {
        Self::with(CommandStatus::Completed, None, None)
    }
    pub fn accepted() -> Self {
        Self::with(CommandStatus::Accepted, None, None)
    }
    pub fn refused(reason: &str, message: &str) -> Self {
        Self::with(CommandStatus::Refused, Some(reason), Some(message))
    }
    pub fn failed(reason: &str, message: &str) -> Self {
        Self::with(CommandStatus::Failed, Some(reason), Some(message))
    }
}

/// The input of `<p>::activities::respond` (§6.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RespondRequest {
    pub attention_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    pub action_id: String,
    #[serde(default)]
    pub input: Option<Value>,
    /// Who answered: `{origin, actor}`.
    pub by: Authority,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RespondResponse {
    pub status: CommandStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// With `not_open`: the decision that came first, when it is known
    /// (`approved`, `ran` or `denied`, see [`crate::channel::decided_before`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standing: Option<String>,
}

impl RespondResponse {
    pub fn completed() -> Self {
        Self {
            status: CommandStatus::Completed,
            reason: None,
            message: None,
            standing: None,
        }
    }
    pub fn refused(reason: &str, message: &str) -> Self {
        Self {
            status: CommandStatus::Refused,
            reason: Some(reason.to_owned()),
            message: Some(message.to_owned()),
            standing: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InspectRequest {
    pub activity_id: String,
    pub external_id: String,
    pub kind: String,
}

/// Extra details for the detail screen, local only. Free-form JSON.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InspectResponse {
    #[serde(default)]
    pub details: Value,
}

// --- start (work from iii cloud, §7.11) --------------------------------------

/// The project the work starts in. `folders` never leave the machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StartProject {
    pub id: String,
    #[serde(default)]
    pub folders: Vec<String>,
}

/// The input of `<p>::activities::start`: only the control plane calls it, with
/// `input` already validated against the kind's `start_input`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StartRequest {
    pub kind: String,
    /// `None` for a conversation about the whole machine (the Chat's company
    /// scope); a provider that needs a folder refuses it with `invalid_input`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<StartProject>,
    /// The external id the new activity must take, when the control plane mints
    /// it before the start (a conversation's session id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    pub input: Value,
    /// The order's id: the provider's idempotency key (a repeat starts nothing new).
    pub order_id: String,
    pub by: Authority,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StartResponse {
    /// The new activity's external id; it arrives as any other, by event.
    pub external_id: String,
}

// --- message and transcript (company view §1.8) --------------------------------

/// The input of `<p>::activities::message`: only the control plane calls it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MessageRequest {
    pub external_id: String,
    /// The idempotency key: a repeat sends nothing new.
    pub message_id: String,
    pub text: String,
    pub by: Authority,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MessageResponse {
    /// `completed` or `refused`.
    pub status: CommandStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The input of `<p>::activities::transcript`: only the control plane calls it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TranscriptRequest {
    pub external_id: String,
    /// Opaque, from a previous answer: only what came after it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// 1 to 200.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Only the agent's last message with text, the one still being written
    /// included; `after` and `limit` are ignored. An older provider ignores
    /// it and answers from the beginning.
    #[serde(default, skip_serializing_if = "is_false")]
    pub last: bool,
    /// The newest messages or, with `before`, the ones just before it, oldest
    /// first; `after` is ignored. The answer always says `earlier`. An older
    /// provider ignores it and answers from the beginning, without `earlier`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub newest: bool,
    /// With `newest`: opaque, the `earlier` of a previous answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
}

/// One message of a transcript: the text the person or the agent wrote, and
/// the ids of the functions called. Never arguments or results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TranscriptMessage {
    pub id: String,
    /// `person` or `agent`; `system` is a note of this machine, such as what a worker told the agent.
    pub role: String,
    pub text: String,
    /// The whole message the agent read, when `text` is only what the person reads of it: a note, or their
    /// own words out of a message with more in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub told: Option<String>,
    pub at: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<String>,
    /// The positions in `calls` of the ones that failed. Absent when none did,
    /// and when the provider does not say.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TranscriptResponse {
    #[serde(default)]
    pub messages: Vec<TranscriptMessage>,
    /// Pass as `after` to read on. After a `newest` read it can be before the
    /// last message, while the functions that one called may still end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Of a `newest` read: pass as `before` for the messages before these.
    /// `null` when the conversation begins here; absent from a provider that
    /// only reads from the beginning.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "said"
    )]
    pub earlier: Option<Option<String>>,
}

/// A field that is there, `null` included.
fn said<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<Option<String>>, D::Error> {
    Option::deserialize(from).map(Some)
}
