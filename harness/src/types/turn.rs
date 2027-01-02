//! Harness-internal loop bookkeeping: the durable turn record persisted to
//! the `harness_turn` state scope, plus the per-send options and per-call
//! checkpoints it carries (harness.md § State / § Durability & idempotency).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::filesystem_scope::FilesystemBoundary;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;
use crate::types::model::ThinkingLevel;
use crate::types::output::OutputContract;

pub const FS_SCOPE_KEY: &str = "fs_scope";
pub const FS_SCOPE_ROOT_KEY: &str = "root";
/// `"workspace"` holds the session to its root and grants whatever the
/// harness's own boundary is ([`TurnOptions::keeps_to_folder`]).
pub const FS_SCOPE_BOUNDARY_KEY: &str = "boundary";

/// Standalone `{ fs_scope: { root } }` metadata value — the shape
/// [`TurnOptions::filesystem_root`] reads back.
pub fn fs_scope_metadata(root: &str) -> Value {
    serde_json::json!({ FS_SCOPE_KEY: { FS_SCOPE_ROOT_KEY: root } })
}

/// The coarse, harness-internal turn lifecycle (harness.md § API Reference).
/// Finer-grained than the session's `status`, which the loop derives from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TurnStatus {
    Running,
    AwaitingFunctions,
    Completed,
    Cancelled,
    Failed,
}

impl TurnStatus {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            TurnStatus::Completed | TurnStatus::Cancelled | TurnStatus::Failed
        )
    }
}

/// How allowed functions reach the model (harness.md § Exposure modes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExposeMode {
    #[default]
    // Stored configuration written before 0.26 names it `agent_trigger`.
    #[serde(alias = "agent_trigger")]
    AgentCall,
    Native,
}

/// The fail-closed dispatch policy (harness.md § Functions). Absent on the
/// send => every call denied (a plain chat loop).
///
/// A call is judged in this order: `deny` refuses it, `ask_each` asks for it,
/// `allow` runs it, `ask` asks for it, and a function no list reaches is
/// refused.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FunctionPolicy {
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub deny: Vec<String>,
    /// Functions that run only after the person says yes on a card. The card
    /// may offer to always allow that function in the conversation. A policy
    /// that has this list, even an empty one, stays with the conversation: a
    /// later send without it does not replace it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<Vec<String>>,
    /// Functions reached by `allow` or `ask` that ask at every call, with no
    /// way to always allow them. It grants nothing by itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ask_each: Vec<String>,
    /// Which edition of the policy this is, for a sender that changes it while
    /// messages sent under an earlier one are still on their way: over a
    /// conversation's that asks and has a number, one with a lower number, or
    /// with none, changes nothing. It is a small counter of whoever owns the
    /// policy, from 1 on, and never a clock: any other sender's would be behind
    /// it for good.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<u64>,
    /// Whoever sends this knows that the conversation's harness may not hold it
    /// to a policy that asks, and has the message go there all the same.
    /// Without it, a harness that does not declare `limits` gets no message
    /// under such a policy (`limits_not_held`). To say only where the person
    /// was told so. iii holds every policy, whatever this says.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unheld: bool,
    #[serde(default)]
    pub expose: ExposeMode,
}

impl FunctionPolicy {
    /// Whether some call waits for the person under this policy: it is then
    /// the conversation's own ([`TurnOptions::keep_asking_as`]).
    pub fn asks(&self) -> bool {
        self.ask.is_some() || !self.ask_each.is_empty()
    }

    /// Whether a message that brings this takes `kept`, the conversation's,
    /// away from it.
    pub fn replaces(&self, kept: &Self) -> bool {
        // `None` is below every number.
        !kept.asks() || self.asks() && self.rev >= kept.rev
    }

    /// The globs that wait for a yes.
    pub fn asked(&self) -> &[String] {
        self.ask.as_deref().unwrap_or_default()
    }

    /// Every glob a call may match, whether it runs or asks.
    pub fn reach(&self) -> Vec<String> {
        [self.allow.as_slice(), self.asked()].concat()
    }
}

/// What holds a session to its folder: the folder, and what it could call.
/// The session's metadata says it too, which a copy of the session takes along.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Hold {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// None: it could call nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub functions: Option<FunctionPolicy>,
}

impl Hold {
    /// Whether a message may have the session go on in `root`: only further
    /// inside its folder, since any other would be more to read.
    pub fn may_move_to(&self, root: &str) -> bool {
        let own = self.root.as_deref();
        own.is_some_and(|own| crate::subagent::is_within(root, &[own]))
    }
}

/// New-format, names-only skill context. The filter remains live against the
/// harness catalog; the baseline is the immutable index admitted to the
/// session's system-prompt prefix.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SkillContext {
    /// `None` means all skills; a non-empty list is an exact-id curation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<String>,
    /// `harness_prompt` key of `baseline`'s text. Stored records carry only
    /// this, as `"baseline": {"$ref": ..}` (`state::put_turn`);
    /// `state::get_turn` fills `baseline` back in from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_ref: Option<String>,
}

/// The effective skill view this session most recently admitted. A
/// fingerprint of `None` is the explicit removed view; no `SkillAck` means
/// the source has not yet produced an authoritative observation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SkillAck {
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// Skill ids the admitted view listed, so a mid-turn change appends only
    /// the ids that joined or left instead of the whole catalog again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    // Boxed on purpose: a plain Vec grows every future that carries the ack
    // and pushes `stack_tests` past the SDK thread's 2 MiB stack.
    #[allow(clippy::box_collection)]
    pub ids: Option<Box<Vec<String>>>,
}

/// The agent profile a turn runs as, frozen at resolution time
/// (`options.agent` on `harness::send`, `agent` on `harness::spawn`). Only
/// what later turn machinery needs survives here: the id for display and
/// inheritance, and the profile's enforced function policy. Which agent profile a spawn may name is the prompt's decision — the
/// profile body steers it; nothing gates it. Directory edits after
/// resolution never reach a live session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentIdentity {
    pub id: String,
    /// Display name frozen with the profile so clients never need to resolve
    /// the mutable Directory catalog to label an established session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// The profile's `functions_policy` ceiling (a missing `allow` is `["*"]`).
    /// Every send that keeps this identity has its `options.functions`
    /// clamped to it (`policy::clamp_to`); shed together with the identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub functions_policy: Option<FunctionPolicy>,
}

/// The language every user-facing text of a session is written in: detected
/// from the user's first message with enough prose (`crate::language`), then
/// pinned. Named to the model in the runtime context and the `agent_call`
/// schema so it never guesses one from names, paths or the locale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ResponseLanguage {
    /// ISO 639-3 code (`eng`, `por`, `spa`).
    pub code: String,
    /// English name (`English`, `Portuguese`, `Spanish`).
    pub name: String,
}

/// A budget ledger several root sessions share, keyed by an opaque id (the
/// workflow worker sends `wf:<run id>`, or `wfo:<objective>` for runs that share
/// one). Created by the first send that names it; only `harness::budget::raise`
/// changes its limits after that.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BudgetLedger {
    /// 1 to 128 characters.
    pub id: String,
    /// Input-plus-output token cap shared by every session on the ledger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_total_tokens: Option<u64>,
    /// USD cap shared by every session on the ledger; every model used must
    /// advertise catalog pricing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cost_usd: Option<f64>,
    /// Objective ledgers (`wfo:`) only: how many generations of every session
    /// on the ledger, sub-agents included, may be in flight at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub max_parallel: Option<u32>,
}

