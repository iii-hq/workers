//! `fp::pipe` — a short worker-side pipeline: each step calls a
//! function and its result lands in the next step's payload (`into`, default
//! `/value`). Pure `fp::*` transforms run inline; every other step goes
//! over the bus via `iii.call`. Large values thread worker→worker and
//! never round-trip through the model; the chat gets a receipt with per-step
//! sizes and a preview.
//!
//! Steps run with THIS worker's authority. The harness holds the steps of an
//! agent's pipe to its conversation's dispatch policy before it calls here; the
//! approval gate is asked about the `fp::pipe` call alone (an approver sees the
//! full step list). `forbidden_step` statically refuses
//! every call the root iii-permissions.yaml denies, less a short table of
//! written exceptions, plus fp's own extra refusals. State writes are among the
//! exceptions, but not in the scopes that the harness, the approval gate and
//! workflow keep (`kept_state_write`). Database writes are refused only when the
//! approval gate is present.

use aho_corasick::{AhoCorasick, MatchKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use iii_sdk::IIIClient;
use iii_sdk::protocol::{CallRequest, CallRequestWithMetadata};

use crate::util;

pub const PIPE_ID: &str = "fp::pipe";
pub const PIPE_DESC: &str = r#"Run a worker-side pipeline: each step calls a function and its result lands in the next step's payload at `into` (default "/value"); fp::* steps thread the bare value and a failing fp::when stops the pipe. The FIRST step gets no threaded value. Returns per-step sizes and a preview, not the value. A pipe is a chain, not a batch: fp::batch and fp::pipe cannot be steps (no nesting), and neither can engine::observers::dispose, engine::workers::register, bridge.*, configuration::, oauth::, secrets:: (but list/get/status/detect), identity:: (but team::get and servers::list), chat-client:: (but status and person::list), chat-server:: (but status), mcp-client::, acp-client::, claude-code::, router:: (but its catalog reads router::models::list/get/budget/supports and router::provider::list), provider::, harness::, run::, workflow::start, workflow-result::submit, session writes, approval::, canvas:: (but its reads: list, get, find, look, check, agents, board::read, rounds::list/get, notes::list, agreed::read), cockpit:: (but dashboard::get and dashboard::look), home:: (but get and look), widget::, or any other call the agent policy denies (hooks, terminals, console UI) except state writes (never in the scopes harness_*, approval_* and workflow's own) and kanban planning writes. For independent calls use fp::batch. A refusal lists every problem in the request."#;
// Worked example (fetch → get → take → state::set) lives in the crate README. shell::*/coder::*
// steps need the harness-stamped fs_scope and database writes are refused while
// `approval::gate` is registered — both surface as step errors.

/// ponytail: remaining ceilings — no nested pipes, no observer-control,
/// session-write or approval steps, 120s per bus step, and a held (approval) release
/// re-runs steps from scratch is unsupported: the pipe call itself is what
/// approvers review. shell::*/coder::* steps ride the harness-forwarded
/// fs_scope stamp (see `bus_step_args`) and are refused without one.
const MAX_STEPS: usize = 12;
const DEFAULT_PREVIEW_CHARS: usize = 400;
/// Hard cap on `preview_chars`: the receipt is a glimpse (or a slice to
/// reason over), never the bulk channel it exists to replace — an unbounded
/// u32 would let one call ship an entire fetched document back into the chat.
const MAX_PREVIEW_CHARS: usize = 8_000;
/// Per-step bus budget. The WHOLE pipe must also fit the caller's own
/// dispatch timeout on `fp::pipe`.
const STEP_TIMEOUT_MS: u64 = 120_000;
/// The read-only session-manager surface — every `session::*` id that
/// iii-permissions.yaml leaves at the needs_approval default instead of
/// hard-denying, and `read-attachment`, an explicit allow there: it answers
/// text, less than `get-attachment`'s bytes. The only `session::*` steps a
/// pipe accepts.
const SESSION_READS: &[&str] = &[
    "session::get",
    "session::list",
    "session::messages",
    "session::messages-range",
    "session::messages-tail",
    "session::get-message",
    "session::get-attachment",
    "session::list-attachments",
    "session::read-attachment",
];

/// The metadata reads of the secrets worker (masked hints, fingerprints,
/// never a value). The only `secrets::` steps a pipe accepts: the rest grant
/// access, resolve a value or change a credential.
const SECRETS_READS: &[&str] = &[
    "secrets::list",
    "secrets::get",
    "secrets::status",
    "secrets::detect",
];

/// Who is on a team, and which teams this machine joined: names, no token and
/// no invite. The only `identity::` steps a pipe accepts: that worker tells an
/// agent from a person by the mark of the call, and a step carries none.
const IDENTITY_READS: &[&str] = &["identity::team::get", "identity::servers::list"];

/// Whether the team chat is up and who is on it: what iii-permissions.yaml
/// lets an agent read without asking, no message. The only steps of
/// `chat-client::` and `chat-server::` a pipe accepts: the chat marks what an
/// agent wrote by the mark of the call, and a step carries none.
const CHAT_READS: &[&str] = &[
    "chat-client::status",
    "chat-client::person::list",
    "chat-server::status",
];

/// The router's catalog reads: they spend nothing, return no credential
/// value, and iii-permissions.yaml does not deny them. The only `router::`
/// steps a pipe accepts.
const ROUTER_READS: &[&str] = &[
    "router::models::list",
    "router::models::get",
    "router::models::budget",
    "router::models::supports",
    "router::provider::list",
];

/// What only reads a canvas. The only `canvas::` steps a pipe accepts: the
/// worker tells an agent from a person by the mark of the call, a step carries
/// none, and it would be taken for the person.
const CANVAS_READS: &[&str] = &[
    "canvas::list",
    "canvas::get",
    "canvas::find",
    "canvas::look",
    "canvas::check",
    "canvas::agents",
    "canvas::board::read",
    "canvas::rounds::list",
    "canvas::rounds::get",
    "canvas::notes::list",
    "canvas::agreed::read",
];

/// What only reads the iii app's Dashboard, for the same reason, under both its
/// names. `cockpit::dashboard::widgets` is not here: it answers with names that
/// other workers tell by who asks.
const COCKPIT_READS: &[&str] = &[
    "cockpit::dashboard::get",
    "cockpit::dashboard::look",
    "home::get",
    "home::look",
];

/// Calls the root iii-permissions.yaml denies that a step may still make, each
/// with its reason. The pipe or batch call is the approval surface a person
/// reviews. A test fails when an entry is no longer denied. The state writes are
/// allowed but for the scopes of [`kept_state_write`].
const ALLOWED_ON_PURPOSE: &[(&str, &str)] = &[
    (
        "state::set",
        "persisting the threaded value is what a pipe is for",
    ),
    (
        "state::update",
        "persisting the threaded value is what a pipe is for",
    ),
    (
        "state::delete",
        "clearing a stored value is part of persisting one",
    ),
    (
        "kanban::ticket::restore",
        "a planning write an approved pipe may make",
    ),
    (
        "kanban::project::update",
        "a planning write an approved pipe may make",
    ),
    (
        "kanban::project::archive",
        "a planning write an approved pipe may make",
    ),
    (
        "kanban::project::restore",
        "a planning write an approved pipe may make",
    ),
    (
        "kanban::release::create",
        "a planning write an approved pipe may make",
    ),
    (
        "kanban::release::update",
        "a planning write an approved pipe may make",
    ),
    (
        "kanban::release::ship",
        "a planning write an approved pipe may make",
    ),
    (
        "kanban::release::reopen",
        "a planning write an approved pipe may make",
    ),
    (
        "kanban::label::convert",
        "a planning write an approved pipe may make",
    ),
    // Gate-only: the database branch of `forbidden_unprefixed_step` refuses
    // these while the approval gate runs, before this table is read.
    (
        "database::on-secret-change",
        "gate-only: reloads stored connections; with no gate, no per-agent decision exists to bypass",
    ),
    (
        "database::saveConnection",
        "gate-only: writes a stored connection; with no gate, no per-agent decision exists to bypass",
    ),
    (
        "database::deleteConnection",
        "gate-only: deletes a stored connection; with no gate, no per-agent decision exists to bypass",
    ),
    (
        "database::getConnection",
        "gate-only: reads a stored connection; with no gate, no per-agent decision exists to bypass",
    ),
    (
        "database::testConnection",
        "gate-only: tests a stored connection; with no gate, no per-agent decision exists to bypass",
    ),
    (
        "database::mention::search",
        "gate-only: lists tables for chat mentions; with no gate, no per-agent decision exists to bypass",
    ),
    (
        "database::mention::get",
        "gate-only: reads a table for a chat mention; with no gate, no per-agent decision exists to bypass",
    ),
];

// NOTE: deliberately NOT `#[serde(deny_unknown_fields)]`. The engine injects
// a `_caller_worker_id` field into every dispatched call's payload (see
// ide/src/functions/types.rs for the same note), so a strict top-level
// struct would reject EVERY live call. `PipeStep` below stays strict — the
// engine never injects inside nested values, and a typo'd step field failing
// loudly is teachable. (A `//` comment on purpose: a `///` doc comment
// becomes the published schema description, leaking engine plumbing to every
// model that reads engine::functions::info.)
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PipeRequest {
    /// Steps run in order; step N+1 receives step N's threaded value.
    pub through: Vec<PipeStep>,
    /// Preview length of the final threaded value in the receipt (capped at
    /// 8000).
    #[serde(default)]
    pub preview_chars: Option<u32>,
    // Trusted filesystem scope stamped by the harness onto the pipe call
    // (harness/src/filesystem_scope.rs); forwarded opaquely onto each scoped
    // step by `bus_step_args`. Never model-supplied: the harness overwrites or
    // strips it before dispatch. (`//` on purpose — a `///` doc comment would
    // publish this plumbing field in the fp::pipe schema.)
    #[serde(default)]
    #[schemars(skip)]
    pub fs_scope: Option<Value>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PipeStep {
    /// Function id to call.
    pub function: String,
    /// Base payload for the call.
    #[serde(default)]
    pub payload: Option<Value>,
    /// JSON pointer in this step's payload where the previous value lands (default
    /// `/value`); object keys only, no array indexing.
    // `~0`/`~1` escapes are decoded.
    #[serde(default)]
    pub into: Option<String>,
    /// Namespace of the target function (default: this worker's; say
    /// `default` for the engine's).
    #[serde(default)]
    pub namespace: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StepReceipt {
    pub function: String,
    /// Size of the value threaded OUT of this step (chars of its string or
    /// serialized form).
    pub chars: usize,
    /// Set when the threaded value REPLACED a non-null literal already in this
    /// step's payload at the `into` pointer — almost always an omitted `into`
    /// on a write step clobbering the value it meant to write.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PipeResponse {
    pub steps: Vec<StepReceipt>,
    pub value_preview: Option<String>,
    /// True when a `fp::when` guard failed and stopped the pipe: the receipts
    /// end at the guard and NO later step ran. Absent (false) on a full run.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub short_circuited: bool,
}

/// Mirror of harness `filesystem_scope::is_scoped_function` — keep
/// byte-identical, or a function the harness stamps but fp doesn't (or vice
/// versa) becomes a scope gap. `shell::filesystem::*` is the unscoped
/// control plane on both sides.
pub(crate) fn is_scoped_step(function_id: &str) -> bool {
    (function_id.starts_with("shell::") && !function_id.starts_with("shell::filesystem::"))
        || function_id.starts_with("coder::")
}

/// The namespace a call names. A blank one is no namespace: the SDK refuses
/// to send one, so validation and the call must both drop it.
pub(crate) fn named_namespace(namespace: Option<&str>) -> Option<&str> {
    namespace.filter(|ns| !ns.trim().is_empty())
}

/// The namespace a call names when it is not `own`.
pub(crate) fn other_namespace<'a>(namespace: Option<&'a str>, own: &str) -> Option<&'a str> {
    named_namespace(namespace).filter(|ns| *ns != own)
}

/// What `register_worker` resolves when, as in main.rs, no namespace option is set.
pub(crate) fn env_namespace() -> String {
    std::env::var("III_NAMESPACE")
        .ok()
        .filter(|ns| !ns.trim().is_empty())
        .unwrap_or_else(|| "default".into())
}

// shortcut: mesh ids carry no machine prefix since machines are namespaces, so
// this strip matches only in front of a mesh older than that; delete it and its
// branch in bus_step_args one release after the mesh release (follow-up ticket).
pub(crate) fn remote_scoped_step(function_id: &str) -> bool {
    !is_scoped_step(function_id)
        && function_id
            .match_indices("::")
            .any(|(index, _)| is_scoped_step(&function_id[index + 2..]))
}

/// Step functions a pipe or batch refuses. Steps run with THIS worker's
/// authority, so every call the root iii-permissions.yaml denies is refused
/// here too — an allowlisted or approve-always `fp::pipe` would otherwise be a
/// standing policy bypass. No process loads that file at runtime: it is the
/// shipped agent policy, and a test keeps this hand list in line with it.
/// `ALLOWED_ON_PURPOSE` lists the denied calls a step may still make, each
/// with its reason; the pipe call itself is the approval surface an approver
/// reviews. Operator rules added at runtime are not seen. Note that
/// the same reasoning makes allowlisting `fp::pipe` grant un-approved
/// shell::*/coder::* execution (scoped steps, gated in `validate`) — the
/// pipe must stay needs_approval. Residual, accepted: an rbac boundary that
/// exposes fp::pipe while denying shell::* could launder a scope through a
/// non-harness call; shell-side caller verification is tracked follow-up.
pub(crate) fn forbidden_step(
    function_id: &str,
    approval_gate_running: bool,
) -> Option<&'static str> {
    // Every `::` offset, overlapping ones too: in `a:::x::y` the tail `x::y`
    // starts after the second `::`, which `match_indices` would skip.
    let ids = std::iter::once(function_id).chain(
        function_id
            .as_bytes()
            .windows(2)
            .enumerate()
            .filter(|(_, pair)| *pair == b"::")
            .map(|(index, _)| &function_id[index + 2..]),
    );
    for (index, id) in ids.enumerate() {
        // A catalog read ends the scan: the `provider::list` tail of
        // `router::provider::list` is not a provider call.
        if ROUTER_READS.contains(&id) {
            return None;
        }
        // Checks that read the whole id run once, on the first (whole) id: a
        // tail cannot match them unless the whole id does.
        let whole = index == 0;
        if let Some(reason) = forbidden_unprefixed_step(id, whole, approval_gate_running) {
            return Some(reason);
        }
    }
    None
}

