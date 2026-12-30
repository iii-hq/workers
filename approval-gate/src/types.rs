//! Wire types, transliterated from
//! tech-specs/2026-06-agentic/approval-gate.md § API Reference and
//! harness.md § Hooks › Contract. Every type that crosses the bus derives
//! serde + `JsonSchema` so the SDK publishes request/response schemas.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::ApprovalError;

pub type JsonMap = serde_json::Map<String, Value>;

pub const DENIAL_SCHEMA_VERSION: u32 = 1;

/// Subset-equality metadata match: every key in `want` must equal the
/// stored value (the tenancy filter `approval::list-pending` applies).
pub fn metadata_matches(want: &JsonMap, have: Option<&JsonMap>) -> bool {
    want.iter()
        .all(|(key, value)| have.and_then(|m| m.get(key)) == Some(value))
}

/// Acknowledgement returned by the internal observer targets
/// (`on-config-change`, `on-session-deleted`, `on-turn-completed`) whose result
/// is not consumed by callers — kept typed so the response schema is concrete
/// rather than the permissive `AnyValue` ("unknown") schema a `Value` return
/// would emit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EventAck {
    pub ok: bool,
}

/// `session_id` / `function_call_id` boundary validation: non-empty and
/// no `/` — the reserved key separator in the `approval_pending` scope.
pub fn validate_id(label: &str, value: &str) -> Result<(), ApprovalError> {
    if value.is_empty() {
        return Err(ApprovalError::InvalidPayload(format!(
            "{label} must be a non-empty string"
        )));
    }
    if value.contains('/') {
        return Err(ApprovalError::InvalidPayload(format!(
            "{label} must not contain \"/\""
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Permission model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PermissionMode {
    #[default]
    Manual,
    Auto,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GrantedBy {
    UserClick,
    /// Copied from deployment auto-scoped allow rules on first mutation.
    Seed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AlwaysAllowEntry {
    /// Engine namespace the grant covers. Absent on grants stored before
    /// namespaces: those cover only the call's implicit namespace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    pub function_id: String,
    /// ms epoch
    pub granted_at: i64,
    pub granted_by: GrantedBy,
}

/// The stored per-session record (scope `approval_settings`). Reads
/// compute the effective settings from configuration defaults when no
/// record exists — see settings.rs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ApprovalSettings {
    #[serde(default)]
    pub mode: PermissionMode,
    /// Consulted only in auto mode.
    #[serde(default)]
    pub always_allow: Vec<AlwaysAllowEntry>,
    /// Consulted in every mode — remembered human decisions.
    #[serde(default)]
    pub approved_always: Vec<AlwaysAllowEntry>,
    /// The session's own limits do the asking (`approval::let-through`): a
    /// call nothing else decided on runs, in every mode, while the harness
    /// says the session has them. Absent while false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub limits_ask: bool,
    /// ms epoch
    #[serde(default)]
    pub mode_set_at: i64,
}

// ---------------------------------------------------------------------------
// Denial envelope
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeniedBy {
    Permissions,
    User,
    GateUnavailable,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MatchedConstraint {
    pub field: String,
    pub operator: String,
    pub value: Value,
}

/// The structured denial shape, rendered into `is_error` function_results.
/// `reason` strings are written for the model as much as the human — the
/// denial is information the agent can adapt to, not just a wall.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DenialEnvelope {
    pub schema_version: u32,
    pub status: String,
    pub denied_by: DeniedBy,
    pub function_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule_action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_constraint: Option<MatchedConstraint>,
    /// Redacted (see redact.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args_excerpt: Option<Value>,
    pub reason: String,
}

/// What a pending record represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PendingKind {
    /// A function call held by `approval::gate` (the normal case).
    Function,
    /// A function call held by `approval::filesystem-access-watch` after a jail-scope
    /// rejection carrying a `filesystem_access_request` — the console should ask "allow
    /// access to `requested_root`?" instead of a generic approve/deny prompt.
    FilesystemAccess,
}

/// The filesystem access ask parsed from the shell/coder
/// `filesystem_access_request` tail. Only present on
/// `kind: "filesystem_access"` records.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AccessRequest {
    /// Canonical root a grant should target (existing directory, or nearest
    /// existing ancestor directory of the offending path).
    pub requested_root: String,
    /// The raw offending path from the request, as sent by the caller.
    pub attempted_path: String,
    /// The jail-scope rejection code that produced this hint (`S215`,
    /// `S220`, `C215`, `C220`).
    pub error_code: String,
}

// ---------------------------------------------------------------------------
// Pending inbox
// ---------------------------------------------------------------------------

/// The inbox payload — shared by both event functions, `list_pending`, and
/// `get_pending`. Self-describing (all ids inside the value) and
/// notification-safe (arguments pass through redaction).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PendingApprovalRecord {
    pub session_id: String,
    pub turn_id: String,
    pub function_call_id: String,
    pub function_id: String,
    /// Engine namespace the held call targets. Absent from an older harness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// Where a call to `function_id` without `namespace` runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub implicit_namespace: Option<String>,
    /// Redacted — safe to forward to notification channels.
    #[serde(default)]
    pub arguments_excerpt: Value,
    /// What the call does, and to what, in one line, written from the whole
    /// arguments ([`crate::words`]). It may carry a command or a path: unlike
    /// the excerpt it is for the person who decides, not for a channel.
    /// Absent from a record an older gate wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
    /// The call does something `words` does not say, or says shortened: who
    /// shows the line offers the whole call beside it.
    #[serde(default)]
    pub words_cut: bool,
    /// The person is asked about this function every time: the deployment's
    /// `always_ask` lists it, or no grant lifts the hold. Who shows the call
    /// offers no "approve always" beside it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub every_time: bool,
    /// Why the agent makes the call, in its own words: the `description` it
    /// wrote on it for the person. Theirs, never a fact of this gate. Absent
    /// when it wrote none, and from an older gate or harness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// What the call deletes, when its arguments leave no doubt of it. Absent
    /// says nothing: the call may delete all the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removes: Option<Removes>,
    /// Of a fix's sending to GitHub, what the person decides on, as the worker
    /// that makes it writes it (`iii-cloud::handoff::allows`): what changes,
    /// where it goes and what can be taken back. Its title is `words`. Like
    /// `why`, some of it is the agent's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sends: Option<Value>,
    /// ms epoch
    pub pending_at: i64,

    // Denormalized session context — soft-fetched via session::get at
    // hold time; omitted when the fetch fails or session-manager is absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_description: Option<String>,
    /// Tenancy + routing (what observers filter on as
    /// `input.session_metadata.<key>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_metadata: Option<JsonMap>,

    /// Sub-agent depth (0 = top-level), from `HookInput`.
    #[serde(default)]
    pub depth: i64,

    /// First text block of the assistant message that contained this
    /// function_call. Best-effort; not derivable from the `pre_call`
    /// `HookInput` in v1, so always omitted today.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assistant_excerpt: Option<String>,

    /// `"function"` or `"filesystem_access"`.
    pub kind: PendingKind,
    /// Present only when `kind == "filesystem_access"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_request: Option<AccessRequest>,
    /// Set by `approval::resolve` on an allowed `function` record while the
    /// harness resumes the call, so a later `approval::gate` binding lets
    /// the same function id and namespace pass. Absent (false) otherwise,
    /// a record stored before the mark existed included.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub approved: bool,
}

/// The files and folders a call deletes, on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Removes {
    /// Absolute, as the call says them: a link in one is not followed.
    pub paths: Vec<String>,
    /// The same, as `words` names them.
    pub target: String,
    /// A folder goes with everything in it.
    pub recursive: bool,
}

/// Event of `approval::on-pending-created` — the inbox record just written,
/// with `status: "pending"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PendingCreatedEvent {
    #[serde(flatten)]
    pub record: PendingApprovalRecord,
    pub status: PendingStatus,
}

impl PendingCreatedEvent {
    pub fn pending(record: PendingApprovalRecord) -> Self {
        Self {
            record,
            status: PendingStatus::Pending,
        }
    }
}

/// A record in the inbox is pending until it is resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PendingStatus {
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ResolvedOutcome {
    Allow,
    Deny,
    Aborted,
}

impl ResolvedOutcome {
    /// How a hold that no decision of this gate settled ended.
    pub fn of(standing: Option<Standing>) -> Self {
        match standing.map(Standing::decision) {
            Some(ResolveDecision::Allow) => Self::Allow,
            Some(ResolveDecision::Deny) => Self::Deny,
            None => Self::Aborted,
        }
    }
}

/// Event of `approval::on-pending-resolved` — a pending call left the
/// inbox. Called exactly once per record (gated on the record delete).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PendingResolvedEvent {
    pub session_id: String,
    pub turn_id: String,
    pub function_call_id: String,
    pub function_id: String,
    /// The `pending_at` of the hold that ended: the same call can be held
    /// again under the same ids, and this says nothing of the new hold.
    pub pending_at: i64,
    pub outcome: ResolvedOutcome,
    /// Operator-supplied on deny.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Tenancy routing, from the record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_metadata: Option<JsonMap>,
    /// ms epoch
    pub resolved_at: i64,
}