/// Per-send options frozen onto the turn record when it is created; they
/// apply unchanged until the turn ends (a merged send never changes them,
/// except to adopt a first `response_language`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TurnOptions {
    pub model: String,
    /// `options.carry_on` of the send this turn answers. A new turn doesn't
    /// inherit it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub carry_on: bool,
    /// `carry_on` is there only because news started the turn: no send asked for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub news: bool,
    /// When that was last asked (epoch ms): what somebody ended since then is over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carry_on_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    /// `harness_prompt` key of `system_prompt`'s text. Stored records carry
    /// only this, as `"system_prompt": {"$ref": ..}` (`state::put_turn`);
    /// `state::get_turn` fills `system_prompt` back in from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt_ref: Option<String>,
    /// Legacy-only attribution for skill bodies previously frozen from
    /// session metadata. New sessions never populate this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills_prompt: Option<String>,
    /// Names-and-descriptions-only skill context for new-format sessions.
    /// Absence identifies a durable legacy session, or one started as a
    /// profile with `skills_index: false` (no index).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill_context: Option<SkillContext>,
    pub max_turns: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    /// Hard input-plus-output token budget shared by this root turn and every
    /// in-turn sub-agent it spawns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_total_tokens: Option<u64>,
    /// Hard USD budget shared by this root turn and every in-turn sub-agent it
    /// spawns. Requires catalog pricing for every model used by the tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cost_usd: Option<f64>,
    /// Root session whose durable budget ledger this turn charges. Internal
    /// bookkeeping populated by `harness::send` and inherited by sub-agents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_root_session_id: Option<String>,
    /// Shared run ledger this session (and every sub-agent it spawns) also
    /// charges, joined by the workflow worker's first send. Fixed for the
    /// session's life.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_ledger: Option<BudgetLedger>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<ThinkingLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_options: Option<BTreeMap<String, Value>>,
    #[serde(default)]
    pub output: OutputContract,
    /// The dispatch policy; `None` denies every call.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub functions: Option<FunctionPolicy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    /// The agent profile this turn runs as, resolved once and frozen. Sticky
    /// like the system prompt: a send naming neither prompt field inherits it;
    /// naming an explicit prompt field sheds it (the escape hatch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentIdentity>,
    /// The profile's preloaded function contracts as frozen into the prompt:
    /// id → content digest, `None` for an id that was unavailable at
    /// resolution. Travels with `agent`; the per-step stale check compares it
    /// against the live registry (`turn_loop::preloaded_stale_notice`) since
    /// the frozen block itself is the shared cache prefix and never changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preloaded_contracts: Option<BTreeMap<String, Option<String>>>,
    /// A seeded `<preloaded_functions>` block: a spawned child's, rendered once
    /// at spawn from its narrowed allow-list and the function ids its task
    /// names (`subagent::child_contract_ids`), or a folder conversation's,
    /// rendered at its first send (`folder_preload`). It rides AFTER the cache
    /// seam, so default-identity sessions keep sharing the stable prefix, and
    /// before the per-session runtime aid, as a cache section of its own that
    /// sessions with the same block share (a session from before 1.15 keeps
    /// it at the end of its aid); its digests are merged into
    /// `preloaded_contracts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seeded_contracts: Option<String>,
    /// The directory profiles this session added to its frozen prompt with
    /// `harness::agent::extend`, in call order (at most four): their text is
    /// already in `system_prompt` and their contract digests in
    /// `preloaded_contracts`. Travels with `agent`: inherited and shed with
    /// it, and resolved again for a spawned child that inherits the profile.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agent_extensions: Vec<String>,
    /// The session's pinned response language. Set once from the first user
    /// message whose prose detects reliably (mirrored in session metadata
    /// `response_language`), inherited by every later turn and copied to
    /// spawned children. `None` until a message is long enough to tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_language: Option<ResponseLanguage>,
    /// The run settings picked in the composer for this turn's agent profile
    /// (`crate::composer_args`), re-read from session metadata on every send
    /// that seeds a turn and never inherited by a spawned child.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composer_args: Option<String>,
    /// Cap on output-contract validation retries before finalising with a
    /// best-effort result (harness.md § Output contract).
    #[serde(default = "default_max_validation_retries")]
    pub max_validation_retries: u32,
    /// Retryable failures in a row that may resume from the preserved
    /// transcript before this turn fails; a successful generation resets the
    /// count.
    #[serde(default = "default_max_transient_resumes")]
    pub max_transient_resumes: u32,
}

fn default_max_validation_retries() -> u32 {
    2
}

fn default_max_transient_resumes() -> u32 {
    // Keep in lockstep with `config::default_max_transient_resumes` —
    // overload bursts cluster; a budget of 1 dies on the second
    // mid-stream 529 in a turn.
    3
}

impl TurnOptions {
    /// The turn answers one more message, whose send asked at `asked_at` to be carried
    /// on, or didn't. True when that is new.
    pub(crate) fn carry_on_with(&mut self, asked_at: Option<i64>) -> bool {
        let by_send = self.carry_on && !self.news;
        let before = self.carry_on_at.filter(|_| by_send);
        if asked_at.is_none() || (by_send && asked_at <= before) {
            return false;
        }
        (self.carry_on, self.news, self.carry_on_at) = (true, false, asked_at);
        true
    }

    /// Nobody sits in front of the turn, which news that came at `at` starts: where no
    /// send asked for it, it is carried on all the same.
    pub(crate) fn carry_on_news(&mut self, at: i64) {
        if !self.carry_on {
            (self.carry_on, self.news, self.carry_on_at) = (true, true, Some(at));
        }
    }

    /// The filesystem root this turn is scoped to:
    /// `metadata.fs_scope.root`.
    pub fn filesystem_root(&self) -> Option<&str> {
        self.metadata
            .as_ref()
            .and_then(|m| m.get(FS_SCOPE_KEY))
            .and_then(Value::as_object)
            .and_then(|scope| scope.get(FS_SCOPE_ROOT_KEY))
            .and_then(Value::as_str)
    }

    /// Whether the send asked for the narrow boundary
    /// (`metadata.fs_scope.boundary: "workspace"`): scoped calls then reach
    /// the root and the session's grants only, with or without approval-gate,
    /// and the session keeps its functions ([`Self::stay_held_as`]). It can
    /// only narrow: any other value asks for nothing.
    pub fn keeps_to_folder(&self) -> bool {
        self.metadata
            .as_ref()
            .and_then(|m| m.get(FS_SCOPE_KEY)?.get(FS_SCOPE_BOUNDARY_KEY)?.as_str())
            == Some(FilesystemBoundary::Workspace.as_str())
    }

    /// The next turn of a session held to its folder keeps what holds it,
    /// whatever its message brings: the narrow boundary, and no function the
    /// `prior` turn could not call. A client sends `functions: { allow: ["*"] }`
    /// with every message, which would otherwise undo both. A message may
    /// narrow, never widen.
    pub fn stay_held_as(&mut self, prior: &TurnOptions) {
        if let Some(hold) = prior.hold() {
            self.stay_held_by(&hold);
        }
    }

    /// A policy that asks ([`FunctionPolicy::asks`]) stays with its
    /// conversation: a client sends `functions: { allow: ["*"] }` with every
    /// message, which would otherwise undo it. Only another that asks
    /// replaces it, and not an older one ([`FunctionPolicy::replaces`]).
    pub fn keep_asking_as(&mut self, prior: Option<&FunctionPolicy>) {
        if let Some(prior) = prior.filter(|prior| prior.asks())
            && !(self.functions.as_ref()).is_some_and(|sent| sent.replaces(prior))
        {
            self.functions = Some(prior.clone());
        }
    }

    /// The same, by what the session's metadata says holds it.
    pub fn stay_held_by(&mut self, hold: &Hold) {
        crate::policy::keep_within(&mut self.functions, hold.functions.as_ref());
        self.keep_to_folder(hold.root.as_deref());
    }

    /// What holds this turn to its folder, when something does.
    pub fn hold(&self) -> Option<Hold> {
        self.keeps_to_folder().then(|| Hold {
            root: self.filesystem_root().map(str::to_string),
            functions: self.functions.clone(),
        })
    }

    /// Hold this turn to a folder when `prior` was held to one: its own, or
    /// `prior`'s when it names none.
    pub fn keep_to_folder_as(&mut self, prior: &TurnOptions) -> bool {
        prior.keeps_to_folder() && self.keep_to_folder(prior.filesystem_root())
    }

    fn keep_to_folder(&mut self, root: Option<&str>) -> bool {
        let was = self.metadata.clone();
        if self.filesystem_root().is_none()
            && let Some(root) = root
        {
            self.set_filesystem_root(root);
        }
        self.write_fs_scope(
            FS_SCOPE_BOUNDARY_KEY,
            FilesystemBoundary::Workspace.as_str(),
        );
        self.metadata != was
    }