fn forbidden_unprefixed_step(
    function_id: &str,
    whole: bool,
    approval_gate_running: bool,
) -> Option<&'static str> {
    // Private accessors validate their scope, not the caller. A pipe must not
    // turn an agent's request into a privileged read or namespace claim.
    if function_id == "state::claim-namespace"
        || function_id.starts_with("provider-openai-codex::state::")
        || function_id.starts_with("security-scan::state::")
    {
        return Some("operator-only state functions are not supported in a pipe");
    }
    // From a turn, an agent's schedule is made or run only once the harness
    // has asked or checked; a step would skip that, and the schedule would run
    // with the cron worker's authority.
    if matches!(
        function_id,
        "cron::schedules::create"
            | "cron::schedules::update"
            | "cron::schedules::resume"
            | "cron::schedules::run"
    ) {
        return Some(
            "a step would skip the check of what the schedule calls against what the session may \
             call itself — call it from the turn",
        );
    }
    // cron's own records, and the list its widget picks from.
    if function_id.starts_with("cron::state::") || function_id == "cron::schedules::options" {
        return Some(
            "the cron worker's private functions are not supported in a pipe — steps run with \
             worker authority, which would bypass the agent-level deny on them",
        );
    }
    // The rest answer with schedules, and cron tells an agent what its
    // conversation may read: a turn's call says whose it is, a step's does not.
    // `delete` answers with the id alone.
    if (function_id.starts_with("cron::schedules::") || function_id.starts_with("cron::runs::"))
        && function_id != "cron::schedules::delete"
    {
        return Some(
            "a step would get what other conversations' schedules are called with — call it from \
             the turn",
        );
    }
    if function_id.starts_with("mcp-client::") {
        return Some(
            "operator-only MCP client functions are not supported in a pipe — steps run with \
             worker authority, which would bypass the agent-level deny on them",
        );
    }
    if function_id.starts_with("acp-client::") {
        return Some(
            "operator-only ACP client functions are not supported in a pipe — steps run with \
             worker authority, which would bypass the agent-level deny on them",
        );
    }
    // provider-claude-code's Chat harness: its harness contract, the
    // observer that ends a conversation's background session, the list of
    // its terminals.
    if function_id.starts_with("claude-code::") {
        return Some(
            "operator-only Claude Code harness functions are not supported in a pipe — steps run \
             with worker authority, which would bypass the agent-level deny on them",
        );
    }
    // What only the person does on iii cloud's page: deploy, write values and
    // secrets, make a project or an environment, stop a hand-off. The policy
    // denies them to the agent; the rest of iii-cloud::* stays open. The list is
    // `PERSONS` of iii-cloud/src/power.rs, and iii-cloud's tests compare them.
    if matches!(
        function_id,
        "iii-cloud::deploy"
            | "iii-cloud::api::write"
            | "iii-cloud::secret::provide"
            | "iii-cloud::handoff::bind"
            | "iii-cloud::handoff::reach"
            | "iii-cloud::handoff::stop"
            | "iii-cloud::project::create"
            | "iii-cloud::project::create_environment"
            | "iii-cloud::values::save"
            | "iii-cloud::values::skip"
            | "iii-cloud::problem::skip"
            | "iii-cloud::config::import"
            | "iii-cloud::override::choose"
            | "iii-cloud::logs::follow"
            | "iii-cloud::logs::unfollow"
            | "iii-cloud::promote"
            | "iii-cloud::alerts::dismiss"
            | "iii-cloud::state::reset::dismiss"
            | "iii-cloud::handoff"
            | "iii-cloud::agent::send"
            | "iii-cloud::agent::answer"
            | "iii-cloud::agents::allow"
            | "iii-cloud::disconnect"
            | "iii-cloud::project::forget"
            | "iii-cloud::check::cancel"
            | "iii-cloud::stream::follow"
            | "iii-cloud::stream::unfollow"
            | "iii-cloud::on-change"
            | "iii-cloud::on-config-change"
            | "iii-cloud::ui-content"
            | "iii-cloud::native-ui"
            | "iii-cloud::on-log"
            | "iii-cloud::on-stream"
            | "iii-cloud::agent::feed"
            | "iii-cloud::secret::generate"
            | "iii-cloud::folders"
            | "iii-cloud::clone"
    ) {
        return Some(
            "iii cloud's page actions (deploy, values, secrets, a new project or environment) \
             are not supported in a pipe — steps run with worker authority, which would bypass \
             the agent-level deny on them",
        );
    }
    // Choosing who hears the person writes Voice's settings and may send the
    // microphone to another server; a check that asks the service, a voice that
    // says its sentence and a talk in real time may be paid by the person. All of
    // it is theirs to allow, one call at a time; nothing of a talk is an agent's.
    if function_id.starts_with("voice::talk::")
        || matches!(
            function_id,
            "voice::choices::set"
                | "voice::choices::remove"
                | "voice::choices::check"
                | "voice::voices::sample"
        )
    {
        return Some(
            "who hears the person, and what may spend from their voice account, is not \
             supported in a pipe — steps run with worker authority, which would bypass the \
             yes it needs",
        );
    }
    // A model is hundreds of megabytes, and a deleted one is brought again:
    // each is a question of its own to the person.
    if matches!(
        function_id,
        "voice::models::download" | "voice::models::remove"
    ) {
        return Some(
            "bringing or deleting a speech model is not supported in a pipe — steps run with \
             worker authority, which would bypass the yes it needs",
        );
    }
    // Shell control-plane ids sit inside the scoped shell::* prefix but are
    // NOT session functions: config-status is agent-policy hard-denied (it can
    // surface operator paths), kill-session-jobs is the harness::stop sweep
    // (it reaps any session's jobs), background::* reads and stops any
    // session's jobs for the person's Chat and workspace::* is console picker
    // plumbing — all ignore fs_scope, so the stamp gate below would admit them.
    if function_id == "shell::config-status"
        || function_id == "shell::kill-session-jobs"
        || function_id.starts_with("shell::background::")
        || function_id.starts_with("shell::workspace::")
    {
        return Some(
            "shell control-plane functions are not supported in a pipe — steps run with \
             worker authority, which would bypass the agent-level deny on them",
        );
    }
    if function_id == crate::batch::BATCH_ID {
        return Some("a batch is not a pipe step — call fp::batch directly");
    }
    if function_id == PIPE_ID {
        return Some(
            "pipes do not nest — to start from a literal value, seed the FIRST transform \
             step's payload (\"value\": …) instead of wrapping the value in a pipe step",
        );
    }
    if function_id == "engine::observers::dispose" {
        return Some("observer control calls are not supported in a pipe — call them directly");
    }
    // Workers go by who calls them, and this one makes every step's call: a
    // step could give it another name.
    if function_id == "engine::workers::register" {
        return Some("a step cannot say what this worker is called");
    }
    // Session READS are at most needs_approval for agents (the policy hard-denies
    // the writes and the raw `session::store::*` protocol), and the pipe call
    // is that approval surface — so, like `database::query`, they may ride a
    // pipe. Writes and approval::* stay refused.
    if (function_id.starts_with("session::") && !SESSION_READS.contains(&function_id))
        || function_id.starts_with("approval::")
    {
        return Some(
            "only session reads (session::get/list/messages*/get-message/get-attachment/\
             list-attachments/read-attachment) are supported in a pipe — session writes and \
             approval functions run with worker authority, which would bypass the agent-level \
             deny on them",
        );
    }
    if function_id.starts_with("secrets::") && !SECRETS_READS.contains(&function_id) {
        return Some(
            "only secrets::list/get/status/detect are supported in a pipe — other secrets \
             functions would run with worker authority, past the agent-level deny on them",
        );
    }
    // And what a provider does for the identity worker (`identity-iii-cloud::token`): tokens again.
    if (function_id.starts_with("identity::") && !IDENTITY_READS.contains(&function_id))
        || function_id.starts_with("identity-")
    {
        return Some(
            "only identity::team::get and identity::servers::list are supported in a pipe — who \
             comes into a team and who goes is for a person to say, and a step doesn't say who \
             calls",
        );
    }
    if (function_id.starts_with("chat-client::") || function_id.starts_with("chat-server::"))
        && !CHAT_READS.contains(&function_id)
    {
        return Some(
            "only chat-client::status, chat-client::person::list and chat-server::status are \
             supported in a pipe — a step doesn't say who calls, so the team would read an \
             agent's message as the person's: call it from the turn",
        );
    }
    if function_id.starts_with("canvas::") && !CANVAS_READS.contains(&function_id) {
        return Some(
            "only what reads a canvas (canvas::list/get/find/look/check/agents, board::read, \
             rounds::list/get, notes::list, agreed::read) is supported in a pipe — a step doesn't \
             say who calls, so canvas would take it for the person: call it from the turn",
        );
    }
    if matches!(
        function_id,
        "kanban::milestone::complete"
            | "kanban::milestone::reopen"
            | "kanban::milestone::delete"
            | "kanban::project::agents"
    ) {
        return Some(
            "ending a milestone and how many agents work on a project are the person's, on the \
             board — a step doesn't say who calls, so kanban would take it for them",
        );
    }
    if function_id.starts_with("kanban::team::")
        || matches!(
            function_id,
            "kanban::member::invite"
                | "kanban::member::remove"
                | "kanban::board::rekey"
                | "kanban::backup::create"
                | "kanban::backup::restore"
                | "kanban::inbox::read"
        )
    {
        return Some(
            "who shares a board, what goes to the team's, its backups and what the person has \
             read are theirs to say — a step doesn't say who calls, so kanban would take it for \
             them",
        );
    }
    // What the chat's box lists while the person types, as every mention.
    if function_id.starts_with("kanban::mention::") {
        return Some(
            "kanban's mentions are for the chat's box, not for a step — read the board with \
             kanban::ticket::list or kanban::overview::get",
        );
    }
    if matches!(
        function_id,
        "kanban::project::options" | "kanban::milestone::options"
    ) {
        return Some(
            "these are the choices of a widget's form in the iii app — kanban::project::list and \
             kanban::milestone::list say the same, whole",
        );
    }
    if ["widget::", "cockpit::widgets::"]
        .iter()
        .any(|prefix| function_id.starts_with(prefix))
    {
        return Some(
            "widgets are not supported in a pipe — a step doesn't say who calls, so another \
             conversation's would be open to it: call cockpit::widgets::write from the turn",
        );
    }
    if ["cockpit::", "home::"]
        .iter()
        .any(|prefix| function_id.starts_with(prefix))
        && !COCKPIT_READS.contains(&function_id)
    {
        return Some(
            "of the iii app only cockpit::dashboard::get and cockpit::dashboard::look are supported \
             in a pipe — a step doesn't say who calls, so the app would show the change as the \
             person's: call it from the turn",
        );
    }
    if function_id.starts_with("configuration::")
        || function_id.starts_with("oauth::")
        // An account's token, whoever holds the account (chat-projects phase
        // 4, harness-hub).
        || function_id.ends_with("::accounts::credential")
        || matches!(
            function_id,
            "email::config-status"
                | "claude::auth::status"
                | "pi::auth::status"
                | "storage::getBucket"
                | "storage::saveBucket"
                | "storage::deleteBucket"
                | "storage::testBucket"
        )
    {
        return Some(
            "credential/config functions are not supported in a pipe — steps run with worker \
             authority, which would bypass the agent-level deny on them",
        );
    }
    if function_id.starts_with("router::") || function_id.starts_with("provider::") {
        return Some(
            "LLM routing/provider functions are not supported in a pipe (model spend stays in \
             the harness loop); router::models::list/get/budget/supports and \
             router::provider::list are allowed",
        );
    }
    if function_id.starts_with("harness::")
        || function_id.starts_with("run::")
        || matches!(function_id, "context::assemble" | "context::compact")
    {
        return Some(
            "harness/turn-control functions are not supported in a pipe — steps run with \
             worker authority, which would bypass the agent-level deny on them. Call \
             harness::spawn and other harness functions directly, as their own function call.",
        );
    }
    // The harness hook stamps the caller's session and folder onto a direct
    // workflow::start; a step skips it, so a forged folder would be trusted.
    if function_id == "workflow::start" {
        return Some(
            "workflow::start is not supported in a pipe — steps run with worker authority, \
             which would skip the caller stamp the pre-call hook puts on it",
        );
    }
    // The same stamp names the node a workflow-result::submit delivers for; a
    // step could deliver another node's result.
    if function_id == "workflow-result::submit" {
        return Some(
            "workflow-result::submit is not supported in a pipe — steps run with worker \
             authority, which would skip the caller stamp that names the submitting node",
        );
    }
    // `stream::*` is the deprecated iii-stream surface. Engines still host it,
    // so keep refusing it here until the builtin is removed.
    if function_id.starts_with("stream::")
        || function_id.starts_with("hook-fanout::")
        || function_id.starts_with("iii::")
        || function_id.starts_with("mesh-node::")
        || matches!(
            function_id,
            "mesh::auth"
                | "mesh::middleware"
                | "mesh::on-observer-registration"
                | "mesh::on-config-change"
                | "mesh::on-functions-change"
                | "mesh::on-node-changed"
                | "mesh::on-status-changed"
                | "mesh::on-tunnel-change"
                | "mesh::ui-content"
                | "mesh::configuration-id"
                // It calls any function_id later with the queue worker's
                // authority, so a step could reach what this list refuses. A
                // bridge calls any at once, on the engine it is connected to,
                // and an MCP client's request, or a call made on opengantry's
                // governed port, any on this one.
                | "engine::queue::enqueue"
                | "bridge.invoke"
                | "bridge.invoke_async"
                | "mcp-server::handler"
                | "gantry::middleware"
                // The queue worker's own names for the `iii::` calls: publish,
                // put back, throw away. `replace` runs a stored call again
                // with what the step gives it, and `waiting` reads messages no
                // other name shows.
                | "queue::publish"
                | "queue::redrive"
                | "queue::redrive-message"
                | "queue::redrive-messages"
                | "queue::discard"
                | "queue::discard-messages"
                | "queue::replace"
                | "queue::waiting"
        )
    {
        return Some("bus-internal functions are not supported in a pipe");
    }
    // The secrets worker's own calls: they try what a person typed in a private
    // form and say where a connection's password goes.
    if matches!(
        function_id,
        "database::checkPrivateConnection" | "database::findPrivateConnection"
    ) {
        return Some(
            "only the secrets worker makes a private form's calls — the policy denies them to \
             agents, and a step would run them with worker authority",
        );
    }
    // With an approval gate, only the read-only `database::query` may ride a
    // pipe. Every other `database::*` can WRITE with THIS worker's authority,
    // bypassing the gate's per-agent decision.
    if approval_gate_running
        && function_id.starts_with("database::")
        && function_id != "database::query"
    {
        return Some(
            "only database::query (read-only) is supported in a pipe — writes, transactions, \
             and prepared statements run with worker authority, which would bypass the \
             agent-level deny on them; call them directly",
        );
    }
    // After the database branch: its table entries are gate-only.
    if ALLOWED_ON_PURPOSE.iter().any(|(id, _)| *id == function_id) {
        return None;
    }
    // Event hooks: `on-config-change`, `on-secret-change`, `on_secret_changed`, …
    // Only after a `::`, or the bare tail of a gate-only database hook would
    // refuse it.
    if whole
        && function_id
            .rsplit_once("::")
            .is_some_and(|(_, last)| last.starts_with("on-") || last.starts_with("on_"))
    {
        return Some("lifecycle hooks are engine-dispatched, never pipe steps");
    }
    if (whole && function_id.contains("::terminal::"))
        || function_id.starts_with("shell::pty::")
        || function_id.starts_with("shell::ui-state::")
        || function_id.ends_with("::ui-content")
        // A worker's native-app bundle, for the iii app (`<ns>::native-ui`).
        || function_id.ends_with("::native-ui")
        // The VMs that draw workers' native UIs for the iii app, run on the engine.
        || function_id.starts_with("ui-runtime::")
        || matches!(
            function_id,
            "stories::ui-file"
                | "browser::pick::start"
                | "browser::pick::resolve"
                | "browser::pick::stop"
                | "browser::pick::hint"
                | "browser::screencast::start"
                | "browser::screencast::stop"
                | "browser::frame"
                | "browser::stream::start"
                | "browser::stream::answer"
                | "browser::stream::renew"
                | "browser::stream::stop"
                // The hands of the person who watches.
                | "browser::sessions::take"
                | "browser::sessions::give_back"
                | "browser::field::get"
                | "browser::field::edit"
                | "browser::field::step"
                | "browser::ask::file"
                | "computer::screencast::start"
                | "computer::screencast::stop"
                | "computer::frame"
                | "computer::look"
                | "computer::journal::picture"
                // The names a widget's settings offer in the iii app.
                | "queue::options"
                // The files a message of the Chat draws, in parts.
                | "storage::readForMessage"
                | "ios-simulator::touch"
                | "ios-simulator::watch"
                | "ios-simulator::frame"
                | "android::touch"
                | "android::watch"
                | "android::frame"
                | "android::video"
                | "android::rotate"
                | "devices::touch"
                | "devices::watch"
                | "devices::webrtc::settings"
                | "devices::webrtc::offer"
                | "devices::webrtc::close"
                | "devices::sources::test"
                | "devices::expo::account"
                | "devices::expo::count-again"
                | "a2ui::action"
                | "a2ui::binding::apply"
                | "a2ui::stamp-session"
                | "slack::interactions"
                // The names that a widget's form offers.
                | "github::repo::options"
        )
    {
        return Some(
            "terminal and console UI functions are not supported in a pipe — steps run with \
             worker authority, which would bypass the agent-level deny on them",
        );
    }
    if function_id.starts_with("shell::scm::")
        || function_id.starts_with("shell::worktree::")
        || function_id.starts_with("github::webhooks::")
        || function_id.starts_with("ade::conversations::")
        || matches!(
            function_id,
            "directory::pre-generate"
                | "directory::hint-preview"
                | "kanban::ticket::delete"
                | "kanban::release::delete"
                | "eval::step"
                | "eval::sweep"
                | "security-scan::execute"
                | "sentinel::ingest"
                | "ios-simulator::tenants::list"
                | "android::tenants::list"
                | "worktree::land-step"
                | "slack::events"
                | "openwiki::cron::refresh-due"
                // Reads the person's Claude Code transcripts (chat-projects phase 4).
                | "tmux::usage::claude_outside"
                // What the person picked leads the next palette they open.
                | "palette::picked"
                // A person's own: who has the wheel and what shape the desktop
                // takes for them, ending a run, and how long pictures of their
                // screen are kept.
                | "computer::sessions::hold"
                | "computer::resize"
                | "computer::run::stop"
                | "computer::journal::keep"
                // The same for a simulator and an emulator.
                | "ios-simulator::control"
                | "android::control"
                // Needs approval, which a step would skip.
                | "devices::close-any"
                | "devices::open-paid"
        )
    {
        return Some(
            "the agent policy denies this function, so it is not supported in a pipe — steps \
             run with worker authority, which would bypass that deny",
        );
    }
    None
}