/// Event of `approval::on-answered` — a person allowed or denied a held call,
/// from any surface. Not called for a call a rule let through, nor for one
/// that ended with nobody's answer (`outcome: "aborted"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AnsweredEvent {
    pub session_id: String,
    pub function_call_id: String,
    /// The `pending_at` of the hold that was answered: the same call can be
    /// held again under the same ids, and each hold has its own answer.
    pub pending_at: i64,
    /// What the person said, also when a `never` rule then refused the call.
    pub decision: ResolveDecision,
    /// Tenancy routing, from the record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_metadata: Option<JsonMap>,
    /// ms epoch
    pub answered_at: i64,
}

// ---------------------------------------------------------------------------
// Harness hook contract (harness.md § Hooks › Contract) — only the fields
// the gate consumes. The harness owns these types; unknown fields are
// ignored on input.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct HookCall {
    pub id: String,
    pub function_id: String,
    /// Resolved target namespace. Absent from an older harness.
    #[serde(default)]
    pub namespace: Option<String>,
    /// Where a call to `function_id` without `namespace` runs.
    #[serde(default)]
    pub implicit_namespace: Option<String>,
    #[serde(default)]
    pub arguments: Value,
    /// What the agent says the call is for. Absent from an older harness.
    #[serde(default)]
    pub description: Option<String>,
    /// This gate held the call and a person's allow released it. The harness
    /// says so to the gate's later observers of the same call: by then the
    /// pending record is gone. Absent from an older harness, which still has
    /// the marked record there.
    #[serde(default)]
    pub released: bool,
}