    /// Adopt `incoming`'s response language when this turn has none yet — a
    /// steer merged into a running turn whose first message was too short to
    /// detect. A pinned language never changes this way.
    pub fn adopt_response_language_from(&mut self, incoming: &TurnOptions) -> bool {
        if self.response_language.is_some() || incoming.response_language.is_none() {
            return false;
        }
        self.response_language = incoming.response_language.clone();
        true
    }

    pub fn refresh_filesystem_root_from(&mut self, incoming: &TurnOptions) -> bool {
        let Some(root) = incoming.filesystem_root() else {
            return false;
        };
        if self.filesystem_root() == Some(root) {
            return false;
        }
        self.set_filesystem_root(root);
        true
    }

    /// Set `metadata.fs_scope.root`, preserving every other metadata key and
    /// the narrow boundary.
    pub fn set_filesystem_root(&mut self, root: &str) {
        let narrow = self.keeps_to_folder();
        if let Some(metadata) = self.metadata.as_mut().and_then(Value::as_object_mut) {
            metadata.remove(FS_SCOPE_KEY);
        }
        self.write_fs_scope(FS_SCOPE_ROOT_KEY, root);
        if narrow {
            self.write_fs_scope(
                FS_SCOPE_BOUNDARY_KEY,
                FilesystemBoundary::Workspace.as_str(),
            );
        }
    }

    /// Write one key of `metadata.fs_scope`, making both objects where there
    /// are none.
    fn write_fs_scope(&mut self, key: &str, value: &str) {
        let empty = || Value::Object(Default::default());
        let metadata = self.metadata.get_or_insert_with(empty);
        if !metadata.is_object() {
            *metadata = empty();
        }
        let scope = &mut metadata[FS_SCOPE_KEY];
        if !scope.is_object() {
            *scope = empty();
        }
        scope[key] = value.into();
    }
}

/// Lifecycle of one function call within a turn (harness.md § Per-call
/// checkpoints).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CallState {
    // Turn records written before 0.26 name it `triggered`.
    #[serde(alias = "triggered")]
    Dispatched,
    Pending,
    Done,
}

/// One call's checkpoint on the turn record. `held_by` marks a `pre_call`
/// hook hold; `child_*` marks a `harness::spawn` pending call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CallCheckpoint {
    pub state: CallState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub child_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub child_turn_id: Option<String>,
    /// Whether this spawn appended work to a session that already existed.
    /// Defaults to false so checkpoints written before this field existed are
    /// conservatively treated as session creations by the fan-out guard.
    #[serde(default)]
    pub child_session_reused: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_by: Option<String>,
    /// The call's arguments as mutated by the hook chain up to the hold, so a
    /// release executes the mutated call — not the model's original arguments
    /// re-read from the transcript. Absent on records written before this
    /// field existed; release falls back to transcript recovery then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_arguments: Option<Value>,
    /// Argument repairs applied before the hold (MOT-4847), so a release
    /// still notes them on the result and its origin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconciled: Option<Vec<crate::reconcile::Change>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_timeout_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_at: Option<i64>,
    /// The call's explicit `agent_call` namespace; absent: today's routing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
}

/// Sub-agent linkage recorded on a child turn (harness.md § Sub-agents).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ParentLink {
    pub session_id: String,
    pub turn_id: String,
    pub function_call_id: String,
}

/// A model-visible function contract retained for reuse within one session.
/// Digests keep the durable turn record small; raw contracts remain only in
/// the session transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FunctionContractLedgerEntry {
    pub contract_digest: String,
    pub source_function_call_id: String,
    pub source_content_digest: String,
    /// True only after final context assembly confirmed the exact source is
    /// still model-visible. Newly appended and legacy rows start ineligible.
    #[serde(default)]
    pub eligible: bool,
    /// How many times this turn answered a request for this contract from
    /// the ledger instead of sending it. Drives the re-fetch loop breaker in
    /// `call::prepare_info_result`; reset at the start of every turn.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub repeats: u32,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// Consecutive identical failures of one call (same function and arguments)
/// within the current turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FailedCall {
    /// Digest of the failing result's model-visible content.
    pub error_digest: String,
    pub count: u32,
}

/// The failure a `failed` turn ended on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnFailure {
    /// The failure code, e.g. `router/provider_transient` or `harness.turn_internal`.
    pub code: String,
    /// The failure is temporary, so a later send into the session may succeed: a
    /// provider outage, rate limit or cut stream that outlasted the turn's
    /// `max_transient_resumes` consecutive recovery generations, or a turn the
    /// harness could not schedule.
    pub retryable: bool,
    /// What the code alone does not say: for `llm.usage_limit`, the limit's
    /// window and reset and the account that hit it; for
    /// `harness.unknown_account`, the account that is gone; for a provider's own
    /// code, that it wants a new sign-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<TurnFailureDetails>,
}

/// [`TurnFailure::details`] (chat-projects contract D).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnFailureDetails {
    /// The Claude Code account reached its plan's usage limit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub usage_limit: bool,
    /// The limit's window: `five_hour` or `week`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    /// When the limit's window resets, in unix milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<u64>,
    /// The tmux account id the turn ran on, or was pinned to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The provider wants a new sign-in, whatever code it says so with.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub signed_out: bool,
}