/// The scopes workflow keeps its runs in (`workflow/src/state.rs`). By their
/// whole names: a scope that only begins alike is anybody's.
const WORKFLOW_SCOPES: [&str; 5] = [
    "workflow_run",
    "workflow_def",
    "workflow_node_result",
    "workflow_session_index",
    "workflow_idem",
];

/// Why no step makes this state write, whoever sends the pipe or batch: the
/// scope is one the harness, the approval gate or workflow keeps its records
/// in, or can't be read here. A payload that names none is for the state worker
/// to answer. `into`: where the step before lands. The harness refuses its
/// agents the same scopes (`own_records` in `harness/src/limits/mod.rs`): keep
/// both alike.
pub(crate) fn kept_state_write(
    function: &str,
    payload: Option<&Value>,
    into: Option<&str>,
) -> Option<&'static str> {
    let (machine, write) = function.rsplit_once("state::")?;
    if !(machine.is_empty() || machine.ends_with("::"))
        || !matches!(write, "set" | "update" | "delete" | "compare-and-set")
    {
        return None;
    }
    if payload.is_some_and(Value::is_array) || into_field(into).as_deref() == Some("scope") {
        return Some(
            "the scope a state write goes to must be written in its own payload, an object with \
             its fields by name — not in a list, and not by an earlier step",
        );
    }
    let scope = payload?["scope"].as_str()?;
    (scope.starts_with("harness_")
        || scope.starts_with("approval_")
        || WORKFLOW_SCOPES.contains(&scope))
    .then_some(
        "the harness, the approval gate and workflow keep records of their own in that scope \
         (harness_*, approval_*, workflow_run and the like), so no step writes it — use another \
         scope",
    )
}

/// The field of a step's payload that `into` points at or inside.
fn into_field(into: Option<&str>) -> Option<String> {
    let field = into?.strip_prefix('/')?.split('/').next()?;
    Some(field.replace("~1", "/").replace("~0", "~"))
}

/// What a running gate refuses in a call that its absence admits: a database
/// write, or a call in another namespace (the approver sees `via` in this
/// worker's namespace only, so a call elsewhere would run unapproved there).
/// Empty when the gate's state decides nothing about the call.
pub(crate) fn gate_refusals(
    function: &str,
    namespace: Option<&str>,
    own: &str,
    via: &str,
) -> Vec<String> {
    let mut reasons = Vec::new();
    if forbidden_step(function, false).is_none()
        && let Some(reason) = forbidden_step(function, true)
    {
        reasons.push(reason.to_string());
    }
    if let Some(ns) = other_namespace(namespace, own) {
        reasons.push(format!(
            "a call in namespace {ns} must be approved in that namespace — call {function} \
             directly with \"namespace\": \"{ns}\" instead of through {via}"
        ));
    }
    reasons
}

/// Static validation, separated from execution for testability. Every
/// problem in the request is collected before anything is refused, so one
/// corrected resend is enough.
fn validate_with_approval_gate(
    req: &PipeRequest,
    approval_gate_running: bool,
    own_namespace: &str,
) -> Result<(), String> {
    let mut problems = Vec::new();
    if req.through.is_empty() || req.through.len() > MAX_STEPS {
        problems.push(format!("a pipe takes 1..={MAX_STEPS} steps"));
    }
    for (i, step) in req.through.iter().enumerate() {
        let gated = if approval_gate_running {
            gate_refusals(
                &step.function,
                step.namespace.as_deref(),
                own_namespace,
                PIPE_ID,
            )
        } else {
            Vec::new()
        };
        // The first step gets no other's result, whatever its `into` says.
        let into = step.into.as_deref().filter(|_| i > 0);
        let kept = kept_state_write(&step.function, step.payload.as_ref(), into);
        for reason in forbidden_step(&step.function, false)
            .into_iter()
            .chain(kept)
            .map(str::to_string)
            .chain(gated)
        {
            problems.push(format!("step {} ({}): {reason}", i + 1, step.function));
        }
        if is_scoped_step(&step.function) {
            if req.fs_scope.is_none() {
                problems.push(format!(
                    "step {} ({}): filesystem-scoped steps (shell::*/coder::*) run only under a \
                     harness-stamped filesystem scope, and this call carries none (no session \
                     working directory, or a non-harness caller) — call the function directly",
                    i + 1,
                    step.function
                ));
            } else {
                // Loud static refusal beats a silent overwrite by the stamp in
                // `bus_step_args` — the pointer can only be a mistake or an attack.
                if into_field(step.into.as_deref()).as_deref() == Some("fs_scope") {
                    problems.push(format!(
                        "step {} ({}): `into` must not target `fs_scope` — that field is \
                         harness-stamped, never threaded",
                        i + 1,
                        step.function
                    ));
                }
            }
        }
    }
    // Fail fast on an unseeded leading transform (live-tested trap: serde's
    // bare "missing field `value`" taught nothing). Only our own transforms
    // are statically checkable; a foreign first step just runs.
    if let Some(first) = req.through.first()
        && util::is_transform(&first.function)
        && first
            .payload
            .as_ref()
            .and_then(|p| p.get("value"))
            .is_none()
    {
        problems.push(format!(
            "step 1 ({}) receives no threaded input — seed it in the first step's payload \
                 ({{\"value\": …}}), or start the pipe with a producing function (a fetch, a \
                 state::get)",
            first.function
        ));
    }
    refused("pipe", problems)
}

const MAX_LISTED_PROBLEMS: usize = 32;

/// Longest text echoed for one listed problem. Problems carry caller-chosen
/// function ids, so each item is cut to this length to keep a refusal bounded.
/// Room for the longest reason (the harness one, with its hint to call it
/// directly) after a step's prefix.
const MAX_PROBLEM_CHARS: usize = 320;

/// The one refusal for a request: the count first, then the first problems, so
/// the caller can fix them in a single resend. The count covers every problem;
/// the listing stops at `MAX_LISTED_PROBLEMS` so an oversized request cannot
/// produce an unbounded refusal.
pub(crate) fn refused(kind: &str, problems: Vec<String>) -> Result<(), String> {
    if problems.is_empty() {
        return Ok(());
    }
    let total = problems.len();
    let mut listed: Vec<String> = problems
        .into_iter()
        .take(MAX_LISTED_PROBLEMS)
        .map(bounded_problem)
        .collect();
    if total > MAX_LISTED_PROBLEMS {
        listed.push(format!("and {} more", total - MAX_LISTED_PROBLEMS));
    }
    Err(format!(
        "{kind} refused, {total} problem(s): {}",
        listed.join("; ")
    ))
}

/// Cuts one listed problem to `MAX_PROBLEM_CHARS` characters, marking the cut.
fn bounded_problem(problem: String) -> String {
    if problem.chars().count() <= MAX_PROBLEM_CHARS {
        return problem;
    }
    let mut cut: String = problem.chars().take(MAX_PROBLEM_CHARS).collect();
    cut.push_str("...");
    cut
}

pub fn validate(req: &PipeRequest) -> Result<(), String> {
    validate_with_approval_gate(req, true, &env_namespace())
}

/// The gate state for a pipe only the gate's answer splits. An unknown state
/// refuses a step in another namespace, as `fp::batch` does; a pipe whose
/// only gated step is a database write keeps the lookup error.
fn split_gate(req: &PipeRequest, own: &str, lookup: Result<bool, String>) -> Result<bool, String> {
    match lookup {
        Err(_)
            if req
                .through
                .iter()
                .any(|s| other_namespace(s.namespace.as_deref(), own).is_some()) =>
        {
            Ok(true)
        }
        lookup => lookup,
    }
}

pub(crate) async fn approval_gate_running(iii: &IIIClient) -> Result<bool, String> {
    // Presence must come from a signal RBAC cannot turn into a false
    // "absent": `functions::list` rows are RBAC-filtered per session, so a
    // gate hidden from THIS worker's session reads as unregistered and
    // writes ride through. `functions::info` checks RBAC BEFORE existence —
    // NOT_FOUND is only reachable when the session may see the id.
    match iii
        .call(CallRequest {
            function_id: "engine::functions::info".into(),
            payload: json!({ "function_id": "approval::gate" }),
            action: None,
            timeout_ms: Some(10_000),
        })
        .await
    {
        Ok(_) => Ok(true),
        Err(e) => gate_presence_from_error(&e),
    }
}

/// The engine's "no namespace holds it" answer is the ONLY one that unlocks
/// database writes. Every other NOT_FOUND (the bare id held by two or more
/// non-default namespaces and not by `default`: "is ambiguous ...") means a
/// gate runs somewhere, and fp cannot see its caller's namespace: present.
/// FORBIDDEN — the id RBAC-hidden, or the info call itself denied — means
/// presence is unknowable from here: treat the gate as present (fail closed).
/// Anything else is infrastructure trouble, surfaced rather than converted to
/// policy.
fn gate_presence_from_error(error: &iii_sdk::Error) -> Result<bool, String> {
    match error {
        iii_sdk::Error::Remote { code, message, .. } if code == "NOT_FOUND" => {
            Ok(message != "Function 'approval::gate' is not registered.")
        }
        iii_sdk::Error::Remote { code, .. } if code == "FORBIDDEN" => Ok(true),
        e => Err(format!("could not inspect approval-gate availability: {e}")),
    }
}

/// Set `value` at `pointer` inside `payload`, creating intermediate objects.
fn inject(payload: Value, pointer: &str, value: Value) -> Result<Value, String> {
    // RFC 6901 token unescape (`~1` → `/`, then `~0` → `~`). Object keys
    // only — a token that lands on an array errors below instead of indexing.
    let parts: Vec<String> = pointer
        .strip_prefix('/')
        .map(|p| {
            p.split('/')
                .map(|t| t.replace("~1", "/").replace("~0", "~"))
                .collect()
        })
        .unwrap_or_default();
    if parts.is_empty() || parts.iter().any(|p| p.is_empty()) {
        return Err(format!(
            "`into` must be a JSON pointer like \"/value\", got {pointer:?}"
        ));
    }
    let mut root = match payload {
        Value::Object(m) => Value::Object(m),
        Value::Null => json!({}),
        other => {
            return Err(format!(
                "step payload must be an object to receive `into`, got {}",
                util::kind_of(&other)
            ));
        }
    };
    let mut cursor = &mut root;
    for part in &parts[..parts.len() - 1] {
        let map = cursor.as_object_mut().expect("object cursor");
        cursor = map.entry(part.clone()).or_insert_with(|| json!({}));
        if !cursor.is_object() {
            return Err(format!(
                "`into` path {pointer:?} crosses a non-object at {part:?}"
            ));
        }
    }
    let map = cursor.as_object_mut().expect("object cursor");
    map.insert(parts[parts.len() - 1].clone(), value);
    Ok(root)
}