/// `result.details.error` on a dispatch failure. New harness versions fill
/// `code`; older/plain remote errors can arrive without one, so consumers may
/// recover it from the `filesystem_access_request` tail (contracts.md, the
/// post-call hook's HOLD).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct HookResultError {
    #[serde(default)]
    pub code: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct HookResultDetails {
    #[serde(default)]
    pub error: Option<HookResultError>,
}

/// `post_call` payload: the function_result the harness is about to
/// deliver to the model.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct HookResult {
    #[serde(default)]
    pub function_call_id: String,
    #[serde(default)]
    pub function_id: String,
    #[serde(default)]
    pub content: Vec<TextBlock>,
    #[serde(default)]
    pub is_error: bool,
    #[serde(default)]
    pub details: HookResultDetails,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ParentTurn {
    pub session_id: String,
    pub turn_id: String,
}

/// A call of a fix that went on with nobody asked, kept with its result (its
/// entry's `origin.without_ok`): the person's press covers it, or a rule, a
/// mode or the policy let it. It is what the fix did, never what they approved.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct WithoutOk {
    pub without_ok: FixDid,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct FixDid {
    pub did: Did,
    pub handoff_id: String,
}

/// What a fix does with no approval, as the history of its activity says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Did {
    FileChangedByTheFix,
    SentByTheFix,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct HookInput {
    #[serde(default)]
    pub point: Option<String>,
    pub session_id: String,
    pub turn_id: String,
    #[serde(default)]
    pub step: Option<i64>,
    /// Sub-agent depth (hooks run for child turns too).
    #[serde(default)]
    pub depth: i64,
    /// On a sub-agent's turn, the turn that spawned it, as the harness keeps
    /// it; an older harness does not say.
    #[serde(default)]
    pub parent: Option<ParentTurn>,
    /// The per-send tracing metadata (`metadata.fs_scope.root` is the
    /// user-picked session workspace, absolute + canonical).
    #[serde(default)]
    pub metadata: Option<JsonMap>,
    /// pre_call: the session has limits of its own, by which the harness
    /// judges the call after its hooks. Absent from an older harness.
    #[serde(default)]
    pub limited: bool,
    /// pre_call payload.
    #[serde(default)]
    pub call: Option<HookCall>,
    /// post_call payload: the function_result about to be delivered.
    #[serde(default)]
    pub result: Option<HookResult>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ArgumentsMutation {
    pub arguments: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "decision", rename_all = "lowercase")]