/// The durable loop record (`harness_turn/<session_id>`). Seeded by CAS from
/// `harness::send` / `spawn`, advanced one step per `harness::turn`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TurnRecord {
    pub turn_id: String,
    pub session_id: String,
    /// Resolved from Harness-owned delivery receipts on the active path,
    /// not writer-supplied transcript origin or options metadata. Each step
    /// resolves it again, and it holds the user's text, so it is never stored.
    #[serde(skip)]
    pub recall_context: Option<Value>,
    /// A step of this turn sent recall provenance to Memory, which may have
    /// acknowledged it: only then does the turn's end record an extraction
    /// boundary, even when Memory is gone by then.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recall_sent: bool,
    pub status: TurnStatus,
    /// Monotonic step counter; guards against stale/duplicate dequeues.
    pub step: u64,
    /// Generate steps completed in this turn (the `max_turns` guard).
    pub turn_count: u32,
    /// Sub-agent depth; 0 for top-level turns.
    pub depth: u32,
    /// First ~30 chars of the user message that started the turn, stamped
    /// into OTel baggage as the `iii.tag.message` trace tag on every step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_preview: Option<String>,
    #[serde(default)]
    pub abort: bool,
    /// When the latest `harness::stop` that reached this turn was asked for.
    /// This stamp and the next two are [`crate::locks::TurnCancels::tick`]s,
    /// taken when the stop or the message came.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<i64>,
    /// The chat whose agent stopped it. The first stop decides: a later one,
    /// a person's included, changes nothing. Absent on a turn a person
    /// stopped, and when nobody knows who did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<crate::calling_chat::Sender>,
    /// When the last message of a person that this turn took in came. See
    /// [`Self::written_after_stop`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written_at: Option<i64>,
    /// The `written_at` this turn started with. See [`Self::began_after`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_at: Option<i64>,
    /// The binding whose notification opened this turn. Another one that joins
    /// it later does not change whose turn it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_by: Option<String>,
    /// The binding of the last message this turn took in, a notification's:
    /// whoever a turn that continues this one is opened by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_from: Option<String>,
    /// What this turn may do without asking, whatever its session is allowed.
    /// It stays until the turn ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_most: Option<AtMost>,
    /// A turn that asks first left a question of [`crate::ask`] in this
    /// session: a person's message may answer it, and then carries its mark.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asked_marked: bool,
    /// Somebody asks for this turn now: they started the last answer again, or wrote
    /// into it. It goes to the provider whatever is known of a usage limit. Once it
    /// ends, whether that holds for the turn that follows.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asked_now: bool,
    /// The sends with an idempotency key that this turn took in, written with
    /// the turn itself: the harness can die before it notes them under
    /// `harness_idem`. Read them through [`Self::taken`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sends: Vec<IdemRecord>,
    /// A stopped turn already has its `terminal: true` completion. It can come from
    /// the turn's finalizer or from any of its observers going, and those who wait on it
    /// act on each one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exchange_finished: bool,
    /// A finished turn whose finalize drained a queued message (a stopped one:
    /// what a person wrote after the stop) and reseeds the session:
    /// `harness::status` reports `observing` on it until the
    /// reseeded turn replaces this record.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub continues: bool,
    /// One delivered queue row whose cleanup failed. The promised next
    /// turn inherits its id so failing on that same row at startup cannot
    /// start another turn indefinitely.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reseed_queue_id: Option<String>,
    /// A finished turn that dropped its promised reseed and has not yet sent the
    /// completion that ends its exchange: stored by the write that drops
    /// `continues`, cleared once that completion is sent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub owes_completion: bool,
    /// Observers that notify the session whose fire this turn's own queue
    /// drain delivered: their claimed record can outlive the delivery, and
    /// must not park this turn. Read from records stored before the rename
    /// under `took_wakes` (only one of the two names is ever stored).
    #[serde(default, alias = "took_wakes", skip_serializing_if = "Vec::is_empty")]
    pub fired_observers: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub watermark_entry_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_request_id: Option<String>,
    pub options: TurnOptions,
    #[serde(default)]
    pub calls: BTreeMap<String, CallCheckpoint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<ParentLink>,
    /// Display-only parent for parentless spawns (no live parent turn):
    /// lets worker-registered `turn-completed` / `turn-started`
    /// `parent_session_id` filters match those children too, and the console
    /// nest them. Never set alongside `parent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_parent_session_id: Option<String>,
    /// Digests of the functions this session's policy permits, as it last
    /// acknowledged them ([`FunctionsSnapshot::permitted_digests`]). One that
    /// changed or left by generate time appends a registry-change notice so
    /// session-cached contracts get re-fetched; a function that only joined,
    /// or one the session cannot call, never reaches it.
    ///
    /// [`FunctionsSnapshot::permitted_digests`]: crate::discovery::FunctionsSnapshot::permitted_digests
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub functions_acknowledged: Option<Vec<u32>>,
    /// Function contracts whose exact full source result was retained in the
    /// most recently assembled model context for this session, keyed by
    /// `call::contract_key(namespace, id)`; rows from engines without
    /// namespaced info keep the bare id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub function_contract_ledger: BTreeMap<String, FunctionContractLedgerEntry>,
    /// Identical failures this turn, keyed by the digest of
    /// `[namespace, function_id, arguments]`: an entry that reaches the repeat limit
    /// makes the next identical call fail locally instead of re-running the target.
    /// A success clears its entry, a root move clears all; every new turn starts
    /// empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub failed_calls: BTreeMap<String, FailedCall>,
    /// Last effective names-only skill view admitted to the transcript.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill_ack: Option<SkillAck>,
    /// Whether this session has begun a model generation under the new skill
    /// context. Before then, first availability may still become the baseline.
    #[serde(default)]
    pub skills_started: bool,
    /// Latest generation's context accounting (also stored under
    /// `harness_context/<session_id>` once the generation completes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_snapshot: Option<crate::context_snapshot::ContextSnapshotV1>,
    /// What dynamic pre_generate hooks added to the system prompt on the
    /// session's last prompt-only measurement (carried into the next turn);
    /// sizes the next step's assembly reservation. `context_snapshot.categories.hook_guidance` cannot carry
    /// it: exact provider counts fold it into `system_prompt`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_generate_hook_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_error: Option<String>,
    /// Why a `completed` turn stopped when it was not the model's own
    /// end-of-turn: `max_turns` when the step cap ended it. Absent for an
    /// ordinary completion, so `status: completed` alone never hides an
    /// exhausted budget from a lean `harness::status` reader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<String>,
    /// Why a `failed` turn failed, machine-readable; absent on any other turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<TurnFailure>,
    /// The Claude Code account this turn runs on and why (chat-projects D139),
    /// resolved once at its start and frozen: it is also written into
    /// `options.provider_options["claude-code"].account`. Absent for any other
    /// provider, and with no tmux worker to resolve it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<crate::accounts::TurnAccount>,
    /// The autocompact setting this turn follows (chat-projects phase 3),
    /// resolved at its first step: the inline budget it sends and the
    /// threshold its snapshot marks. Absent before the first step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autocompact: Option<crate::autocompact::TurnAutocompact>,
    /// The compaction the end of this turn runs (D158), while it runs: the
    /// record stays `running`, so sends queue, and a side chat reads its
    /// reply as final.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compacting: Option<String>,
    /// A Stop abandoned the compaction at the end of this turn. It stopped
    /// the compaction only: the reply was already final, and a message
    /// queued during it keeps its continuation, so `harness::stop` never takes
    /// that continuation back. `written_at` then holds the stamp of that Stop:
    /// only a later one stops the turn it seeds.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub compaction_stopped: bool,
    /// Function ids the spawn granted at dispatch level only (the discovery
    /// pair, the skills fetch): callable by id, never surfaced as native
    /// tools, so a narrowed child's toolset stays exactly its work functions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dispatch_only_functions: Vec<String>,
    /// The native tool names of the step's last generate request. Its reply,
    /// replayed too, is resolved through these, never through a newer registry.
    /// shortcut: one row per tool not named by its bare id, written on every
    /// turn write; keep only the names the reply used if that grows.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub native_names: crate::policy::NativeNames,
    #[serde(default)]
    pub validation_retries: u32,
    /// Transient resumes spent on retryable failures in a row: a generation
    /// that succeeds ends the streak, so `max_transient_resumes` bounds each
    /// streak rather than the whole turn.
    #[serde(default)]
    pub transient_resumes: u32,
    /// Every transient resume this turn spent, across streaks. It numbers the
    /// recovery and nudge transcript entries, which the store dedupes by id.
    #[serde(default)]
    pub transient_resumes_total: u32,
    /// Replies in a row cut at the output limit before any call or text that
    /// the turn went on after. Any other reply resets it; a failed generation
    /// is no reply and leaves it, so a retried error gives no more cuts.
    #[serde(default)]
    pub length_cuts: u32,
    /// The provider refused this turn's provider-native JSON schema before
    /// producing anything (a `oneOf` Anthropic does not take, say): the
    /// turn's later steps use `submit_result`. Set once, so a refused schema
    /// is retried that way at most once.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub native_json_refused: bool,
    /// The step whose `harness::ask` was accepted (its card is shown). Read
    /// back to end the turn on the question, also when the step is
    /// redelivered after a crash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask_step: Option<u64>,
    /// The step in which a `harness::ask` was last decided, accepted OR
    /// refused. Read back to refuse any further ask in that step (one per
    /// step), also when the step is redelivered after a crash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask_seen_step: Option<u64>,
    /// Under the text contract, the reply text of the last step whose only
    /// calls were `harness::todo` lists and that went on to the model. If the step
    /// after it ends with no text, the turn completes with this reply instead
    /// of an empty result. Reset by every step with calls, except
    /// list-only steps with no text, and by a newly read user message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_reply: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// What a turn may do without asking. Set by the harness, never by a caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AtMost {
    /// It asks as in the mode `manual`, and "always allow" does not count. A
    /// value this harness does not know counts as this one.
    #[serde(other)]
    Ask,
}

impl AtMost {
    /// The stricter of two.
    pub fn stricter(a: Option<Self>, b: Option<Self>) -> Option<Self> {
        a.or(b)
    }
}

/// What a new turn is held to. Decided in one place, where every turn starts
/// (`send::seed_new`), so a way to start one that says nothing keeps the mark.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Held {
    /// To what the session's turn before it was.
    #[default]
    AsTheTurnBefore,
    /// To this: whoever starts it knows where it comes from. `None` is a turn
    /// the person's own message starts, or one that knows what it answers.
    To(Option<AtMost>),
    /// To what the turn that sends it is, and to what the session's turn before
    /// it was: no message from another session loosens anything.
    Also(Option<AtMost>),
}

impl Held {
    /// What the turn `from` hands on with a message or a task.
    pub fn by(from: Option<&TurnRecord>) -> Self {
        Self::Also(from.and_then(|turn| turn.at_most))
    }

    /// The mark it brings along itself.
    pub fn known(self) -> Option<AtMost> {
        match self {
            Self::AsTheTurnBefore => None,
            Self::To(at_most) | Self::Also(at_most) => at_most,
        }
    }