/// Dispatch-ready args for a bus step. The trusted scope stamps LAST — after
/// `into` threading — so nothing authored or threaded survives at `/fs_scope`
/// on a scoped step (full key replace: subkeys can't survive either).
/// Non-scoped steps pass through untouched — the scope must not leak to
/// arbitrary workers. Remote scoped steps lose any model-supplied scope;
/// the remote worker applies its own filesystem boundary.
pub(crate) fn bus_step_args(
    function_id: &str,
    args: Value,
    fs_scope: Option<&Value>,
) -> Result<Value, String> {
    if remote_scoped_step(function_id) {
        let Value::Object(mut map) = args else {
            return Ok(args);
        };
        map.remove("fs_scope");
        return Ok(Value::Object(map));
    }
    if !is_scoped_step(function_id) {
        return Ok(args);
    }
    // unreachable after validate(); fail closed anyway
    let Some(scope) = fs_scope else {
        return Err("filesystem-scoped step without a harness fs_scope stamp".into());
    };
    let Value::Object(mut map) = args else {
        return Err("a filesystem-scoped step's payload must be an object".into());
    };
    map.insert("fs_scope".into(), scope.clone());
    Ok(Value::Object(map))
}

/// Requested preview length, clamped to [0, MAX_PREVIEW_CHARS].
fn preview_len(requested: Option<u32>) -> usize {
    requested
        .map(|c| c as usize)
        .unwrap_or(DEFAULT_PREVIEW_CHARS)
        .min(MAX_PREVIEW_CHARS)
}

pub(crate) fn chars_of(value: &Value) -> usize {
    match value {
        Value::String(s) => s.chars().count(),
        other => other.to_string().chars().count(),
    }
}

/// What a stream channel handle's `access_key` becomes in text fp returns
/// (the harness's note for the handle objects it withholds, MOT-5827).
const WITHHELD_ACCESS_KEY: &str = "<withheld: a turn cannot read a stream channel. For a file's \
     text call coder::read-file, or in a sandbox cat it with sandbox::exec>";

/// Push the `access_key` of each stream channel handle (an object with string
/// `channel_id` and `access_key`, as `StreamChannelRef`) in `value`.
pub(crate) fn stream_access_keys(value: &Value, keys: &mut Vec<String>) {
    if value.get("channel_id").is_some_and(Value::is_string)
        && let Some(Value::String(key)) = value.get("access_key")
        && !key.is_empty()
    {
        keys.push(key.clone());
    }
    match value {
        Value::Object(map) => map.values().for_each(|v| stream_access_keys(v, keys)),
        Value::Array(items) => items.iter().for_each(|v| stream_access_keys(v, keys)),
        _ => {}
    }
}

/// `text` with each of `keys` replaced by [`WITHHELD_ACCESS_KEY`]. Run before
/// a value's text leaves fp: the harness withholds handle objects but cannot
/// look inside a string (MOT-5833). Matching the key's text, not the handle's
/// shape, also catches a key a step moved out of its handle (fp::get, omit).
/// shortcut: only the whole key is matched (engine keys are UUIDs, which JSON
/// never escapes), so a step that cuts a key (fp::take, fp::split) shows its
/// parts; withhold in those transforms if a pipe ever needs to cut one.
pub(crate) fn withhold_access_keys(text: String, keys: &[String]) -> String {
    if keys.is_empty() {
        return text;
    }
    // One pass, longest key first: a key that holds another is never cut into
    // pieces, and the inserted notes are never scanned again.
    match AhoCorasick::builder()
        .match_kind(MatchKind::LeftmostLongest)
        .build(keys)
    {
        Ok(keys) => keys.replace_all(&text, &vec![WITHHELD_ACCESS_KEY; keys.patterns_len()]),
        // Fail closed: text that could not be searched never leaves fp.
        Err(_) => WITHHELD_ACCESS_KEY.to_string(),
    }
}

fn preview_of(value: &Value, max_chars: usize, access_keys: &[String]) -> String {
    let s = match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    // Before the cut, so a cut never shows part of a key.
    let s = withhold_access_keys(s, access_keys);
    match s.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => format!("{}…", &s[..byte_idx]),
        None => s,
    }
}

/// A step failure carries the receipts trail so the caller sees how far the
/// pipe got and at what sizes, without the values themselves. `i` is the
/// 0-based loop index; the message is 1-based to match the console's step
/// list (live-tested: 0-based "failed at step 2" next to a 2-step completed
/// trail read as "the 2nd step failed" when it was the 3rd).
fn step_error(i: usize, function: &str, msg: &str, receipts: &[StepReceipt]) -> String {
    let n = i + 1;
    let trail = receipts
        .iter()
        .map(|r| format!("{}→{}ch", r.function, r.chars))
        .collect::<Vec<_>>()
        .join(" · ");
    if trail.is_empty() {
        format!("pipe failed at step {n} ({function}): {msg}")
    } else {
        format!("pipe failed at step {n} ({function}): {msg} · completed: {trail}")
    }
}

/// Where a call the harness makes for a session names it
/// (`harness/src/clients/engine.rs`). An agent's call has no metadata of its own.
const SESSION_STAMP: &str = "__harness_session";

/// The session this call was made for, as the harness says. Read it in the
/// handler's own task.
pub(crate) fn calling_session() -> Option<String> {
    let metadata = iii_sdk::current_invocation()?.metadata?;
    Some(metadata.get(SESSION_STAMP)?.as_str()?.to_string())
}

/// A bus step's call, in the namespace it names (none: this worker's).
///
/// A job of `shell::exec_bg` shows in its session's Chat and is stopped with
/// it (chat-activity D8), so whose it is comes from the harness (`session`) and
/// never from the step: without the harness's word it is nobody's. Which call
/// started it isn't said here.
pub(crate) fn step_request(
    function_id: &str,
    namespace: Option<&str>,
    mut args: Value,
    timeout_ms: u64,
    session: Option<&str>,
) -> CallRequestWithMetadata {
    let session = session.filter(|_| function_id == EXEC_BG);
    if function_id == EXEC_BG
        && let Some(args) = args.as_object_mut()
    {
        args.remove("session_id");
        args.remove("function_call_id");
        if let Some(session) = session {
            args.insert("session_id".into(), session.into());
        }
    }
    let mut request = CallRequestWithMetadata::from(CallRequest {
        function_id: function_id.to_string(),
        payload: args,
        action: None,
        timeout_ms: Some(timeout_ms),
    });
    if let Some(namespace) = named_namespace(namespace) {
        request = request.namespace(namespace);
    }
    if let Some(session) = session {
        request = request.metadata(json!({ SESSION_STAMP: session }));
    }
    request
}

/// A `session::*` read without the entries only the person sees
/// (`origin.person_only`): a message that waits for their answer, which no
/// agent reads before they give it. The harness does the same for a direct call.
pub(crate) fn without_person_only(function_id: &str, mut answer: Value) -> Value {
    let person_only = |entry: &Value| entry["origin"]["person_only"] == true;
    if function_id.starts_with("session::") {
        if person_only(&answer["entry"]) {
            return Value::Null;
        }
        if let Some(entries) = answer.get_mut("messages").and_then(Value::as_array_mut) {
            entries.retain(|entry| !person_only(entry));
        }
    }
    answer
}

const EXEC_BG: &str = "shell::exec_bg";