pub enum HookOutput {
    Continue,
    /// The call goes on with these arguments in place of its own.
    #[serde(rename = "continue")]
    ContinueWith {
        mutations: ArgumentsMutation,
    },
    /// The call of a fix goes on with nobody asked.
    #[serde(rename = "continue")]
    ContinueFor {
        annotations: WithoutOk,
    },
    Deny {
        reason: String,
    },
    Hold,
}

// ---------------------------------------------------------------------------
// ContentBlock (README.md § Cross-cutting contracts) — only the text
// variant is needed (denial rendering into function_result content).
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TextBlock {
    #[serde(rename = "type")]
    pub block_type: String,
    pub text: String,
}

pub fn text_block(text: impl Into<String>) -> TextBlock {
    TextBlock {
        block_type: "text".to_string(),
        text: text.into(),
    }
}

// ---------------------------------------------------------------------------
// RPC request/response shapes (approval-gate.md § API Reference)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ResolveDecision {
    Allow,
    Deny,
}

/// How far an `allow` on a `filesystem_access` pending record should apply.
/// Ignored (logged) when the target record's `kind` is not
/// `"filesystem_access"`. Defaults to `once` when omitted.
/// For a call held in another namespace, `session` and `always` act as `once`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AccessDuration {
    /// One-shot: trust the directory for just the released call.
    Once,
    /// Durable for the rest of the session (`harness::filesystem::grant`).
    Session,
    /// Durable for the session AND persisted to the `shell` deployment
    /// configuration (`fs.host_roots`), best-effort.
    Always,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ResolveRequest {
    pub session_id: String,
    pub function_call_id: String,
    pub decision: ResolveDecision,
    /// Surfaced to the model on deny.
    #[serde(default)]
    pub reason: Option<String>,
    /// Only meaningful when the target record is `kind: "filesystem_access"`
    /// and `decision: "allow"`. Defaults to `once`.
    #[serde(default)]
    pub access_duration: Option<AccessDuration>,
    /// The namespace the surface showed for this call. Required to allow a
    /// call held in another namespace.
    #[serde(default)]
    pub namespace: Option<String>,
    /// The `pending_at` of the record the person read. A call can be held
    /// again under the same ids (for a folder it needs, after it was
    /// allowed): with this set, a decision on the earlier hold settles
    /// nothing and answers `resolved: false`.
    #[serde(default)]
    pub pending_at: Option<i64>,
}

/// The decision that stands for a hold: the first one the harness took.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Standing {
    /// Allowed. Nothing says that the function ran.
    Approved,
    /// Allowed, and the function ran.
    Ran,
    Denied,
}