    pub fn after(self, before: Option<&TurnRecord>) -> Option<AtMost> {
        let before = before.and_then(|turn| turn.at_most);
        match self {
            Self::AsTheTurnBefore => before,
            Self::To(at_most) => at_most,
            Self::Also(at_most) => AtMost::stricter(at_most, before),
        }
    }
}

/// The binding a notification of the harness's own is from.
pub fn notified_by(origin: Option<&Value>) -> Option<String> {
    origin?.get("binding")?.as_str().map(str::to_string)
}

impl TurnRecord {
    /// Note a message this turn takes in, in the order they come. `origin` is
    /// that of a notification the harness wrote itself. True when it changed
    /// something.
    pub fn take_in(&mut self, by_person: bool, origin: Option<&Value>) -> bool {
        let before = (self.last_from.clone(), self.opened_by.clone());
        self.last_from = notified_by(origin);
        if by_person {
            // A turn the person writes into is theirs from then on.
            self.opened_by = None;
        }
        before != (self.last_from.clone(), self.opened_by.clone())
    }

    /// Take over what `durable`, this turn's stored record, took in while the
    /// step generated: a message that skips the queue is noted only there.
    pub fn take_in_from(&mut self, durable: &TurnRecord) {
        self.last_from = durable.last_from.clone();
        self.opened_by = durable.opened_by.clone();
        self.limit(durable.at_most);
    }

    /// [`Self::at_most`] while the turn runs: what comes after it is not its.
    pub fn asks_first(&self) -> Option<AtMost> {
        self.at_most.filter(|_| !self.status.is_terminal())
    }

    /// Hold this turn to `at_most` too. True when that changed something.
    pub fn limit(&mut self, at_most: Option<AtMost>) -> bool {
        let before = self.at_most;
        self.at_most = AtMost::stricter(before, at_most);
        self.at_most != before
    }

    /// Whether a person's message came after this turn was stopped: the stop
    /// was not about it, so it gets a turn of its own. One that came before is
    /// dropped with the turn.
    pub fn written_after_stop(&self) -> bool {
        self.stopped_at.is_some_and(|at| self.written_since(at))
    }

    /// The sends this turn answers. None when it was stopped and nothing
    /// follows it: a client that never heard of its send makes it again, and
    /// that is what gets the message an answer.
    pub fn taken(&self) -> &[IdemRecord] {
        let stopped = self.abort || self.status == TurnStatus::Cancelled;
        if stopped && !self.written_after_stop() {
            return &[];
        }
        &self.sends
    }

    /// The send with transcript entry `entry_id`, when this turn took it in.
    pub fn took(&self, entry_id: &str) -> Option<&IdemRecord> {
        self.taken().iter().find(|send| send.entry_id == entry_id)
    }

    pub fn written_since(&self, at: i64) -> bool {
        self.written_at >= Some(at)
    }

    /// Whether this turn answers a message a person sent after the stop asked
    /// for at `at`, which then came for the turn before this one.
    pub fn began_after(&self, at: i64) -> bool {
        self.opened_at >= Some(at)
    }

    /// Whether a `harness::turn` step must still run for this record: a
    /// finished turn that still promises a reseed, or still owes its exchange's
    /// completion, needs its step delivered again, like a running one.
    pub fn awaits_step(&self) -> bool {
        self.status == TurnStatus::Running
            || (self.status.is_terminal() && (self.continues || self.owes_completion))
    }

    /// Function_call ids still awaiting a result (dispatched or pending).
    pub fn pending_call_ids(&self) -> Vec<String> {
        self.calls
            .iter()
            .filter(|(_, c)| matches!(c.state, CallState::Pending | CallState::Dispatched))
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Children targeted by this turn, regardless of checkpoint state or
    /// whether their session was created or reused (fire-and-forget spawns
    /// settle `Done` instantly). Feeds `harness::status` children and the stop
    /// cascade — stopping an already-finished child is a harmless no-op.
    pub fn spawned_children(&self) -> Vec<ParentLink> {
        self.calls
            .iter()
            .filter(|(_, c)| c.child_session_id.is_some() && c.child_turn_id.is_some())
            .map(|(call_id, c)| ParentLink {
                session_id: c.child_session_id.clone().unwrap_or_default(),
                turn_id: c.child_turn_id.clone().unwrap_or_default(),
                function_call_id: call_id.clone(),
            })
            .collect()
    }

    /// Number of child SESSIONS this turn actually created. Re-tasking an
    /// existing session still appears in [`Self::spawned_children`] for status
    /// and cancellation, but does not consume another fan-out slot.
    pub fn created_child_session_count(&self) -> usize {
        self.calls
            .values()
            .filter(|checkpoint| {
                checkpoint.child_session_id.is_some()
                    && checkpoint.child_turn_id.is_some()
                    && !checkpoint.child_session_reused
            })
            .count()
    }

    /// Drop what only a running turn reads, before the terminal write: done
    /// calls without a child, the per-turn failure counts, the steering
    /// watermark and the stream id. Open calls stay (deletion refuses a
    /// `Dispatched` one; verbose status lists pending ids) and so do calls with
    /// a child (status children, stop cascade). `seed_new` resets all of these
    /// for the next turn.
    pub(crate) fn slim_finished(&mut self) {
        self.calls.retain(|_, c| {
            c.state != CallState::Done || c.child_session_id.is_some() || c.child_turn_id.is_some()
        });
        self.failed_calls.clear();
        self.watermark_entry_id = None;
        self.stream_request_id = None;
    }
}

/// `harness::send` webhook dedupe record (`harness_idem/<idempotency_key>`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct IdemRecord {
    pub session_id: String,
    pub turn_id: String,
    pub entry_id: String,
    pub ts: i64,
    /// The message was a person's own (`harness::send`'s registered entry
    /// classed it so): the boot heal takes such a message, whatever its
    /// text, as the answer to the iii model's card it follows.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub person: bool,
}