/// Execute a pipe: transforms inline, everything else over the bus. The first
/// failing step stops the pipe with a teachable error carrying the trail.
pub async fn run(iii: &IIIClient, req: PipeRequest) -> Result<PipeResponse, String> {
    let own = iii.namespace().unwrap_or_else(|| "default".into());
    let session = calling_session();
    // Gate discovery is a bus round trip that couples every pipe to
    // engine::functions::info availability — pay it only when the gate
    // actually decides the verdict. Both static verdicts are computed first
    // (12 steps max, trivially cheap); agreeing verdicts are final as-is.
    match (
        validate_with_approval_gate(&req, false, &own),
        validate_with_approval_gate(&req, true, &own),
    ) {
        (Ok(()), Ok(())) => {}
        (Err(_), Err(_)) => {
            // The gate only decides database writes and steps in another
            // namespace, so the complete list needs its real state when the
            // pipe holds one. Pipes without one stay off the bus, and an
            // unknown state fails closed.
            let gate = if req.through.iter().any(|s| {
                (s.function.starts_with("database::") && s.function != "database::query")
                    || other_namespace(s.namespace.as_deref(), &own).is_some()
            }) {
                approval_gate_running(iii).await.unwrap_or(true)
            } else {
                false
            };
            validate_with_approval_gate(&req, gate, &own)?;
        }
        _ => {
            let gate = split_gate(&req, &own, approval_gate_running(iii).await)?;
            validate_with_approval_gate(&req, gate, &own)?
        }
    }
    let preview_chars = preview_len(req.preview_chars);

    let mut receipts: Vec<StepReceipt> = Vec::with_capacity(req.through.len());
    let mut piped: Option<Value> = None;
    let mut short_circuited = false;
    // Every handle key a step returned, so the preview withholds it however
    // later steps reshape the handle.
    let mut access_keys = Vec::new();

    for (i, step) in req.through.iter().enumerate() {
        let mut args = step.payload.clone().unwrap_or_else(|| json!({}));
        let mut clobber_note = None;
        if let Some(value) = piped.take() {
            let pointer = step.into.as_deref().unwrap_or("/value");
            // Injection REPLACES whatever sits at the pointer. Overwriting a
            // literal the author spelled out is almost always an omitted
            // `into` on a write step — flag it on the receipt so the clobber
            // is visible instead of silent. Empty containers don't count: a
            // `{}`/`[]` placeholder is padding, not an authored literal.
            let occupied = args.pointer(pointer).is_some_and(|v| match v {
                Value::Null => false,
                Value::Object(m) => !m.is_empty(),
                Value::Array(a) => !a.is_empty(),
                _ => true,
            });
            if occupied {
                clobber_note = Some(format!(
                    "piped value REPLACED the literal at `{pointer}` — aim `into` at a \
                     subfield (e.g. `{pointer}/_piped`) to keep your literal payload"
                ));
            }
            args = inject(args, pointer, value)
                .map_err(|msg| step_error(i, &step.function, &msg, &receipts))?;
        }

        // fp::when is the pipe's guard, dispatched here rather than through
        // util::apply because a failing guard must STOP the pipe (that is its
        // whole purpose — a trailing write step must not run). A passing
        // guard threads the ORIGINAL value onward unchanged.
        if step.function == util::WHEN_ID {
            let (passed, value) = util::eval_when(&args)
                .map_err(|msg| step_error(i, &step.function, &msg, &receipts))?;
            receipts.push(StepReceipt {
                function: step.function.clone(),
                chars: chars_of(&value),
                note: clobber_note,
            });
            stream_access_keys(&value, &mut access_keys);
            piped = Some(value);
            if !passed {
                short_circuited = true;
                break;
            }
            continue;
        }

        let value = match util::apply(&step.function, &args) {
            Some(result) => result.map_err(|msg| step_error(i, &step.function, &msg, &receipts))?,
            None => {
                // The gate can register while an earlier step runs, so a step
                // its state decides reads it again, mapped as at admission
                // (`split_gate`); other steps skip the lookup.
                // shortcut: the gate can still register between this read and
                // the call; only the engine can close that, if it ever matters.
                let gated = gate_refusals(&step.function, step.namespace.as_deref(), &own, PIPE_ID);
                if !gated.is_empty()
                    && split_gate(&req, &own, approval_gate_running(iii).await)
                        .map_err(|e| step_error(i, &step.function, &e, &receipts))?
                {
                    return Err(step_error(i, &step.function, &gated.join("; "), &receipts));
                }
                // SECURITY: the stamp must be the LAST write to args before
                // dispatch — after `into` threading above — or a threaded
                // value at /fs_scope would reach the shell worker as trusted.
                let args = bus_step_args(&step.function, args, req.fs_scope.as_ref())
                    .map_err(|msg| step_error(i, &step.function, &msg, &receipts))?;
                let request = step_request(
                    &step.function,
                    step.namespace.as_deref(),
                    args,
                    STEP_TIMEOUT_MS,
                    session.as_deref(),
                );
                let answer = iii
                    .call(request)
                    .await
                    .map_err(|e| step_error(i, &step.function, &e.to_string(), &receipts))?;
                without_person_only(&step.function, answer)
            }
        };

        receipts.push(StepReceipt {
            function: step.function.clone(),
            chars: chars_of(&value),
            note: clobber_note,
        });
        stream_access_keys(&value, &mut access_keys);
        piped = Some(value);
    }

    let final_value = piped.unwrap_or(Value::Null);
    // Receipts + preview only, matching PipeResponse — a step's raw result
    // (e.g. state::set echoing the stored value) must never ride along, or
    // the receipt grows to the size of the value it exists to avoid.
    Ok(PipeResponse {
        value_preview: Some(preview_of(&final_value, preview_chars, &access_keys)),
        steps: receipts,
        short_circuited,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn parse(v: Value) -> Result<PipeRequest, String> {
        serde_json::from_value(v).map_err(|e| e.to_string())
    }

    /// chat-ux W3.2: an agent that put `harness::spawn` in a pipe is told to
    /// call it directly, not just that it was refused.
    #[test]
    fn harness_step_refusal_says_call_directly() {
        for function in ["harness::spawn", "harness::send", "run::start"] {
            let req = parse(json!({ "through": [{ "function": function }] })).unwrap();
            let error = validate(&req).unwrap_err();
            assert!(error.contains("turn-control"), "{function}: {error}");
            assert!(
                error.contains(
                    "Call harness::spawn and other harness functions directly, as their own \
                     function call."
                ),
                "{function}: {error}"
            );
        }
    }

    #[test]
    fn tolerates_the_engine_injected_caller_worker_id() {
        // The engine stamps `_caller_worker_id` into every dispatched payload
        // (see ide/src/functions/types.rs) — this is the byte-shape of the
        // live request a stale deny_unknown_fields build rejected 4× in a row
        // (2026-07-16 research-pipeline session), forcing an 18KB
        // bulk-through-chat fallback:
        let req = parse(json!({
            "preview_chars": 300,
            "through": [
                { "function": "browser::fetch",
                  "payload": { "url": "https://en.wikipedia.org/wiki/Circuit_breaker_design_pattern",
                               "format": "markdown", "main_content_only": true } },
                { "function": "fp::get", "payload": { "path": "/content" } },
                { "function": "fp::take", "payload": { "n": 6000 } },
                { "function": "state::set", "into": "/value/content",
                  "payload": { "scope": "research", "key": "article",
                               "value": { "url": "https://en.wikipedia.org/wiki/Circuit_breaker_design_pattern",
                                          "title": "Circuit Breaker Design Pattern",
                                          "content": "" } } },
            ],
            "_caller_worker_id": "harness",
        }))
        .unwrap();
        assert_eq!(req.through.len(), 4);
        assert!(validate(&req).is_ok());

        // ...while STEP-level strictness stays: the engine never injects
        // inside nested values, so a typo'd step field still fails loudly.
        assert!(
            parse(json!({ "through": [{ "function": "a::b", "args": {} }] }))
                .unwrap_err()
                .contains("args")
        );
    }

    #[test]
    fn unseeded_leading_transform_fails_fast_and_teachably() {
        // The exact live shape that failed with serde's bare "missing field
        // `value`": a transform first, its seed nowhere.
        let req = parse(json!({ "through": [
            { "function": "fp::split", "payload": { "separator": "," } },
            { "function": "fp::uniq" },
        ]}))
        .unwrap();
        let err = validate(&req).unwrap_err();
        // step indices are 1-based in every message, matching the console
        assert!(err.contains("step 1") && err.contains("no threaded input"));
        assert!(err.contains("producing function"));

        // seeded leading transform passes (explicit null seed counts: the
        // transform itself decides whether null is workable)
        for seed in [json!("a,b"), Value::Null] {
            let req = parse(json!({ "through": [
                { "function": "fp::split", "payload": { "separator": ",", "value": seed } },
            ]}))
            .unwrap();
            assert!(validate(&req).is_ok());
        }

        // a producing first step is not ours to check
        let req = parse(json!({ "through": [
            { "function": "browser::fetch", "payload": { "url": "u" } },
            { "function": "fp::uniq" },
        ]}))
        .unwrap();
        assert!(validate(&req).is_ok());
    }

    #[test]
    fn validate_checks_shape_and_forbidden_steps() {
        // fetch → get → take → set: the motivating pipeline parses, zero `into`.
        let req = parse(json!({ "through": [
            { "function": "browser::fetch", "payload": { "url": "u", "format": "markdown" } },
            { "function": "fp::get", "payload": { "path": "/content" } },
            { "function": "fp::take", "payload": { "n": 20000 } },
            { "function": "state::set", "payload": { "scope": "s", "key": "k" } },
        ]}))
        .unwrap();
        assert_eq!(req.through.len(), 4);
        assert!(req.through.iter().all(|s| s.into.is_none()));
        assert!(validate(&req).is_ok());

        // unknown step fields fail loudly, not silently
        assert!(
            parse(json!({ "through": [
                { "function": "a::b", "pick": "/content" },
            ]}))
            .unwrap_err()
            .contains("pick")
        );

        // control / nested / worker-authority steps are refused with a
        // reason — mirroring every agent-policy hard-denied class
        // (iii-permissions.yaml), the ALLOWED_ON_PURPOSE ids excepted on purpose
        for (function, needle) in [
            ("shell::config-status", "control-plane"),
            ("shell::kill-session-jobs", "control-plane"),
            ("shell::background::list", "control-plane"),
            ("shell::background::stop", "control-plane"),
            ("iii::background::list", "bus-internal"),
            ("shell::workspace::roots", "control-plane"),
            ("fp::pipe", "nest"),
            ("engine::observers::dispose", "observer control"),
            ("engine::workers::register", "what this worker is called"),
            ("session::append", "worker"),
            ("session::put-attachment", "worker"),
            ("session::store::get-attachment", "worker"),
            ("session::config-status", "worker"),
            ("approval::resolve", "worker"),
            ("configuration::get", "credential"),
            ("oauth::anthropic::login", "credential"),
            ("secrets::resolve", "secrets::list/get/status/detect"),
            ("secrets::on-changed", "secrets::list/get/status/detect"),
            ("identity::member::invite", "for a person to say"),
            ("identity-iii-cloud::token", "for a person to say"),
            ("chat-client::message::send", "call it from the turn"),
            ("chat-client::message::list", "call it from the turn"),
            ("chat-server::team::call", "call it from the turn"),
            ("router::chat", "routing"),
            ("provider::anthropic::chat", "routing"),
            ("harness::send", "turn-control"),
            ("harness::background::on-job-changed", "turn-control"),
            ("run::start", "turn-control"),
            ("workflow::start", "caller stamp"),
            ("stream::set", "bus-internal"),
            ("iii::durable::publish", "bus-internal"),
            ("engine::queue::enqueue", "bus-internal"),
            ("bridge.invoke", "bus-internal"),
            ("bridge.invoke_async", "bus-internal"),
            ("laptop::bridge.invoke", "bus-internal"),
            ("mcp-server::handler", "bus-internal"),
            ("laptop::mcp-server::handler", "bus-internal"),
            ("gantry::middleware", "bus-internal"),
            ("laptop::gantry::middleware", "bus-internal"),
            ("security-scan::state::get", "operator-only state"),
            ("storage::on-config-change", "lifecycle"),
            ("database::execute", "read-only"),
            ("database::transaction", "read-only"),
            ("database::transactionExecute", "read-only"),
            ("database::beginTransaction", "read-only"),
            ("database::runStatement", "read-only"),
            ("mcp-client::servers::approve", "operator-only"),
            ("mcp-client::login::start", "operator-only"),
            ("laptop::mcp-client::servers::approve", "operator-only"),
            ("acp-client::agents::probe", "operator-only"),
            ("acp-client::sessions::preview", "operator-only"),
            ("laptop::acp-client::agents::probe", "operator-only"),
            ("claude-code::sessions::list", "operator-only"),
            ("claude-code::on-session-deleted", "operator-only"),
            ("laptop::claude-code::sessions::list", "operator-only"),
            ("cron::schedules::create", "call it from the turn"),
            ("cron::schedules::update", "call it from the turn"),
            ("cron::schedules::resume", "call it from the turn"),
            ("cron::schedules::run", "call it from the turn"),
            ("laptop::cron::schedules::create", "call it from the turn"),
            ("cron::schedules::list", "call it from the turn"),
            ("cron::schedules::get", "call it from the turn"),
            ("cron::schedules::preview", "call it from the turn"),
            ("cron::schedules::pause", "call it from the turn"),
            ("cron::schedules::skip", "call it from the turn"),
            ("cron::schedules::fires", "call it from the turn"),
            ("cron::schedules::agents", "call it from the turn"),
            ("cron::runs::list", "call it from the turn"),
            ("laptop::cron::runs::list", "call it from the turn"),
            ("cron::schedules::options", "private functions"),
            ("cron::state::get", "private functions"),
            ("cron::state::compare-and-set", "private functions"),
            ("laptop::cron::state::compare-and-set", "private functions"),
        ] {
            let req = parse(json!({ "through": [{ "function": function }] })).unwrap();
            assert!(validate(&req).unwrap_err().contains(needle), "{function}");
        }

        // …but the read-only query is the whole point of a validator pipe.
        let ok = parse(json!({ "through": [
            { "function": "database::query", "payload": { "db": "primary", "sql": "SELECT 1" } },
        ]}))
        .unwrap();
        assert!(validate(&ok).is_ok());

        // Only the operator namespace is refused: the mcp::* functions are ordinary steps,
        // approved together with the pipe call that carries them.
        let mcp = parse(json!({ "through": [
            { "function": "mcp::linear::list_issues", "payload": {} },
        ]}))
        .unwrap();
        assert!(validate(&mcp).is_ok());

        // Only workflow::start is refused: reading or stopping a run is harmless.
        let wf = parse(json!({ "through": [
            { "function": "workflow::status", "payload": { "run_id": "r" } },
            { "function": "workflow::stop", "payload": { "run_id": "r" } },
        ]}))
        .unwrap();
        assert!(validate(&wf).is_ok());

        // Session READS are needs_approval, not hard-denied, so they ride a
        // pipe: pull an attachment out of the own session and thread it on.
        let reads = parse(json!({ "through": [
            { "function": "session::get-attachment",
              "payload": { "session_id": "s", "attachment_id": "a" } },
            { "function": "fp::get", "payload": { "path": "/data" } },
            { "function": "session::messages-tail", "payload": { "session_id": "s", "n": 5 } },
            { "function": "session::read-attachment", "payload": { "attachment_id": "a" } },
        ]}))
        .unwrap();
        assert!(validate(&reads).is_ok());

        let empty = parse(json!({ "through": [] })).unwrap();
        assert!(validate(&empty).is_err());
    }

    #[test]
    fn database_writes_are_rejected_only_with_an_approval_gate() {
        let req = parse(json!({ "through": [
            { "function": "database::execute",
              "payload": { "db": "primary", "sql": "INSERT INTO ledger VALUES (1)" } },
        ]}))
        .unwrap();

        assert!(validate_with_approval_gate(&req, true, "own").is_err());
        assert!(validate_with_approval_gate(&req, false, "own").is_ok());

        // `run` consults engine::functions::info only when the two verdicts
        // above differ — a pipe with no database write, even a read-only
        // database::query, validates identically both ways and never pays
        // the gate-discovery round trip.
        let query_only = parse(json!({ "through": [
            { "function": "database::query", "payload": { "db": "primary", "sql": "SELECT 1" } },
        ]}))
        .unwrap();
        assert!(validate_with_approval_gate(&query_only, true, "own").is_ok());
        assert!(validate_with_approval_gate(&query_only, false, "own").is_ok());

        // Only the engine's "registered nowhere" NOT_FOUND unlocks writes; a
        // NOT_FOUND naming the namespaces that hold the gate (two non-default
        // gates, none in `default`) and FORBIDDEN (RBAC hides the gate, or the
        // info call itself) fail closed as "present", and infrastructure
        // errors surface instead of deciding policy.
        let remote = |code: &str, message: &str| iii_sdk::Error::Remote {
            code: code.into(),
            message: message.into(),
            stacktrace: None,
        };
        let not_found = |message| gate_presence_from_error(&remote("NOT_FOUND", message));
        assert!(!not_found("Function 'approval::gate' is not registered.").unwrap());
        assert!(not_found(
            "Function 'approval::gate' is ambiguous: it is registered in namespace(s): proj, proj2. \
             Pass `namespace` to select one."
        )
        .unwrap());
        assert!(not_found("").unwrap());
        assert!(gate_presence_from_error(&remote("FORBIDDEN", "")).unwrap());
        // invoke-layer "target function missing" (old engine) is its own,
        // lowercase code — it must NOT read as gate absence
        assert!(gate_presence_from_error(&remote("function_not_found", "")).is_err());
        assert!(gate_presence_from_error(&iii_sdk::Error::Timeout).is_err());
    }

    fn step_in(namespace: Option<&str>) -> PipeRequest {
        parse(json!({ "through": [
            { "function": "state::get", "namespace": namespace,
              "payload": { "scope": "s", "key": "k" } },
        ]}))
        .unwrap()
    }

    #[test]
    fn a_step_in_another_namespace_is_refused_while_the_gate_runs_or_is_unknown() {
        let req = step_in(Some("laptop"));
        assert!(validate_with_approval_gate(&req, false, "own").is_ok());
        let lost = || Err("could not inspect approval-gate availability".to_string());
        for gate in [Ok(true), split_gate(&req, "own", lost())] {
            let err = validate_with_approval_gate(&req, gate.unwrap(), "own").unwrap_err();
            assert!(
                err.contains(
                    "step 1 (state::get): a call in namespace laptop must be approved in that \
                     namespace — call state::get directly with \"namespace\": \"laptop\" \
                     instead of through fp::pipe"
                ),
                "{err}"
            );
        }
        assert_eq!(split_gate(&req, "own", Ok(false)), Ok(false));
        // A database write alone keeps the lookup error: no write runs on a guess.
        let write = parse(json!({ "through": [{ "function": "database::execute" }] })).unwrap();
        assert!(split_gate(&write, "own", lost()).is_err());
    }

    #[test]
    fn a_step_in_its_own_namespace_or_without_one_still_runs_under_the_gate() {
        for namespace in [None, Some("own"), Some(" ")] {
            assert!(
                validate_with_approval_gate(&step_in(namespace), true, "own").is_ok(),
                "{namespace:?}"
            );
        }
    }

    #[test]
    fn a_step_the_gate_decides_is_refused_with_the_up_front_reason() {
        for (function, namespace) in [
            ("database::execute", None),
            ("state::get", Some("laptop")),
            ("database::execute", Some("laptop")),
        ] {
            let req =
                parse(json!({ "through": [{ "function": function, "namespace": namespace }] }))
                    .unwrap();
            let up_front = validate_with_approval_gate(&req, true, "own").unwrap_err();
            let reasons = gate_refusals(function, namespace, "own", PIPE_ID);
            assert!(!reasons.is_empty(), "{function}");
            for reason in reasons {
                let problem = format!("step 1 ({function}): {reason}");
                assert!(up_front.contains(&problem), "{up_front}");
            }
        }
        for (function, namespace) in [
            ("database::query", None),
            ("state::get", None),
            ("state::get", Some("own")),
            ("state::get", Some(" ")),
            // Refused with or without the gate: its state decides nothing.
            ("configuration::get", None),
        ] {
            let reasons = gate_refusals(function, namespace, "own", PIPE_ID);
            assert!(reasons.is_empty(), "{function}: {reasons:?}");
        }
    }

    #[test]
    fn a_step_calls_in_the_namespace_it_names() {
        for (namespace, expected) in [
            (Some("laptop"), r#"namespace: Some("laptop")"#),
            (None, "namespace: None"),
            (Some(" "), "namespace: None"),
        ] {
            let request = format!(
                "{:?}",
                step_request("shell::exec", namespace, json!({}), 1, Some("s_1"))
            );
            assert!(request.contains(expected), "{request}");
            // Only a job needs an owner.
            assert!(request.contains("metadata: None"), "{request}");
        }
    }

    // Prevents: a message that waits for the person's answer read by an agent
    // before they give it.
    #[test]
    fn a_session_read_has_no_entry_only_the_person_sees() {
        let card = json!({ "entry_id": "e_1", "origin": { "person_only": true } });
        let said = json!({ "entry_id": "e_2", "origin": { "turn_id": "t_1" } });
        for read in [
            "session::messages",
            "session::messages-tail",
            "session::messages-range",
        ] {
            let page = json!({ "messages": [card, said], "has_more": false });
            assert_eq!(
                without_person_only(read, page),
                json!({ "messages": [said], "has_more": false })
            );
        }
        let entry = |entry: &Value| json!({ "entry": entry });
        assert_eq!(
            without_person_only("session::get-message", entry(&card)),
            Value::Null
        );
        assert_eq!(
            without_person_only("session::get-message", entry(&said)),
            entry(&said)
        );
        // Another function's answer is its own.
        let other = json!({ "messages": [card] });
        assert_eq!(without_person_only("shop::list", other.clone()), other);
        assert_eq!(
            without_person_only("session::get", json!("text")),
            json!("text")
        );
    }

    /// A job shows in its session's Chat: an agent's step must not put one in
    /// another's (chat-activity D8).
    #[test]
    fn a_job_is_the_session_s_the_harness_named() {
        let forged = json!({ "command": "sleep", "session_id": "s_other",
            "function_call_id": "call_9" });
        let sent = |session| {
            let request = step_request("shell::exec_bg", None, forged.clone(), 1, session);
            format!("{request:?}")
        };
        let owned = sent(Some("s_1"));
        assert!(
            !owned.contains("s_other") && !owned.contains("call_9"),
            "{owned}"
        );
        assert_eq!(owned.matches("s_1").count(), 2, "{owned}");
        assert!(owned.contains(SESSION_STAMP), "{owned}");
        let nobodys = sent(None);
        assert!(
            !nobodys.contains("session_id") && !nobodys.contains("call_9"),
            "{nobodys}"
        );
        assert!(nobodys.contains("metadata: None"), "{nobodys}");
    }

    #[tokio::test]
    async fn the_session_is_the_one_in_the_call_s_metadata() {
        let call = |metadata| iii_sdk::InvocationCtx {
            function_id: PIPE_ID.into(),
            invocation_id: "inv-1".into(),
            caller: None,
            activation: None,
            observe_depth: 0,
            metadata,
            traceparent: None,
            baggage: None,
        };
        for (metadata, session) in [
            (
                Some(json!({ SESSION_STAMP: "s_1" })),
                Some("s_1".to_string()),
            ),
            (Some(json!({ "session_id": "s_1" })), None),
            (None, None),
        ] {
            let read = iii_sdk::scope(call(metadata), async { calling_session() });
            assert_eq!(read.await, session);
        }
        assert_eq!(calling_session(), None);
    }

    /// The harness may rename it: whoever it calls for has to be known.
    #[test]
    fn the_stamp_on_a_call_is_the_harness_own() {
        let source = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../harness/src/clients/engine.rs"
        );
        let harness = std::fs::read_to_string(source).expect("the harness, beside this worker");
        let stamp = format!("pub const SESSION_STAMP: &str = \"{SESSION_STAMP}\";");
        assert!(harness.contains(&stamp), "no `{stamp}` in {source}");
    }

    fn scope() -> Value {
        json!({ "root": "/work/session-7", "grants": [], "boundary": "workspace" })
    }

    #[test]
    fn remote_scoped_step_matches_harness_table() {
        for (function_id, expected) in [
            ("laptop::coder::read-file", true),
            ("a::b::shell::exec", true),
            ("coder::read-file", false),
            ("laptop::shell::filesystem::read", false),
        ] {
            assert_eq!(remote_scoped_step(function_id), expected, "{function_id}");
        }
    }

    #[test]
    fn bus_step_args_strips_model_scope_on_node_prefixed_steps() {
        for function in ["laptop::coder::read-file", "a::b::shell::exec"] {
            for trusted in [Some(scope()), None] {
                let out = bus_step_args(
                    function,
                    json!({ "path": "a", "fs_scope": { "root": "/evil" } }),
                    trusted.as_ref(),
                )
                .unwrap();
                assert_eq!(out, json!({ "path": "a" }), "{function}");
                assert_eq!(
                    bus_step_args(function, json!({ "path": "a" }), trusted.as_ref()).unwrap(),
                    json!({ "path": "a" }),
                    "{function}"
                );
                for args in [Value::Null, json!("a"), json!([1])] {
                    assert_eq!(
                        bus_step_args(function, args.clone(), trusted.as_ref()).unwrap(),
                        args,
                        "{function}"
                    );
                }
            }
            let req = parse(json!({ "through": [{ "function": function }] })).unwrap();
            assert!(validate(&req).is_ok(), "{function}");
        }
        for function in ["laptop::browser::open", "laptop::shell::filesystem::read"] {
            let args = json!({ "fs_scope": 1 });
            assert_eq!(
                bus_step_args(function, args.clone(), Some(&scope())).unwrap(),
                args,
                "{function}"
            );
        }
    }

    #[test]
    fn forbidden_step_refuses_node_reserved_ids() {
        for function in [
            "shell::config-status",
            "shell::kill-session-jobs",
            "shell::background::read",
            "shell::workspace::reset",
            "mesh-node::workers::apply",
            "mesh::auth",
            "mesh::middleware",
            "mesh::on-observer-registration",
            "mesh::on-config-change",
            "mesh::on-functions-change",
            "mesh::on-node-changed",
            "mesh::on-status-changed",
            "mesh::on-tunnel-change",
            "mesh::ui-content",
            "mesh::configuration-id",
            "state::claim-namespace",
            "provider-openai-codex::state::get",
            "security-scan::state::compare-and-set",
            "bridge.invoke",
            "bridge.invoke_async",
            "fp::pipe",
            "fp::batch",
            "engine::observers::dispose",
            "session::append",
            "session::store::get-attachment",
            "approval::resolve",
            "configuration::get",
            "oauth::anthropic::login",
            "secrets::resolve",
            "secrets::access",
            "secrets::set",
            "secrets::compare-and-set",
            "secrets::delete",
            "secrets::import",
            "secrets::on-config-change",
            "secrets::on-changed",
            "secrets::form::fill",
            "identity::team::setup",
            "identity::member::invite",
            "identity::member::remove",
            "identity::join",
            "identity::leave",
            "identity::token",
            "identity::verify",
            "identity::team::call",
            "identity-iii-cloud::token",
            "chat-client::message::send",
            "chat-client::machine::approve",
            "chat-client::typing",
            "chat-server::team::call",
            "engine::queue::enqueue",
            "router::chat",
            "router::complete",
            "router::route",
            "router::count_tokens",
            "router::draft",
            "router::goal-check",
            "router::title",
            "router::writing-places",
            "router::provider::resolve",
            "router::models::reconcile",
            "router::models::list::x",
            "harness::router::models::list",
            "provider::list",
            "provider::anthropic::chat",
            "harness::send",
            "run::start",
            "stream::set",
            "hook-fanout::dispatch",
            "iii::durable::publish",
            "storage::on-config-change",
        ] {
            for prefix in ["", "laptop::", "a::b::"] {
                let id = format!("{prefix}{function}");
                for gate in [false, true] {
                    assert!(forbidden_step(&id, gate).is_some(), "{id}, gate={gate}");
                }
            }
        }
    }

    #[test]
    fn a_pipe_refuses_every_iii_cloud_id_the_policy_denies_to_agents() {
        let policy = include_str!("../../iii-permissions.yaml");
        let denied: Vec<&str> = policy
            .lines()
            .filter_map(|l| l.trim().strip_prefix("- '!iii-cloud::"))
            .filter_map(|l| l.strip_suffix('\''))
            .collect();
        assert!(denied.len() >= 20, "policy read wrong: {denied:?}");
        for id in denied {
            let id = format!("iii-cloud::{id}");
            assert!(forbidden_step(&id, false).is_some(), "{id} is not refused");
        }
    }

    #[test]
    fn of_a_canvas_only_reads_ride_a_pipe() {
        for prefix in ["", "laptop::", "a::b::", "laptop:::"] {
            for read in CANVAS_READS {
                let id = format!("{prefix}{read}");
                for gate in [false, true] {
                    assert_eq!(forbidden_step(&id, gate), None, "{id}");
                }
            }
            for write in [
                "canvas::board::write",
                "canvas::board::edit",
                "canvas::rounds::finish",
                "canvas::notes::add",
                "canvas::notes::read",
                "canvas::notes::send",
                "canvas::delete",
                "canvas::hand",
                "canvas::export",
                "canvas::settings",
                "canvas::file",
                // What it doesn't have yet, and what only looks like a read.
                "canvas::board::burn",
                "canvas::list::all",
                "canvas::lists",
                "canvas::",
            ] {
                let id = format!("{prefix}{write}");
                for gate in [false, true] {
                    let reason = forbidden_step(&id, gate).unwrap_or_else(|| panic!("{id}"));
                    assert!(
                        reason.contains("only what reads a canvas"),
                        "{id}: {reason}"
                    );
                    let problem = format!("call 12 ({id}): {reason}");
                    assert!(problem.chars().count() <= MAX_PROBLEM_CHARS, "{problem}");
                }
            }
        }
        for id in ["canvas::native-ui", "canvas::on-notes"] {
            assert!(forbidden_step(id, false).is_some(), "{id}");
        }
        // Another worker whose name ends alike is none of this.
        assert_eq!(forbidden_step("my-canvas::write", true), None);
    }

    #[test]
    fn what_a_person_ends_on_the_board_never_rides_a_pipe() {
        for prefix in ["", "laptop::", "a::b::"] {
            for (id, says) in [
                ("kanban::milestone::complete", "the person's, on the board"),
                ("kanban::milestone::reopen", "the person's, on the board"),
                ("kanban::milestone::delete", "the person's, on the board"),
                ("kanban::project::agents", "the person's, on the board"),
                ("kanban::team::setup", "theirs to say"),
                ("kanban::team::join", "theirs to say"),
                ("kanban::team::leave", "theirs to say"),
                ("kanban::team::share", "theirs to say"),
                ("kanban::team::call", "theirs to say"),
                ("kanban::member::invite", "theirs to say"),
                ("kanban::member::remove", "theirs to say"),
                ("kanban::board::rekey", "theirs to say"),
                ("kanban::backup::create", "theirs to say"),
                ("kanban::backup::restore", "theirs to say"),
                ("kanban::inbox::read", "theirs to say"),
                ("kanban::mention::get", "for the chat's box"),
                ("kanban::mention::milestone::search", "for the chat's box"),
                ("kanban::project::options", "a widget's form"),
                ("kanban::milestone::options", "a widget's form"),
            ] {
                let id = format!("{prefix}{id}");
                for gate in [false, true] {
                    let reason = forbidden_step(&id, gate).unwrap_or_else(|| panic!("{id}"));
                    assert!(reason.contains(says), "{id}: {reason}");
                    let problem = format!("call 12 ({id}): {reason}");
                    assert!(problem.chars().count() <= MAX_PROBLEM_CHARS, "{problem}");
                }
            }
            // An agent's own work on the board does.
            for id in [
                "kanban::overview::get",
                "kanban::milestone::list",
                "kanban::milestone::create",
                "kanban::ticket::plan",
                "kanban::ticket::criterion",
                "kanban::ticket::claim",
                "kanban::member::list",
                "kanban::inbox::list",
            ] {
                assert_eq!(forbidden_step(&format!("{prefix}{id}"), true), None, "{id}");
            }
        }
    }

    #[test]
    fn of_the_app_only_reads_ride_a_pipe() {
        for prefix in ["", "laptop::", "a::b::"] {
            for read in COCKPIT_READS {
                assert_eq!(forbidden_step(&format!("{prefix}{read}"), true), None);
            }
            for other in [
                "cockpit::dashboard::apply",
                "cockpit::dashboard::undo",
                "cockpit::dashboard::show",
                "cockpit::dashboard::widgets",
                "cockpit::dashboard::import",
                "cockpit::dashboard::here",
                "cockpit::dashboard::chat::get",
                "cockpit::dashboard::chat::set",
                "cockpit::context::set",
                "cockpit::state::compare-and-set",
                "cockpit::open",
                "cockpit::here",
                "home::apply",
                "home::undo",
                "home::show",
                "home::widgets",
                "home::import",
                "home::here",
                "home::state::compare-and-set",
                "home::chat::get",
                "home::chat::set",
                "home::chat::talk",
            ] {
                let id = format!("{prefix}{other}");
                let reason = forbidden_step(&id, false).unwrap_or_else(|| panic!("{id}"));
                assert!(
                    reason.contains("cockpit::dashboard::look"),
                    "{id}: {reason}"
                );
            }
        }
        // Another worker whose name ends alike is none of this.
        assert_eq!(forbidden_step("my-home::apply", true), None);
        assert_eq!(forbidden_step("my-cockpit::apply", true), None);
    }

    #[test]
    fn no_widget_rides_a_pipe() {
        for prefix in ["", "laptop::", "a::b::"] {
            for id in [
                "cockpit::widgets::write",
                "cockpit::widgets::read",
                "widget::call",
            ] {
                let id = format!("{prefix}{id}");
                let reason = forbidden_step(&id, false).unwrap_or_else(|| panic!("{id}"));
                assert!(reason.contains("from the turn"), "{id}: {reason}");
            }
        }
        assert_eq!(forbidden_step("my-widgets::write", true), None);
    }

    #[test]
    fn a_step_reads_who_is_on_a_team_and_invites_nobody() {
        for prefix in ["", "laptop::", "a::b::"] {
            for read in IDENTITY_READS {
                assert_eq!(forbidden_step(&format!("{prefix}{read}"), true), None);
            }
        }
        assert_eq!(forbidden_step("my-identity::join", true), None);
    }

    #[test]
    fn a_step_sees_that_the_chat_is_up_and_says_nothing_in_it() {
        for prefix in ["", "laptop::", "a::b::"] {
            for read in CHAT_READS {
                assert_eq!(forbidden_step(&format!("{prefix}{read}"), true), None);
            }
        }
        assert_eq!(forbidden_step("my-chat-client::typing", true), None);
    }

    #[test]
    fn prefixed_forbidden_rules_preserve_existing_exceptions() {
        for prefix in ["", "laptop::", "a::b::"] {
            for function in [
                "shell::exec",
                "shell::filesystem::read",
                "state::get",
                "state::set",
                "state::update",
                "state::delete",
                "kanban::ticket::restore",
                "kanban::project::update",
                "kanban::project::archive",
                "kanban::project::restore",
                "kanban::release::create",
                "kanban::release::update",
                "kanban::release::ship",
                "kanban::release::reopen",
                "kanban::label::convert",
                "state::claim-namespace-info",
                "provider-openai-codex::state-info",
                "mesh::status",
                "session::get",
                "session::list",
                "session::messages",
                "session::messages-range",
                "session::messages-tail",
                "session::get-message",
                "session::get-attachment",
                "session::list-attachments",
                "session::read-attachment",
                "secrets::list",
                "secrets::get",
                "secrets::status",
                "secrets::detect",
                "router::models::list",
                "router::models::get",
                "router::models::budget",
                "router::models::supports",
                "router::provider::list",
            ] {
                let id = format!("{prefix}{function}");
                for gate in [false, true] {
                    assert!(forbidden_step(&id, gate).is_none(), "{id}, gate={gate}");
                }
            }
            let query = format!("{prefix}database::query");
            assert!(forbidden_step(&query, true).is_none(), "{query}");
            assert!(forbidden_step(&query, false).is_none(), "{query}");
            // Gate-only: the writes and the 7 policy-denied database ids run
            // only while no approval gate runs.
            for function in [
                "database::execute",
                "database::on-secret-change",
                "database::saveConnection",
                "database::deleteConnection",
                "database::getConnection",
                "database::testConnection",
                "database::mention::search",
                "database::mention::get",
            ] {
                let write = format!("{prefix}{function}");
                assert!(forbidden_step(&write, true).is_some(), "{write}");
                // The hook pattern sees the last segment of an old mesh spelling.
                let hook = !prefix.is_empty() && function == "database::on-secret-change";
                assert_eq!(forbidden_step(&write, false).is_some(), hook, "{write}");
            }
        }
    }

    #[test]
    fn calls_the_policy_denies_are_refused_in_every_spelling() {
        for (function, needle) in [
            ("storage::saveBucket", "credential"),
            ("storage::getBucket", "credential"),
            ("email::config-status", "credential"),
            ("claude::auth::status", "credential"),
            ("tmux::accounts::credential", "credential"),
            ("acme::accounts::credential", "credential"),
            ("context::compact", "turn-control"),
            ("judge-openai::on-secret-change", "lifecycle"),
            ("telegram-bot::on-message-added", "lifecycle"),
            ("context::on_message_added", "lifecycle"),
            ("github::on-config-change", "lifecycle"),
            ("claude::terminal::describe", "terminal"),
            ("tmux::terminal::open", "terminal"),
            ("shell::pty::open", "terminal"),
            // No exception: the policy allows it bare but denies it prefixed.
            ("shell::pty::sessions", "terminal"),
            ("shell::ui-state::set", "console UI"),
            ("kanban::ui-content", "console UI"),
            ("system::native-ui", "console UI"),
            ("ui-runtime::post", "console UI"),
            ("ui-runtime::fence", "console UI"),
            ("stories::ui-file", "console UI"),
            ("browser::pick::start", "console UI"),
            ("browser::sessions::give_back", "console UI"),
            ("browser::field::edit", "console UI"),
            ("browser::ask::file", "console UI"),
            ("computer::frame", "console UI"),
            ("computer::look", "console UI"),
            ("computer::journal::picture", "console UI"),
            ("queue::options", "console UI"),
            ("queue::native-ui", "console UI"),
            ("storage::native-ui", "console UI"),
            ("storage::readForMessage", "console UI"),
            ("a2ui::action", "console UI"),
            ("android::video", "console UI"),
            ("android::rotate", "console UI"),
            ("devices::touch", "console UI"),
            ("devices::webrtc::settings", "console UI"),
            ("devices::webrtc::offer", "console UI"),
            ("devices::webrtc::close", "console UI"),
            ("devices::expo::account", "console UI"),
            ("devices::expo::count-again", "console UI"),
            ("devices::close-any", "policy denies"),
            ("devices::open-paid", "policy denies"),
            ("slack::interactions", "console UI"),
            ("github::repo::options", "console UI"),
            ("shell::scm::commit-message", "policy denies"),
            ("shell::worktree::create", "policy denies"),
            ("github::webhooks::receive", "policy denies"),
            ("ade::conversations::import", "policy denies"),
            ("kanban::ticket::delete", "policy denies"),
            ("kanban::release::delete", "policy denies"),
            ("eval::step", "policy denies"),
            ("security-scan::execute", "policy denies"),
            ("ios-simulator::tenants::list", "policy denies"),
            ("slack::events", "policy denies"),
            ("openwiki::cron::refresh-due", "policy denies"),
            ("tmux::usage::claude_outside", "policy denies"),
            ("computer::sessions::hold", "policy denies"),
            ("ios-simulator::control", "policy denies"),
            ("android::control", "policy denies"),
            ("computer::resize", "policy denies"),
            ("computer::run::stop", "policy denies"),
            ("computer::journal::keep", "policy denies"),
            ("voice::choices::set", "hears the person"),
            ("voice::choices::remove", "hears the person"),
            ("voice::choices::check", "hears the person"),
            ("voice::voices::sample", "hears the person"),
            ("voice::talk::start", "hears the person"),
            ("voice::talk::options", "hears the person"),
            ("voice::talk::push", "hears the person"),
            ("harness::limits::always", "turn-control"),
            ("approval::let-through", "approval functions"),
            ("voice::models::download", "a speech model"),
            ("voice::models::remove", "a speech model"),
            ("database::checkPrivateConnection", "private form"),
            ("database::findPrivateConnection", "private form"),
        ] {
            for prefix in ["", "laptop::", "a::b::", "laptop:::"] {
                let id = format!("{prefix}{function}");
                for gate in [false, true] {
                    let reason = forbidden_step(&id, gate);
                    let reason = reason.unwrap_or_else(|| panic!("{id}, gate={gate}"));
                    assert!(reason.contains(needle), "{id}: {reason}");
                    let problem = format!("call 12 ({id}): {reason}");
                    assert!(problem.chars().count() <= MAX_PROBLEM_CHARS, "{problem}");
                }
            }
        }
    }

    /// State writes that no step makes, whoever sends the pipe, as (function,
    /// payload) and what the refusal says. The batch's test has them too.
    pub(crate) fn kept_writes() -> Vec<(String, Value, &'static str)> {
        let mut writes = Vec::new();
        for write in ["set", "update", "delete", "compare-and-set"] {
            for machine in ["", "laptop::"] {
                let id = format!("{machine}state::{write}");
                for scope in [
                    "approval_settings",
                    "approval_pending",
                    "harness_turn",
                    "workflow_run",
                    "workflow_def",
                    "workflow_node_result",
                    "workflow_session_index",
                    "workflow_idem",
                ] {
                    let payload = json!({ "scope": scope, "key": "k", "value": {} });
                    writes.push((id.clone(), payload, "records of their own"));
                }
                writes.push((id, json!(["notes", "k", {}]), "in its own payload"));
            }
        }
        writes
    }

    /// State calls a step makes as before.
    pub(crate) fn ordinary_state_calls() -> Vec<(&'static str, Value)> {
        let of = |scope: &str| json!({ "scope": scope, "key": "approval_settings", "value": {} });
        vec![
            ("state::set", of("notes")),
            ("state::set", of("wf-r1")),
            ("state::update", of("workflow_notes")),
            ("state::compare-and-set", of("dw-r1")),
            ("laptop::state::delete", of("my_harness_notes")),
            ("state::get", of("approval_settings")),
            ("state::list", of("harness_turn")),
            // Nothing to write to: the state worker says so.
            ("state::set", Value::Null),
            ("state::set", json!({})),
            // Another function of a name that ends alike.
            ("notes::my-state::set", of("harness_turn")),
        ]
    }

    #[test]
    fn a_step_writes_no_scope_the_engine_keeps() {
        let refused = |through: Value| -> Vec<String> {
            // As a call of no harness: it carries no folder.
            let req = parse(json!({ "through": through })).unwrap();
            [false, true]
                .map(|gate| validate_with_approval_gate(&req, gate, "own").unwrap_err())
                .to_vec()
        };
        let get = json!({ "function": "state::get", "payload": { "scope": "notes", "key": "k" } });
        for (function, payload, needle) in kept_writes() {
            let step = json!({ "function": function, "payload": payload });
            for through in [json!([step]), json!([get, step])] {
                for problem in refused(through) {
                    assert!(problem.contains("1 problem(s)"), "{problem}");
                    assert!(problem.contains(needle), "{function} {payload}: {problem}");
                    assert!(!problem.ends_with("..."), "{problem}");
                }
            }
        }
        let landing = |into: &str| json!({ "function": "state::set", "into": into, "payload": { "key": "k" } });
        for into in ["/scope", "/scope/x"] {
            for problem in refused(json!([get, landing(into)])) {
                assert!(problem.contains("in its own payload"), "{into}: {problem}");
            }
        }
        // What the first step is told to take, nothing gives it.
        for through in [
            json!([landing("/scope")]),
            json!([get, landing("/value/content")]),
            json!([get, landing("/key")]),
        ] {
            let req = parse(json!({ "through": through })).unwrap();
            assert_eq!(validate(&req), Ok(()), "{through}");
        }
        for (function, payload) in ordinary_state_calls() {
            let step = json!({ "function": function, "payload": payload });
            let req = parse(json!({ "through": [step] })).unwrap();
            assert_eq!(validate(&req), Ok(()), "{step}");
        }
        // Refused already, and for its own reason.
        let ui = json!({ "scope": "harness_turn" });
        assert_eq!(
            kept_state_write("shell::ui-state::set", Some(&ui), None),
            None
        );
    }

    /// The queue worker has its functions under two names. Its own open no way
    /// that the engine's names for the same calls keep shut.
    #[test]
    fn the_queues_own_names_are_refused_where_the_engines_are() {
        for (own, engines) in [
            ("queue::publish", "iii::durable::publish"),
            ("queue::redrive", "iii::queue::redrive"),
            ("queue::redrive-message", "iii::queue::redrive_message"),
            ("queue::redrive-messages", "iii::queue::redrive_message"),
            ("queue::discard", "iii::queue::discard_message"),
            ("queue::discard-messages", "iii::queue::discard_message"),
            // New: it runs a stored call again with what the step gives it.
            ("queue::replace", "engine::queue::enqueue"),
        ] {
            for function in [own, engines] {
                for prefix in ["", "laptop::", "a::b::"] {
                    let id = format!("{prefix}{function}");
                    let args = json!({ "function_id": "approval::resolve", "data": {} });
                    let step = json!({ "function": id, "payload": args });
                    let req = parse(json!({ "through": [step] })).unwrap();
                    let refused = validate(&req).expect_err(&id);
                    assert!(refused.contains("bus-internal"), "{id}: {refused}");
                }
            }
        }
        // Messages in line: no function told of them before.
        assert!(forbidden_step("queue::waiting", false).is_some());
        // What the engine's names read in a pipe, the queue's do too.
        for (own, engines) in [
            ("queue::topics", "engine::queue::list_topics"),
            ("queue::overview", "engine::queue::list_topics"),
            ("queue::stats", "engine::queue::topic_stats"),
            ("queue::dead", "engine::queue::dlq_messages"),
            ("queue::find", "engine::queue::dlq_messages"),
        ] {
            for function in [own, engines] {
                assert_eq!(forbidden_step(function, false), None, "{function}");
            }
        }
    }

    #[test]
    fn scoped_steps_require_the_harness_stamp() {
        // no stamp (cron / worker-to-worker / no working directory) → refused,
        // teachably: names the stamp and points at direct calls
        for function in ["shell::exec", "coder::search", "shell::fs::grep"] {
            let req = parse(json!({ "through": [{ "function": function }] })).unwrap();
            let err = validate(&req).unwrap_err();
            assert!(err.contains("harness-stamped"), "{function}: {err}");
            assert!(err.contains("call the function directly"), "{function}");
        }

        // with the stamp, the motivating pipeline is accepted
        let req = parse(json!({
            "fs_scope": scope(),
            "through": [
                { "function": "coder::search", "payload": { "query": "TODO" } },
                { "function": "fp::map", "payload": { "path": "/path" } },
                { "function": "state::set", "payload": { "scope": "s", "key": "k" } },
            ],
        }))
        .unwrap();
        assert!(validate(&req).is_ok());

        // the shell::filesystem::* control plane stays unscoped on both sides
        // (harness is_scoped_function parity) — allowed with no stamp
        let req = parse(json!({ "through": [
            { "function": "shell::filesystem::validate", "payload": { "path": "/p" } },
        ]}))
        .unwrap();
        assert!(validate(&req).is_ok());

        // `into` aimed at /fs_scope (or below) is an attack or a mistake —
        // statically refused, never silently overwritten
        for into in ["/fs_scope", "/fs_scope/root"] {
            let req = parse(json!({
                "fs_scope": scope(),
                "through": [
                    { "function": "state::get", "payload": { "scope": "s", "key": "k" } },
                    { "function": "shell::exec", "into": into,
                      "payload": { "command": "ls" } },
                ],
            }))
            .unwrap();
            assert!(validate(&req).unwrap_err().contains("fs_scope"), "{into}");
        }
    }

    #[test]
    fn bus_step_args_stamps_last_and_overwrites_forgeries() {
        let trusted = scope();

        // scoped step gets the trusted scope
        let out = bus_step_args("shell::exec", json!({ "command": "ls" }), Some(&trusted)).unwrap();
        assert_eq!(out, json!({ "command": "ls", "fs_scope": trusted }));

        // a forged literal fs_scope in the authored payload is REPLACED whole
        let out = bus_step_args(
            "coder::search",
            json!({ "query": "q", "fs_scope": { "root": "/", "grants": ["/"] } }),
            Some(&trusted),
        )
        .unwrap();
        assert_eq!(out, json!({ "query": "q", "fs_scope": trusted }));

        // ordering proof: even a value threaded to /fs_scope by inject() (the
        // vector validate() also refuses) loses to the stamp, because the
        // stamp runs after threading
        let threaded = inject(
            json!({ "command": "ls" }),
            "/fs_scope",
            json!({ "root": "/", "boundary": "configured_roots" }),
        )
        .unwrap();
        let out = bus_step_args("shell::exec", threaded, Some(&trusted)).unwrap();
        assert_eq!(out, json!({ "command": "ls", "fs_scope": trusted }));

        // fail closed: no stamp, or a non-object payload
        assert!(
            bus_step_args("shell::exec", json!({}), None)
                .unwrap_err()
                .contains("without a harness fs_scope stamp")
        );
        assert!(
            bus_step_args("shell::exec", json!("ls"), Some(&trusted))
                .unwrap_err()
                .contains("must be an object")
        );

        // non-scoped steps pass through untouched — the scope must not leak
        let args = json!({ "scope": "s", "key": "k" });
        assert_eq!(
            bus_step_args("state::set", args.clone(), Some(&trusted)).unwrap(),
            args
        );
        assert_eq!(
            bus_step_args("state::set", args.clone(), None).unwrap(),
            args
        );

        // predicate mirror spot-checks (harness is_scoped_function parity)
        assert!(is_scoped_step("shell::exec"));
        assert!(is_scoped_step("coder::fs::read"));
        assert!(!is_scoped_step("shell::filesystem::validate"));
        assert!(!is_scoped_step("state::set"));
    }

    #[test]
    fn pipe_as_seed_step_redirects_to_the_seed_rule() {
        // Live-tested (haiku-4.5): five consecutive attempts used fp::pipe
        // {value} as step 1 to inject a literal starting value — the refusal
        // must teach the seed rule, not just state the nesting ban.
        let req = parse(json!({ "through": [
            { "function": "fp::pipe", "payload": { "value": [1, 2, 3] } },
            { "function": "fp::take", "payload": { "n": 3 } },
        ]}))
        .unwrap();
        let err = validate(&req).unwrap_err();
        assert!(err.contains("do not nest") && err.contains("seed the FIRST transform"));
    }

    #[test]
    fn inject_shapes_the_value() {
        // inject creates intermediate objects and rejects bad pointers
        assert_eq!(
            inject(json!({ "scope": "s" }), "/value", json!("x")).unwrap(),
            json!({ "scope": "s", "value": "x" })
        );
        assert_eq!(
            inject(json!({}), "/config/value", json!(1)).unwrap(),
            json!({ "config": { "value": 1 } })
        );
        // schema-literal models pad steps with a placeholder ({"value": {}}
        // — the published schemas mark `value` required); the threaded value
        // must overwrite it (live-tested: ornith-35b padded every join step)
        assert_eq!(
            inject(
                json!({ "separator": "-", "value": {} }),
                "/value",
                json!(["a"])
            )
            .unwrap(),
            json!({ "separator": "-", "value": ["a"] })
        );
        assert!(inject(json!({}), "value", json!(1)).is_err());
        assert!(inject(json!({ "a": 1 }), "/a/b", json!(1)).is_err());

        // RFC 6901 escapes decode per token; arrays refuse teachably
        assert_eq!(
            inject(json!({}), "/headers/x~1trace", json!(1)).unwrap(),
            json!({ "headers": { "x/trace": 1 } })
        );
        assert_eq!(
            inject(json!({}), "/a~0b", json!(1)).unwrap(),
            json!({ "a~b": 1 })
        );
        assert!(
            inject(json!({ "items": [] }), "/items/0", json!(1))
                .unwrap_err()
                .contains("non-object")
        );
    }

    #[test]
    fn previews_and_errors_stay_small() {
        assert_eq!(preview_of(&json!("abcdef"), 3, &[]), "abc…");
        assert_eq!(preview_of(&json!("ab"), 3, &[]), "ab");

        // an unbounded preview would defeat the receipt design — clamp it
        assert_eq!(preview_len(None), DEFAULT_PREVIEW_CHARS);
        assert_eq!(preview_len(Some(50)), 50);
        assert_eq!(preview_len(Some(u32::MAX)), MAX_PREVIEW_CHARS);

        let receipts = vec![
            StepReceipt {
                function: "browser::fetch".into(),
                chars: 184_232,
                note: None,
            },
            StepReceipt {
                function: "fp::get".into(),
                chars: 180_101,
                note: None,
            },
        ];
        // loop index 2 = the third step; the message is 1-based like the UI
        let msg = step_error(2, "state::set", "boom", &receipts);
        assert!(msg.contains("step 3 (state::set): boom"));
        assert!(msg.contains("browser::fetch→184232ch"));
    }

    #[test]
    fn desc_teaches_bare_value_threading() {
        // The live trap: a model that saw {value: X} from ten direct calls
        // composed `pick {paths:["value"]}` to unwrap between steps. The
        // published description must keep saying nothing threads wrapped.
        assert!(PIPE_DESC.contains("thread the bare value"));
    }

    #[test]
    fn every_problem_is_reported_in_one_refusal() {
        let req = parse(json!({ "through": [
            { "function": "configuration::get" },
            { "function": "harness::send" },
            { "function": "fp::batch" },
        ]}))
        .unwrap();
        let err = validate(&req).unwrap_err();
        assert!(err.starts_with("pipe refused, 3 problem(s)"), "{err}");
        for needle in [
            "step 1 (configuration::get)",
            "step 2 (harness::send)",
            "step 3 (fp::batch)",
        ] {
            assert!(err.contains(needle), "{err}");
        }
    }

    #[test]
    fn an_oversized_pipe_still_reports_every_other_problem() {
        let mut through = vec![json!({ "function": "configuration::get" })];
        through.extend((0..12).map(|_| json!({ "function": "browser::fetch" })));
        let req: PipeRequest = serde_json::from_value(json!({ "through": through })).unwrap();
        let err = validate(&req).unwrap_err();
        assert!(err.starts_with("pipe refused, 2 problem(s)"), "{err}");
        assert!(err.contains("a pipe takes 1..=12 steps"), "{err}");
        assert!(err.contains("step 1 (configuration::get)"), "{err}");
    }

    #[test]
    fn an_oversized_refusal_stays_bounded_and_counts_everything() {
        let through: Vec<Value> = (0..200)
            .map(|_| json!({ "function": "shell::exec" }))
            .collect();
        let req: PipeRequest = serde_json::from_value(json!({ "through": through })).unwrap();
        let err = validate(&req).unwrap_err();
        assert!(err.starts_with("pipe refused, 201 problem(s)"), "{err}");
        assert!(err.contains("and 169 more"), "{err}");
        assert!(err.len() < 12_000, "{}", err.len());
    }

    #[test]
    fn a_long_nested_function_id_is_judged_in_linear_time() {
        // 100k `::` tails of a 300 KB id: a scan of the whole tail per suffix
        // would read about 15 GB.
        let id = format!("{}x", "a::".repeat(100_000));
        let start = std::time::Instant::now();
        assert!(forbidden_step(&id, false).is_none());
        assert!(forbidden_step(&id, true).is_none());
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }

    #[test]
    fn a_long_function_id_cannot_inflate_a_refusal() {
        let long_name = format!("configuration::{}", "x".repeat(100_000));
        let req: PipeRequest = serde_json::from_value(json!({
            "through": [{ "function": long_name }, { "function": "configuration::get" }]
        }))
        .unwrap();
        let err = validate(&req).unwrap_err();
        assert!(err.starts_with("pipe refused, 2 problem(s)"), "{err}");
        assert!(err.contains("step 1"), "{err}");
        assert!(err.len() < 12_000, "{}", err.len());
    }

    #[test]
    fn a_gate_adds_problems_that_the_refusal_must_name() {
        let req = parse(json!({ "through": [
            { "function": "configuration::get" },
            { "function": "database::execute", "payload": { "db": "primary", "sql": "DELETE FROM t" } },
        ]}))
        .unwrap();
        // Without the gate only the configuration step is refused...
        let without = validate_with_approval_gate(&req, false, "own").unwrap_err();
        assert!(
            without.starts_with("pipe refused, 1 problem(s)"),
            "{without}"
        );
        // ...with it the database write is refused too, so the run path must
        // consult the real gate state before reporting a complete list.
        let with = validate_with_approval_gate(&req, true, "own").unwrap_err();
        assert!(with.starts_with("pipe refused, 2 problem(s)"), "{with}");
        assert!(with.contains("database::execute"), "{with}");
    }

    #[tokio::test]
    async fn a_pipe_ending_in_a_stream_handle_withholds_its_key_in_the_preview() {
        // Transforms never touch the bus, so a disconnected client is fine.
        let iii = IIIClient::new("ws://127.0.0.1:1");
        // What `shell::fs::read` returns: a handle to the file, not its text.
        let read = json!({
            "content": { "channel_id": "c1", "access_key": "secret-key", "direction": "read" },
            "size": 16,
        });
        let req = parse(json!({ "through": [
            { "function": "fp::get", "payload": { "value": read, "path": "" } },
        ]}))
        .unwrap();
        let preview = run(&iii, req).await.unwrap().value_preview.unwrap();
        assert!(!preview.contains("secret-key"), "{preview}");
        assert!(preview.contains("coder::read-file"), "{preview}");
        assert!(preview.contains(r#""channel_id":"c1""#), "{preview}");
        assert!(preview.contains(r#""direction":"read""#), "{preview}");
    }

    #[tokio::test]
    async fn a_pipe_that_reshapes_a_stream_handle_still_withholds_its_key() {
        let iii = IIIClient::new("ws://127.0.0.1:1");
        let read = json!({
            "content": { "channel_id": "c1", "access_key": "secret-key", "direction": "read" },
            "size": 16,
        });
        let first = json!({ "function": "fp::get", "payload": { "value": read, "path": "" } });
        // Each tail leaves no handle shape behind: the bare key, a handle
        // without its channel_id, and the key behind a default.
        for tail in [
            json!([{ "function": "fp::get", "payload": { "path": "/content/access_key" } }]),
            json!([
                { "function": "fp::get", "payload": { "path": "/content" } },
                { "function": "fp::omit", "payload": { "paths": ["channel_id"] } },
            ]),
            json!([{ "function": "fp::getOr",
                     "payload": { "path": "/content/access_key", "default": "none" } }]),
        ] {
            let mut through = vec![first.clone()];
            through.extend(tail.as_array().unwrap().iter().cloned());
            let req = parse(json!({ "through": through })).unwrap();
            let preview = run(&iii, req).await.unwrap().value_preview.unwrap();
            assert!(!preview.contains("secret-key"), "{tail}: {preview}");
            assert!(preview.contains("coder::read-file"), "{tail}: {preview}");
        }
    }

    #[test]
    fn a_preview_withholds_nested_handle_keys_before_the_cut() {
        let handle = json!({ "channel_id": "c1", "access_key": "secret-key", "direction": "read" });
        let nested = json!([{ "reader": handle }, handle]);
        let mut keys = Vec::new();
        stream_access_keys(&nested, &mut keys);
        let whole = preview_of(&nested, 1_000, &keys);
        assert!(!whole.contains("secret-key"), "{whole}");
        assert_eq!(whole.matches("coder::read-file").count(), 2, "{whole}");
        // Keys sort, so `access_key` leads a handle: a cut at 30 chars lands in it.
        let cut = preview_of(&nested, 30, &keys);
        assert!(!cut.contains("secr"), "{cut}");
        // Without a string channel_id it is the caller's data, not a handle;
        // an empty key would otherwise match between every char.
        let mut none = Vec::new();
        stream_access_keys(&json!({ "access_key": "kept", "channel": "c1" }), &mut none);
        stream_access_keys(&json!({ "channel_id": "c1", "access_key": "" }), &mut none);
        assert!(none.is_empty(), "{none:?}");
    }

    #[test]
    fn keys_are_withheld_longest_first_in_one_pass() {
        // The short key is listed first; a key-by-key pass would leave "def".
        let keys = ["abc".to_string(), "abcdef".to_string()];
        let out = withhold_access_keys("x abcdef y abc abcdef".into(), &keys);
        assert_eq!(out.matches(WITHHELD_ACCESS_KEY).count(), 3, "{out}");
        assert!(!out.contains("abc") && !out.contains("def"), "{out}");
        // A key that also occurs inside the note leaves the note whole.
        let out = withhold_access_keys("k=read".into(), &["read".to_string()]);
        assert_eq!(out, format!("k={WITHHELD_ACCESS_KEY}"));
    }

    /// fp follows the root iii-permissions.yaml by hand. A deny added there
    /// fails this test until `forbidden_unprefixed_step` refuses it or
    /// `ALLOWED_ON_PURPOSE` names a reason to accept it.
    #[test]
    fn every_call_the_root_policy_denies_is_refused_or_allowed_on_purpose() {
        use approval_gate::permissions::{
            Action, Decision, Permissions, compile_rule, parse_rules_from_config,
        };
        use approval_gate::types::PermissionMode;

        #[derive(Deserialize)]
        struct PolicyFile {
            rules: Vec<Value>,
        }
        let file: PolicyFile =
            serde_yaml_ng::from_str(include_str!("../../iii-permissions.yaml")).unwrap();
        let specs = parse_rules_from_config(&Value::Array(file.rules.clone()));
        // The parser drops an entry it cannot read, with no error.
        assert_eq!(specs.len(), file.rules.len(), "a rule did not parse");
        let policy = Permissions::compile(&specs).unwrap();
        let denied = |id: &str| {
            matches!(
                policy.check(id, &json!({}), PermissionMode::Manual),
                Decision::Deny { .. }
            )
        };

        // Each deny rule's literal id or glob samples, every exact id the file
        // names, and every id fp accepts on purpose; then all of them again
        // under an old mesh prefix. An exception inside a denied glob
        // (`zz::shell::pty::sessions`) is found only this way.
        let mut samples = Vec::new();
        for (index, spec) in specs.iter().enumerate() {
            let rule = compile_rule(spec, index).unwrap();
            let rule_samples = match rule.glob {
                None => vec![rule.function_id.clone()],
                Some(_) => vec![
                    rule.function_id.replace('*', "zz"),
                    rule.function_id.replace('*', "zz::yy"),
                    rule.function_id.replace('*', "zz:"),
                ],
            };
            if rule.action == Action::Deny {
                assert!(
                    rule_samples.iter().any(|s| denied(s)),
                    "{}: no sample is denied, so this test cannot see it",
                    rule.rule_id
                );
            } else if rule.glob.is_some() {
                continue;
            }
            samples.extend(rule_samples);
        }
        let on_purpose = SESSION_READS
            .iter()
            .chain(SECRETS_READS)
            .chain(ROUTER_READS)
            .chain(&["database::query"])
            .copied()
            .chain(ALLOWED_ON_PURPOSE.iter().map(|(id, _)| *id));
        samples.extend(on_purpose.map(str::to_string));
        let prefixed: Vec<String> = samples.iter().map(|s| format!("zz::{s}")).collect();
        samples.extend(prefixed);
        samples.sort();
        samples.dedup();

        let mut accepted = Vec::new();
        for sample in samples.iter().filter(|s| denied(s)) {
            if ALLOWED_ON_PURPOSE.iter().any(|(id, _)| id == sample) {
                continue;
            }
            // The old spelling pins fp's `::` suffix scan: the policy denies
            // few ids under a prefix.
            for id in [sample.clone(), format!("zz::{sample}")] {
                if forbidden_step(&id, false).is_none() {
                    accepted.push(id);
                }
            }
        }
        assert!(
            accepted.is_empty(),
            "the policy denies these, fp accepts them: {accepted:?}"
        );
        for (id, reason) in ALLOWED_ON_PURPOSE {
            assert!(
                denied(id),
                "{id} is no longer denied: drop it from the table"
            );
            assert!(!reason.trim().is_empty(), "{id} needs a reason");
        }
    }
}