impl Standing {
    pub fn decision(self) -> ResolveDecision {
        match self {
            Standing::Approved | Standing::Ran => ResolveDecision::Allow,
            Standing::Denied => ResolveDecision::Deny,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ResolveResponse {
    /// true: this is the decision that counts, and an allowed function runs
    /// after this answer or already did. false: it decided nothing, because
    /// the call is unknown or was already resolved.
    pub resolved: bool,
    /// The decision that stands, when another answer came first: what to tell
    /// the person whose own did not count. Absent when it is not known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standing: Option<Standing>,
    /// Passthrough from harness::function::resolve: whether the turn goes on
    /// without another decision.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_resumed: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ListPendingRequest {
    #[serde(default)]
    pub session_id: Option<String>,
    /// Equality match against `session_metadata` (tenancy).
    #[serde(default)]
    pub metadata: Option<JsonMap>,
    /// Default 50.
    #[serde(default)]
    pub limit: Option<usize>,
    /// Opaque.
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListPendingResponse {
    /// Ordered by pending_at ascending.
    pub pending: Vec<PendingApprovalRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GetPendingRequest {
    /// The session the pending record belongs to.
    pub session_id: String,
    /// The function call id of the held call.
    pub function_call_id: String,
}

/// `null` (handler returns `Option<GetPendingResponse>`) when resolved or
/// unknown.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct GetPendingResponse {
    pub pending: PendingApprovalRecord,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SetModeRequest {
    pub session_id: String,
    pub mode: PermissionMode,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AlwaysAllowMutationRequest {
    pub session_id: String,
    /// Namespace the entry covers; absent = the implicit namespace.
    #[serde(default)]
    pub namespace: Option<String>,
    pub function_id: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ApproveAlwaysRequest {
    pub session_id: String,
    /// Namespace the grant covers; absent = the implicit namespace.
    #[serde(default)]
    pub namespace: Option<String>,
    pub function_id: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct LetThroughRequest {
    pub session_id: String,
    /// `true`: the session's own limits (the harness's `functions.ask`) do
    /// the asking in it. `false`: the gate asks again.
    pub limits: bool,
}

/// Shared by every settings mutation RPC: the post-mutation record.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SettingsResponse {
    pub settings: ApprovalSettings,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GetSettingsRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct EvaluateRequest {
    /// Session whose effective settings apply (mode + always-allow list).
    pub session_id: String,
    /// The function id to evaluate.
    pub function_id: String,
    /// Resolved target namespace of the call. Absent from an older harness: a
    /// namespaced grant or allow rule then does not match.
    #[serde(default)]
    pub namespace: Option<String>,
    /// Where a call to `function_id` without `namespace` runs.
    #[serde(default)]
    pub implicit_namespace: Option<String>,
    /// Call arguments, for deployments whose rules carry argument
    /// constraints. Defaults to `{}`.
    #[serde(default)]
    pub arguments: Option<serde_json::Value>,
    /// The session has limits of its own, by which the harness judges the
    /// call too.
    #[serde(default)]
    pub limited: bool,
}

/// What [`crate::functions::gate`] WOULD answer for this call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvaluateVerdict {
    /// Dispatches with no human in the loop.
    Allow,
    /// Refused outright.
    Deny,
    /// Would hold for human approval — which an observer's target, running
    /// outside any turn, has no way to obtain.
    NeedsApproval,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct EvaluateResponse {
    pub verdict: EvaluateVerdict,
    /// Why, for the non-allow verdicts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SettingsSource {
    Stored,
    Defaults,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct GetSettingsResponse {
    pub settings: ApprovalSettings,
    /// Whether a per-session record exists.
    pub source: SettingsSource,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ClearSettingsRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ClearSettingsResponse {
    pub cleared: bool,
}

/// ms epoch now.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hook_output_serializes_to_spec_shapes() {
        assert_eq!(
            serde_json::to_value(HookOutput::Continue).unwrap(),
            json!({ "decision": "continue" })
        );
        assert_eq!(
            serde_json::to_value(HookOutput::Deny {
                reason: "nope".into()
            })
            .unwrap(),
            json!({ "decision": "deny", "reason": "nope" })
        );
        assert_eq!(
            serde_json::to_value(HookOutput::Hold).unwrap(),
            json!({ "decision": "hold" })
        );
    }

    #[test]
    fn hook_input_tolerates_unknown_and_missing_optional_fields() {
        let input: HookInput = serde_json::from_value(json!({
            "point": "pre_call",
            "session_id": "s_1",
            "turn_id": "t_1",
            "step": 3,
            "depth": 1,
            "unknown_future_field": { "x": 1 },
            "call": {
                "id": "c_1",
                "function_id": "shell::run",
                "namespace": "laptop",
                "implicit_namespace": "default",
                "arguments": { "cmd": "ls" }
            }
        }))
        .unwrap();
        let call = input.call.as_ref().unwrap();
        assert_eq!(call.namespace.as_deref(), Some("laptop"));
        assert_eq!(call.implicit_namespace.as_deref(), Some("default"));
        assert_eq!(input.call.unwrap().function_id, "shell::run");

        let bare: HookInput = serde_json::from_value(json!({
            "session_id": "s_1",
            "turn_id": "t_1"
        }))
        .unwrap();
        assert!(bare.call.is_none());
        assert_eq!(bare.depth, 0);
    }

    #[test]
    fn permission_mode_wire_values() {
        assert_eq!(
            serde_json::to_value(PermissionMode::Manual).unwrap(),
            json!("manual")
        );
        assert_eq!(
            serde_json::to_value(PermissionMode::Auto).unwrap(),
            json!("auto")
        );
        assert_eq!(
            serde_json::to_value(PermissionMode::Full).unwrap(),
            json!("full")
        );
    }

    #[test]
    fn settings_parse_tolerates_missing_fields() {
        let s: ApprovalSettings = serde_json::from_value(json!({ "mode": "auto" })).unwrap();
        assert_eq!(s.mode, PermissionMode::Auto);
        assert!(s.always_allow.is_empty());
        assert!(s.approved_always.is_empty());
        assert_eq!(s.mode_set_at, 0);
    }

    #[test]
    fn granted_by_wire_values() {
        assert_eq!(
            serde_json::to_value(GrantedBy::UserClick).unwrap(),
            json!("user_click")
        );
        assert_eq!(
            serde_json::to_value(GrantedBy::Seed).unwrap(),
            json!("seed")
        );
    }

    #[test]
    fn pending_record_roundtrip_omits_absent_optionals() {
        let record = PendingApprovalRecord {
            session_id: "s_1".into(),
            turn_id: "t_1".into(),
            function_call_id: "c_1".into(),
            function_id: "shell::run".into(),
            namespace: None,
            implicit_namespace: None,
            arguments_excerpt: json!({ "cmd": "ls" }),
            words: None,
            words_cut: false,
            every_time: false,
            why: None,
            removes: None,
            sends: None,
            pending_at: 100,
            session_title: None,
            session_description: None,
            session_metadata: None,
            depth: 0,
            assistant_excerpt: None,
            kind: PendingKind::Function,
            access_request: None,
            approved: false,
        };
        let v = serde_json::to_value(&record).unwrap();
        assert!(v.get("session_title").is_none());
        assert!(v.get("assistant_excerpt").is_none());
        let back: PendingApprovalRecord = serde_json::from_value(v).unwrap();
        assert_eq!(back, record);
    }

    #[test]
    fn pending_kind_wire_values() {
        assert_eq!(
            serde_json::to_value(PendingKind::Function).unwrap(),
            json!("function")
        );
        assert_eq!(
            serde_json::to_value(PendingKind::FilesystemAccess).unwrap(),
            json!("filesystem_access")
        );
    }

    #[test]
    fn filesystem_access_record_carries_access_request() {
        let record = PendingApprovalRecord {
            session_id: "s_1".into(),
            turn_id: "t_1".into(),
            function_call_id: "c_1".into(),
            function_id: "shell::fs::read".into(),
            namespace: None,
            implicit_namespace: None,
            arguments_excerpt: json!({ "path": "/a/b/x" }),
            words: None,
            words_cut: false,
            every_time: false,
            why: None,
            removes: None,
            sends: None,
            pending_at: 100,
            session_title: None,
            session_description: None,
            session_metadata: None,
            depth: 0,
            assistant_excerpt: None,
            kind: PendingKind::FilesystemAccess,
            access_request: Some(AccessRequest {
                requested_root: "/a/b".into(),
                attempted_path: "/a/b/x".into(),
                error_code: "S215".into(),
            }),
            approved: false,
        };
        let v = serde_json::to_value(&record).unwrap();
        assert_eq!(v["kind"], json!("filesystem_access"));
        assert_eq!(v["access_request"]["requested_root"], json!("/a/b"));
        let back: PendingApprovalRecord = serde_json::from_value(v).unwrap();
        assert_eq!(back, record);
    }

    /// `access_duration` on a request that targets a plain `function` record is
    /// a wire-legal no-op; the ignore-and-warn happens in `resolve::handle`.
    #[test]
    fn resolve_request_tolerates_access_duration_on_any_record_kind() {
        let req: ResolveRequest = serde_json::from_value(json!({
            "session_id": "s_1",
            "function_call_id": "c_1",
            "decision": "allow",
            "access_duration": "always",
        }))
        .unwrap();
        assert_eq!(req.access_duration, Some(AccessDuration::Always));
    }

    #[test]
    fn resolve_request_defaults_access_duration_to_none() {
        let req: ResolveRequest = serde_json::from_value(json!({
            "session_id": "s_1",
            "function_call_id": "c_1",
            "decision": "allow",
        }))
        .unwrap();
        assert_eq!(req.access_duration, None);
    }

    #[test]
    fn access_duration_wire_values() {
        assert_eq!(
            serde_json::to_value(AccessDuration::Once).unwrap(),
            json!("once")
        );
        assert_eq!(
            serde_json::to_value(AccessDuration::Session).unwrap(),
            json!("session")
        );
        assert_eq!(
            serde_json::to_value(AccessDuration::Always).unwrap(),
            json!("always")
        );
    }

    #[test]
    fn validate_id_rejects_slash_and_empty() {
        assert!(validate_id("session_id", "s_1").is_ok());
        assert!(validate_id("session_id", "").is_err());
        assert!(validate_id("session_id", "a/b").is_err());
        let err = validate_id("function_call_id", "x/y").unwrap_err();
        assert_eq!(err.code(), "approval/invalid_payload");
    }

    #[test]
    fn metadata_matches_is_subset_equality() {
        let want: JsonMap = serde_json::from_value(json!({ "owner": "u_1" })).unwrap();
        let have: JsonMap =
            serde_json::from_value(json!({ "owner": "u_1", "extra": true })).unwrap();
        assert!(metadata_matches(&want, Some(&have)));
        let other: JsonMap = serde_json::from_value(json!({ "owner": "u_2" })).unwrap();
        assert!(!metadata_matches(&want, Some(&other)));
        assert!(!metadata_matches(&want, None));
        let empty: JsonMap = JsonMap::new();
        assert!(metadata_matches(&empty, None));
    }

    #[test]
    fn denial_envelope_omits_absent_optionals() {
        let envelope = DenialEnvelope {
            schema_version: DENIAL_SCHEMA_VERSION,
            status: "denied".into(),
            denied_by: DeniedBy::GateUnavailable,
            function_id: "shell::run".into(),
            rule_id: None,
            rule_action: None,
            matched_constraint: None,
            args_excerpt: None,
            reason: "policy unreachable".into(),
        };
        let v = serde_json::to_value(&envelope).unwrap();
        assert_eq!(v["denied_by"], json!("gate_unavailable"));
        assert!(v.get("rule_id").is_none());
        assert!(v.get("args_excerpt").is_none());
    }
}