impl IdemRecord {
    /// The record of `message`, that turn `turn_id` takes in. `person`: a
    /// person sent it.
    pub(crate) fn of(
        session_id: &str,
        turn_id: &str,
        entry_id: &str,
        message: &AgentMessage,
        person: bool,
    ) -> Self {
        let has_text = matches!(message, AgentMessage::User(user)
            if !ContentBlock::join_text(&user.content).trim().is_empty());
        Self {
            session_id: session_id.to_string(),
            turn_id: turn_id.to_string(),
            entry_id: entry_id.to_string(),
            ts: AgentMessage::now_ms(),
            person: person && has_text,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_turn_knows_which_observer_opened_it() {
        let origin = json!({ "notification": true, "binding": "sub_1" });
        let mut turn = record();
        assert!(turn.take_in(false, Some(&origin)));
        assert_eq!(turn.last_from.as_deref(), Some("sub_1"));
        assert_eq!(turn.opened_by, None, "one that joins did not open it");
        assert!(!turn.take_in(false, Some(&origin)), "nothing new");
        // A step that generated meanwhile takes it over from the store.
        let mut stale = record();
        stale.take_in_from(&turn);
        assert_eq!(stale.last_from, turn.last_from);
        // A turn the person writes into is theirs.
        turn.opened_by = Some("sub_1".into());
        assert!(turn.take_in(true, None));
        assert_eq!(turn.opened_by, None);
    }

    #[test]
    fn a_limit_stays_until_the_turn_ends() {
        let mut turn = record();
        assert!(!turn.limit(None));
        assert_eq!(serde_json::to_value(&turn).unwrap().get("at_most"), None);
        assert!(turn.limit(Some(AtMost::Ask)));
        turn.take_in(true, None);
        assert!(!turn.limit(None));
        assert_eq!(turn.at_most, Some(AtMost::Ask));
        assert_eq!(serde_json::to_value(&turn).unwrap()["at_most"], "ask");
    }

    /// Prevents: a value from a later harness allowing more than asking.
    #[test]
    fn an_unknown_limit_asks() {
        for value in ["ask", "auto"] {
            let at_most: AtMost = serde_json::from_value(json!(value)).unwrap();
            assert_eq!(at_most, AtMost::Ask);
        }
    }

    /// Prevents: a harness that cannot read the turns or the observers another
    /// version stored, after an update or a rollback.
    #[test]
    fn a_turn_reads_with_fields_it_does_not_know_and_without_new_ones() {
        let mut stored = serde_json::to_value(record()).unwrap();
        for new in ["opened_by", "last_from", "asked_marked"] {
            assert_eq!(stored.get(new), None, "{new} is left out while empty");
        }
        stored["from_a_later_harness"] = json!({ "x": 1 });
        let read: TurnRecord = serde_json::from_value(stored).unwrap();
        assert_eq!((read.opened_by, read.last_from), (None, None));
    }

    #[test]
    fn a_ledger_row_stores_a_repeat_count_only_when_there_is_one() {
        let legacy = json!({
            "contract_digest": "digest",
            "source_function_call_id": "call_1",
            "source_content_digest": "content",
            "eligible": true
        });
        let row: FunctionContractLedgerEntry = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(
            row.repeats, 0,
            "a row stored before the count reads as zero"
        );
        assert_eq!(
            serde_json::to_value(&row).unwrap(),
            legacy,
            "a zero count is not stored"
        );

        let counted = FunctionContractLedgerEntry { repeats: 2, ..row };
        let stored = serde_json::to_value(&counted).unwrap();
        assert_eq!(stored["repeats"], 2);
        assert_eq!(
            serde_json::from_value::<FunctionContractLedgerEntry>(stored).unwrap(),
            counted
        );
    }

    pub(crate) fn record() -> TurnRecord {
        TurnRecord {
            turn_id: "t_1".into(),
            session_id: "s_1".into(),
            recall_context: None,
            recall_sent: false,
            status: TurnStatus::AwaitingFunctions,
            step: 2,
            turn_count: 1,
            depth: 0,
            message_preview: None,
            abort: false,
            exchange_finished: false,
            continues: false,
            owes_completion: false,
            reseed_queue_id: None,
            fired_observers: Vec::new(),
            watermark_entry_id: None,
            stream_request_id: None,
            options: TurnOptions {
                model: "m".into(),
                provider: None,
                system_prompt: None,
                skills_prompt: None,
                skill_context: None,
                max_turns: 16,
                max_output_tokens: None,
                max_total_tokens: None,
                max_cost_usd: None,
                budget_root_session_id: None,
                budget_ledger: None,
                thinking_level: None,
                provider_options: None,
                output: OutputContract::Text,
                functions: None,
                metadata: None,
                agent: None,
                max_validation_retries: 2,
                max_transient_resumes: 1,
                preloaded_contracts: None,
                seeded_contracts: None,
                agent_extensions: Vec::new(),
                system_prompt_ref: None,
                response_language: None,
                composer_args: None,
                carry_on: false,
                news: false,
                carry_on_at: None,
            },
            calls: Default::default(),
            parent: None,
            display_parent_session_id: None,
            functions_acknowledged: None,
            function_contract_ledger: Default::default(),
            failed_calls: Default::default(),
            skill_ack: None,
            skills_started: false,
            context_snapshot: None,
            pre_generate_hook_tokens: None,
            result: None,
            result_error: None,
            stop_reason: None,
            failure: None,
            account: None,
            autocompact: None,
            compacting: None,
            compaction_stopped: false,
            stopped_at: None,
            stopped_by: None,
            written_at: None,
            opened_at: None,
            opened_by: None,
            last_from: None,
            at_most: None,
            asked_marked: false,
            asked_now: false,
            sends: Vec::new(),
            dispatch_only_functions: Vec::new(),
            native_names: Default::default(),
            validation_retries: 0,
            transient_resumes: 0,
            transient_resumes_total: 0,
            length_cuts: 0,
            native_json_refused: false,
            ask_step: None,
            ask_seen_step: None,
            kept_reply: None,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn fired_observers_reads_records_stored_under_took_wakes() {
        // A record stored before the rename carries the list as `took_wakes`.
        let mut legacy = serde_json::to_value(record()).unwrap();
        legacy["took_wakes"] = json!(["sub_1"]);
        let decoded: TurnRecord = serde_json::from_value(legacy).unwrap();
        assert_eq!(decoded.fired_observers, ["sub_1"]);

        // New records write only the new name.
        let wire = serde_json::to_value(&decoded).unwrap();
        assert_eq!(wire["fired_observers"], json!(["sub_1"]));
        assert!(wire.get("took_wakes").is_none(), "{wire}");
    }

    #[test]
    fn failure_is_omitted_when_unset_and_defaults_on_legacy_records() {
        // A record written before the field existed has no `failure` key.
        let legacy = serde_json::to_value(record()).unwrap();
        assert!(legacy.get("failure").is_none(), "{legacy}");
        let decoded: TurnRecord = serde_json::from_value(legacy).unwrap();
        assert_eq!(decoded.failure, None);

        let failed = TurnRecord {
            status: TurnStatus::Failed,
            failure: Some(TurnFailure {
                code: "router/provider_transient".into(),
                retryable: true,
                details: None,
            }),
            ..record()
        };
        let wire = serde_json::to_value(&failed).unwrap();
        assert_eq!(
            wire["failure"],
            json!({"code": "router/provider_transient", "retryable": true})
        );
        let decoded: TurnRecord = serde_json::from_value(wire).unwrap();
        assert_eq!(decoded.failure, failed.failure);
    }

    #[test]
    fn a_step_is_awaited_while_running_or_while_a_finished_turn_promises_one() {
        let with = |status, continues| TurnRecord {
            status,
            continues,
            ..record()
        };
        assert!(with(TurnStatus::Running, false).awaits_step());
        assert!(with(TurnStatus::Completed, true).awaits_step());
        assert!(!with(TurnStatus::Completed, false).awaits_step());
        assert!(!with(TurnStatus::Cancelled, false).awaits_step());
        assert!(!with(TurnStatus::AwaitingFunctions, false).awaits_step());
        let owing = |status| TurnRecord {
            status,
            owes_completion: true,
            ..record()
        };
        assert!(owing(TurnStatus::Completed).awaits_step());
        assert!(!owing(TurnStatus::AwaitingFunctions).awaits_step());
    }

    /// Only what waited in the queue before the stop is dropped with the turn.
    #[test]
    fn a_stop_covers_only_what_a_person_wrote_before_it() {
        let after = |stopped_at: Option<i64>, written_at: Option<i64>| {
            let mut turn = record();
            (turn.stopped_at, turn.written_at) = (stopped_at, written_at);
            turn.written_after_stop()
        };
        assert!(!after(Some(5), Some(4)));
        assert!(after(Some(5), Some(6)));
        assert!(!after(Some(5), None));
        assert!(!after(None, Some(4)));
    }

    #[test]
    fn ask_seen_step_is_omitted_when_unset_and_defaults_on_legacy_records() {
        let value = serde_json::to_value(record()).unwrap();
        assert!(value.get("ask_seen_step").is_none(), "{value}");

        let mut legacy = value.clone();
        legacy.as_object_mut().unwrap().remove("ask_seen_step");
        let decoded: TurnRecord = serde_json::from_value(legacy).unwrap();
        assert_eq!(decoded.ask_seen_step, None);

        let seen = TurnRecord {
            ask_seen_step: Some(4),
            ..record()
        };
        let wire = serde_json::to_value(&seen).unwrap();
        assert_eq!(wire["ask_seen_step"], json!(4));
        let decoded: TurnRecord = serde_json::from_value(wire).unwrap();
        assert_eq!(decoded.ask_seen_step, Some(4));
    }

    #[test]
    fn ask_step_is_omitted_when_unset_and_defaults_on_legacy_records() {
        let value = serde_json::to_value(record()).unwrap();
        assert!(value.get("ask_step").is_none(), "{value}");

        let mut legacy = value.clone();
        legacy.as_object_mut().unwrap().remove("ask_step");
        let decoded: TurnRecord = serde_json::from_value(legacy).unwrap();
        assert_eq!(decoded.ask_step, None);

        let asked = TurnRecord {
            ask_step: Some(3),
            ..record()
        };
        let wire = serde_json::to_value(&asked).unwrap();
        assert_eq!(wire["ask_step"], json!(3));
        let decoded: TurnRecord = serde_json::from_value(wire).unwrap();
        assert_eq!(decoded.ask_step, Some(3));
    }

    #[test]
    fn legacy_turn_records_default_to_an_empty_function_contract_ledger() {
        let mut value = serde_json::to_value(record()).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .remove("function_contract_ledger");

        let decoded: TurnRecord = serde_json::from_value(value).unwrap();
        assert!(decoded.function_contract_ledger.is_empty());
    }

    #[test]
    fn failed_calls_are_omitted_when_empty_and_default_on_legacy_records() {
        let value = serde_json::to_value(record()).unwrap();
        assert!(value.get("failed_calls").is_none());

        let decoded: TurnRecord = serde_json::from_value(value).unwrap();
        assert!(decoded.failed_calls.is_empty());
    }

    #[test]
    fn legacy_contract_ledger_entries_default_to_ineligible() {
        let decoded: FunctionContractLedgerEntry = serde_json::from_value(serde_json::json!({
            "contract_digest": "contract",
            "source_function_call_id": "call-1",
            "source_content_digest": "content"
        }))
        .unwrap();

        assert!(!decoded.eligible);
    }

    fn cp(state: CallState, child: Option<&str>, reused: bool) -> CallCheckpoint {
        CallCheckpoint {
            state,
            function_id: Some("harness::spawn".into()),
            entry_id: None,
            child_session_id: child.map(|s| s.to_string()),
            child_turn_id: child.map(|_| "t_child".to_string()),
            child_session_reused: reused,
            held_by: None,
            held_arguments: None,
            reconciled: None,
            pending_timeout_ms: None,
            pending_at: None,
            namespace: None,
        }
    }

    #[test]
    fn a_checkpoint_keeps_the_call_namespace_and_old_records_have_none() {
        let mut held = cp(CallState::Pending, None, false);
        held.namespace = Some("laptop".into());
        let stored = serde_json::to_value(&held).unwrap();
        assert_eq!(stored["namespace"], "laptop");
        assert_eq!(
            serde_json::from_value::<CallCheckpoint>(stored).unwrap(),
            held
        );
        let old: CallCheckpoint =
            serde_json::from_value(json!({ "state": "pending", "function_id": "shell::exec" }))
                .unwrap();
        assert_eq!(old.namespace, None);
    }

    #[test]
    fn filesystem_root_reads_the_metadata_key() {
        let mut r = record();
        r.options.metadata =
            Some(json!({ "fs_scope": { "root": "/work/p" }, "message_id": "m_1" }));
        assert_eq!(r.options.filesystem_root(), Some("/work/p"));
    }

    #[test]
    fn filesystem_root_is_none_without_metadata_or_key_or_string() {
        let mut r = record();
        assert_eq!(r.options.filesystem_root(), None);
        r.options.metadata = Some(json!({ "message_id": "m_1" }));
        assert_eq!(r.options.filesystem_root(), None);
        r.options.metadata = Some(json!({ "fs_scope": { "root": 7 } }));
        assert_eq!(r.options.filesystem_root(), None);
    }

    #[test]
    fn pending_call_ids_lists_dispatched_and_pending() {
        let mut r = record();
        r.calls.insert("a".into(), cp(CallState::Done, None, false));
        r.calls
            .insert("b".into(), cp(CallState::Pending, None, false));
        r.calls
            .insert("c".into(), cp(CallState::Dispatched, None, false));
        let mut ids = r.pending_call_ids();
        ids.sort();
        assert_eq!(ids, vec!["b", "c"]);
    }

    #[test]
    fn spawned_children_lists_every_checkpoint_with_child_ids() {
        let mut r = record();
        // Legacy parked spawn (pre-deploy record).
        r.calls
            .insert("a".into(), cp(CallState::Pending, Some("s_child"), false));
        r.calls
            .insert("b".into(), cp(CallState::Pending, None, false)); // hook hold, no child
        // Fire-and-forget spawn: Done instantly, still counts.
        r.calls
            .insert("c".into(), cp(CallState::Done, Some("s_done"), true));
        let children = r.spawned_children();
        assert_eq!(children.len(), 2);
        assert_eq!(children[0].session_id, "s_child");
        assert_eq!(children[0].function_call_id, "a");
        assert_eq!(children[1].session_id, "s_done");
        assert_eq!(children[1].function_call_id, "c");
        assert_eq!(r.created_child_session_count(), 1);
    }

    #[test]
    fn reused_sessions_do_not_consume_fanout_slots() {
        let mut r = record();
        r.calls
            .insert("fresh".into(), cp(CallState::Done, Some("s_child"), false));
        for n in 0..8 {
            r.calls.insert(
                format!("reuse-{n}"),
                cp(CallState::Done, Some("s_child"), true),
            );
        }
        assert_eq!(r.spawned_children().len(), 9);
        assert_eq!(r.created_child_session_count(), 1);
    }

    #[test]
    fn slim_finished_keeps_children_and_open_calls() {
        let mut r = record();
        r.calls
            .insert("done".into(), cp(CallState::Done, None, false));
        r.calls.insert(
            "done_child".into(),
            cp(CallState::Done, Some("s_child"), false),
        );
        r.calls
            .insert("pending".into(), cp(CallState::Pending, None, false));
        r.calls
            .insert("dispatched".into(), cp(CallState::Dispatched, None, false));
        r.failed_calls.insert(
            "digest".into(),
            FailedCall {
                error_digest: "e".into(),
                count: 2,
            },
        );
        r.watermark_entry_id = Some("e_watermark".into());
        r.stream_request_id = Some("req_1".into());
        let children = r.spawned_children();
        let pending = r.pending_call_ids();

        r.slim_finished();

        assert_eq!(
            r.calls.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["dispatched", "done_child", "pending"]
        );
        assert!(r.failed_calls.is_empty());
        assert_eq!(r.watermark_entry_id, None);
        assert_eq!(r.stream_request_id, None);
        // `harness::status` builds `children` and verbose
        // `pending_function_calls` from these; both are unchanged.
        assert_eq!(r.spawned_children(), children);
        assert_eq!(r.pending_call_ids(), pending);
    }

    #[test]
    fn legacy_spawn_checkpoint_counts_as_a_session_creation() {
        let checkpoint: CallCheckpoint = serde_json::from_value(json!({
            "state": "done",
            "function_id": "harness::spawn",
            "child_session_id": "s_child",
            "child_turn_id": "t_child"
        }))
        .unwrap();
        assert!(!checkpoint.child_session_reused);

        let mut r = record();
        r.calls.insert("legacy".into(), checkpoint);
        assert_eq!(r.created_child_session_count(), 1);
    }

    #[test]
    fn turn_record_round_trips_through_json() {
        let mut r = record();
        r.calls
            .insert("a".into(), cp(CallState::Pending, Some("s_child"), false));
        // Populate the pending-spawn fields so the round trip exercises them
        // with values, not just their skip-if-none defaults.
        r.display_parent_session_id = Some("s_display_parent".into());
        let back: TurnRecord = serde_json::from_value(serde_json::to_value(&r).unwrap()).unwrap();
        assert_eq!(back, r);
    }

    #[test]
    fn defaults_fill_in_for_a_minimal_record() {
        // A record persisted before optional fields existed still parses.
        let minimal = json!({
            "turn_id": "t_1", "session_id": "s_1", "status": "running",
            "step": 0, "turn_count": 0, "depth": 0,
            "options": { "model": "m", "max_turns": 16 },
            "created_at": 1, "updated_at": 1
        });
        let r: TurnRecord = serde_json::from_value(minimal).unwrap();
        assert!(!r.abort);
        assert!(r.calls.is_empty());
        assert_eq!(r.options.max_validation_retries, 2);
        assert_eq!(r.options.max_transient_resumes, 3);
        assert_eq!(r.transient_resumes, 0);
        assert_eq!(r.length_cuts, 0);
        assert_eq!(r.options.output, OutputContract::Text);
        assert_eq!(r.options.skill_context, None);
        assert_eq!(r.skill_ack, None);
        assert!(!r.skills_started);
        assert_eq!(r.options.agent, None);
        assert_eq!(r.options.preloaded_contracts, None);
        assert_eq!(r.options.seeded_contracts, None);
        assert!(r.options.agent_extensions.is_empty());
        assert_eq!(r.options.response_language, None);
        assert_eq!(r.options.composer_args, None);
    }

    #[test]
    fn composer_args_round_trip_and_stay_off_the_wire_when_absent() {
        let mut r = record();
        assert!(
            serde_json::to_value(&r.options)
                .unwrap()
                .get("composer_args")
                .is_none()
        );
        r.options.composer_args = Some("approve=on finish=pr".into());
        let value = serde_json::to_value(&r).unwrap();
        assert_eq!(value["options"]["composer_args"], "approve=on finish=pr");
        assert_eq!(serde_json::from_value::<TurnRecord>(value).unwrap(), r);
    }

    #[test]
    fn agent_identity_round_trips_and_stays_off_the_wire_when_absent() {
        let mut r = record();
        assert!(
            !serde_json::to_value(&r.options)
                .unwrap()
                .as_object()
                .unwrap()
                .contains_key("agent")
        );
        r.options.agent = Some(AgentIdentity {
            id: "tech-leader".into(),
            name: Some("Tech Leader".into()),
            icon: Some("agent".into()),
            color: Some("purple".into()),
            functions_policy: Some(FunctionPolicy {
                allow: vec!["state::get".into()],
                deny: vec!["shell::*".into()],
                expose: ExposeMode::AgentCall,
                ..Default::default()
            }),
        });
        let back: TurnRecord = serde_json::from_value(serde_json::to_value(&r).unwrap()).unwrap();
        assert_eq!(back, r);
    }

    #[test]
    fn new_skill_context_and_ack_round_trip() {
        let mut r = record();
        r.options.skill_context = Some(SkillContext {
            filter: Some(vec!["review".into()]),
            baseline: Some("<available_skills>review</available_skills>".into()),
            baseline_ref: None,
        });
        r.skill_ack = Some(SkillAck {
            generation: 3,
            fingerprint: Some("sha256:abc".into()),
            ids: Some(Box::new(vec!["review".into()])),
        });
        r.skills_started = true;

        let value = serde_json::to_value(&r).unwrap();
        assert_eq!(
            value["options"]["skill_context"]["filter"],
            json!(["review"])
        );
        assert_eq!(value["skill_ack"]["generation"], 3);
        let back: TurnRecord = serde_json::from_value(value).unwrap();
        assert_eq!(back, r);
    }

    #[test]
    fn response_language_round_trips_and_is_adopted_only_when_unset() {
        let english = ResponseLanguage {
            code: "eng".into(),
            name: "English".into(),
        };
        let mut r = record();
        assert!(
            serde_json::to_value(&r.options)
                .unwrap()
                .get("response_language")
                .is_none()
        );
        r.options.response_language = Some(english.clone());
        let value = serde_json::to_value(&r).unwrap();
        assert_eq!(
            value["options"]["response_language"],
            json!({ "code": "eng", "name": "English" })
        );
        assert_eq!(serde_json::from_value::<TurnRecord>(value).unwrap(), r);

        let mut running = record().options;
        let mut incoming = record().options;
        assert!(!running.adopt_response_language_from(&incoming));
        incoming.response_language = Some(english.clone());
        assert!(running.adopt_response_language_from(&incoming));
        assert_eq!(running.response_language, Some(english));
        incoming.response_language = Some(ResponseLanguage {
            code: "spa".into(),
            name: "Spanish".into(),
        });
        assert!(
            !running.adopt_response_language_from(&incoming),
            "a pinned language never changes on a merge"
        );
        assert_eq!(running.response_language.unwrap().name, "English");
    }

    fn scoped(fs_scope: Value) -> TurnOptions {
        let mut options = record().options;
        options.metadata = Some(json!({ "trace": "keep", "fs_scope": fs_scope }));
        options
    }

    #[test]
    fn a_send_can_only_narrow_its_boundary() {
        assert!(scoped(json!({ "root": "/repo", "boundary": "workspace" })).keeps_to_folder());
        for other in [
            json!({ "root": "/repo" }),
            json!({ "root": "/repo", "boundary": "configured_roots" }),
            json!({ "root": "/repo", "boundary": "Workspace" }),
            json!({ "root": "/repo", "boundary": true }),
            json!("workspace"),
        ] {
            assert!(!scoped(other.clone()).keeps_to_folder(), "{other}");
        }
        assert!(!record().options.keeps_to_folder());
    }

    #[test]
    fn a_session_held_to_its_folder_stays_held_when_the_folder_moves() {
        let held = scoped(json!({ "root": "/repo", "boundary": "workspace" }));

        let mut moved = held.clone();
        moved.set_filesystem_root("/repo.feat");
        assert_eq!(
            moved.metadata.as_ref().unwrap()["fs_scope"],
            json!({ "root": "/repo.feat", "boundary": "workspace" })
        );

        // The next turn's own scope: omitted, named without the boundary, or
        // cleared. None of them lets go, and none is left without a root.
        for (next, root) in [
            (json!({ "root": "/other" }), "/other"),
            (
                json!({ "root": "/other", "boundary": "configured_roots" }),
                "/other",
            ),
            (json!({}), "/repo"),
            (json!({ "boundary": "workspace" }), "/repo"),
        ] {
            let mut next = scoped(next);
            assert!(next.keep_to_folder_as(&held));
            assert!(next.keeps_to_folder());
            assert_eq!(next.filesystem_root(), Some(root));
            assert_eq!(next.metadata.as_ref().unwrap()["trace"], "keep");
            assert!(!next.keep_to_folder_as(&held), "nothing left to change");
        }

        let mut free = scoped(json!({ "root": "/repo" }));
        assert!(!free.keep_to_folder_as(&scoped(json!({ "root": "/repo" }))));
        assert!(!free.keeps_to_folder());
    }

    #[test]
    fn a_held_turn_stays_held_where_a_message_moves_it() {
        let mut running = scoped(json!({ "root": "/repo", "boundary": "workspace" }));
        assert!(!running.refresh_filesystem_root_from(&scoped(json!({ "root": "/repo" }))));
        assert!(running.refresh_filesystem_root_from(&scoped(json!({ "root": "/repo/a" }))));
        assert_eq!(running.filesystem_root(), Some("/repo/a"));
        assert!(running.keeps_to_folder());
    }

    #[test]
    fn a_held_turn_moves_only_inside_its_folder() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name).to_str().unwrap().to_string();
        std::fs::create_dir_all(path("repo/a")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(folder.path(), path("repo/up")).unwrap();
        let hold = |scope: Value| scoped(scope).hold();
        let held = hold(json!({ "root": path("repo"), "boundary": "workspace" })).unwrap();
        for inside in ["repo", "repo/", "repo/a", "repo/new"] {
            assert!(held.may_move_to(&path(inside)), "{inside}");
        }
        for outside in ["", "other", "repo-2", "repo/../other", "repo/up"] {
            assert!(!held.may_move_to(&path(outside)), "{outside}");
        }
        assert!(!held.may_move_to("/"));
        assert!(!held.may_move_to("a"));

        // Held to no folder: any would be one more.
        let nowhere = hold(json!({ "boundary": "workspace" })).unwrap();
        assert!(!nowhere.may_move_to(&path("repo")));
        assert_eq!(hold(json!({ "root": path("repo") })), None);
    }

    #[test]
    fn refresh_filesystem_root_updates_only_when_incoming_has_scope() {
        let mut existing = record().options;
        existing.metadata = Some(json!({ "trace": "keep", "fs_scope": { "root": "/old" } }));

        let mut incoming = existing.clone();
        incoming.metadata = Some(json!({ "fs_scope": { "root": "/new" }, "ignored": true }));

        assert!(existing.refresh_filesystem_root_from(&incoming));
        assert_eq!(existing.filesystem_root(), Some("/new"));
        assert_eq!(
            existing
                .metadata
                .as_ref()
                .and_then(|m| m.get("trace"))
                .and_then(Value::as_str),
            Some("keep")
        );

        let mut no_scope = incoming;
        no_scope.metadata = Some(json!({ "other": "/ignored" }));
        assert!(!existing.refresh_filesystem_root_from(&no_scope));
        assert_eq!(existing.filesystem_root(), Some("/new"));
    }
}
