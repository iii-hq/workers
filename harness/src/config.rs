//! Operator-facing runtime configuration (Path B — configuration worker).
//!
//! The authoritative value comes from the `configuration` worker at boot
//! (see [`crate::configuration`]); a `--config` YAML file, when passed, only
//! SEEDS the initial registration. Every field has a serde default so an empty
//! object yields a fully-populated config.
//!
//! Hot-reload is the default: every numeric knob is read from the live
//! snapshot per call, and the one STRUCTURAL field — `sweep_expression`, the
//! cron binding for the pending-call sweep — is re-bound live on change
//! (register the new binding, then unregister the old). Nothing requires a
//! restart.

use schemars::JsonSchema;
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::types::turn::FunctionPolicy;

/// How [`WorkerConfig::call_reconciliation`] repairs malformed call arguments.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CallReconciliation {
    /// Dispatch arguments exactly as the model wrote them.
    Off,
    /// Lossless repairs only: parse stringified JSON the schema rejects.
    Coerce,
    /// `coerce`, then ask the judge worker (when deployed) about the rest.
    #[default]
    Judge,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkerConfig {
    /// Default per-turn generate-step cap when a send omits `max_turns`.
    #[serde(default = "default_max_turns")]
    pub default_max_turns: u32,

    /// Default wait guard for a parked pending call (sub-agent / hook hold)
    /// before the sweep resolves it with an error. Milliseconds.
    #[serde(default = "default_pending_timeout_ms")]
    pub default_pending_timeout_ms: u64,

    /// Sub-agent depth budget: `harness::spawn` past this is refused.
    #[serde(default = "default_max_depth")]
    pub max_depth: u32,

    /// Fan-out budget: child sessions created by a turn past this are refused;
    /// appending work to an existing eligible session does not consume a slot.
    #[serde(default = "default_max_children")]
    pub max_children: u32,

    /// Output-contract validation retries before a best-effort finalise.
    #[serde(default = "default_max_validation_retries")]
    pub max_validation_retries: u32,

    /// Retryable provider/router failures in a row to recover from the
    /// preserved transcript before the turn is marked failed; a successful
    /// generation resets the count. Transport retries remain owned by
    /// llm-router.
    #[serde(default = "default_max_transient_resumes")]
    pub max_transient_resumes: u32,

    /// Capture-time byte cap on a function result (`content` + `details`);
    /// over it, an elision marker replaces the result. 0 disables, values
    /// under 1 KiB are raised to 1 KiB (MOT-4498).
    #[serde(default = "default_max_result_bytes")]
    pub max_result_bytes: usize,

    /// Send the system prompt to `router::chat` as `system_sections` (the
    /// frozen profile/identity prefix, then the per-session context) plus a
    /// `cache_intent` digest, so cache-aware providers can route every session
    /// on the same profile to one prefix entry — where the provider supports it
    /// and the prefix meets its minimum cacheable size (MOT-4798). `false`
    /// sends the flat string only.
    #[serde(default = "default_prompt_cache_sections")]
    pub prompt_cache_sections: bool,

    /// Tell every agent to end its git commit messages with a
    /// `Co-authored-by: iii harness (<model>) <noreply@iii.dev>` trailer
    /// naming the turn's model (MOT-5364). A session-context instruction, so
    /// best-effort: it reaches every path the agent commits through, but
    /// nothing rewrites a commit that omits it. `false` drops the line.
    #[serde(default = "default_co_author")]
    pub co_author: bool,

    /// Repair malformed function-call arguments against the target's request
    /// schema before dispatch (MOT-4847). `coerce` parses values the model
    /// sent as stringified JSON (`"true"`, `"[...]"`, `"{...}"`) where the
    /// schema wants another type; `judge` also asks `judge::evaluate`, when
    /// it is deployed, to settle renamed keys, off-enum values and unknown
    /// fields; `off` dispatches arguments exactly as written.
    #[serde(default)]
    pub call_reconciliation: CallReconciliation,

    /// TTL for `harness_idem` webhook-dedupe rows. Seconds.
    #[serde(default = "default_idem_ttl_secs")]
    pub idem_ttl_secs: u64,

    /// RPC timeout for `session::*` calls. Milliseconds.
    #[serde(default = "default_session_timeout_ms")]
    pub session_timeout_ms: u64,

    /// RPC timeout for `context::assemble`. Milliseconds.
    #[serde(default = "default_context_timeout_ms")]
    pub context_timeout_ms: u64,

    /// Outer budget for one `router::chat` stream. Milliseconds.
    #[serde(default = "default_router_timeout_ms")]
    pub router_timeout_ms: u64,

    /// RPC timeout for `engine::*` and generic `iii.call` dispatch.
    /// Milliseconds.
    #[serde(default = "default_dispatch_timeout_ms")]
    pub dispatch_timeout_ms: u64,

    /// Minimum interval between streamed `session::update-message` writes
    /// (delta coalescing). Milliseconds; 0 writes every delta.
    #[serde(default = "default_stream_coalesce_ms")]
    pub stream_coalesce_ms: u64,

    /// How many `harness-turn` steps the queue runs at once, across all
    /// sessions; one session's steps stay in order whatever the value. A step
    /// holds its slot for its whole model call, so past this many concurrent
    /// sessions steps wait in the queue. llm-router admits 64 provider calls
    /// at once, so a value above 64 only moves the wait there. Applies at the
    /// next harness start: redefining the queue live would abort the steps
    /// in flight.
    #[serde(default = "default_turn_queue_concurrency")]
    pub turn_queue_concurrency: u32,

    /// Cron expression (6-field) for the pending-call expiry sweep. The one
    /// structural field: a change replaces the `cron::on-tick` observer live.
    #[serde(default = "default_sweep_expression")]
    pub sweep_expression: String,

    /// Dispatch policy for a PARENTLESS spawn (a direct/CLI/console
    /// `harness::spawn`) whose request carries no `options.functions`.
    /// Children of live turns still inherit/subset the parent policy, and
    /// explicit options always win; spawned children additionally get the
    /// leaf control-plane denies unless `options.orchestrator` is set.
    /// Defaults to allowing every function; set to `null` explicitly to
    /// restore deny-all.
    #[serde(default = "default_functions")]
    pub default_functions: Option<FunctionPolicy>,

    /// Exact function ids allowed as a ceiling on every send to a session
    /// marked with `metadata.side_chat_question`. Client policies can narrow it.
    #[serde(default = "default_side_chat_functions")]
    pub side_chat_functions: Vec<String>,

    /// Working-directory root stamped onto the FIRST turn of a session whose
    /// send carries no `metadata.fs_scope.root`. Absent/null → the project
    /// directory: `III_COMPOSE_DIR` under Compose, else the process's working
    /// directory at boot. Not the cwd under Compose: a `path://` worker runs
    /// inside its own folder, not the project's (MOT-5340). The literal
    /// string `"off"` → never default (sessions stay
    /// unscoped unless the caller supplies a root); any other value → that
    /// path. Explicit roots on the send always win, and existing sessions are
    /// never retroactively scoped.
    #[serde(default)]
    pub default_filesystem_root: Option<String>,

    /// The boundary stamped on scoped `shell::*`/`coder::*` calls. `auto` →
    /// `workspace` iff the project has approval-gate, here or away, else
    /// `configured_roots`; `workspace` makes `fs_scope.root` plus the
    /// session's grants the boundary without approval-gate;
    /// `configured_roots` leaves it to the worker's own roots (the root only
    /// anchors relative paths).
    #[serde(default)]
    pub filesystem_boundary: crate::filesystem_scope::BoundaryMode,

    /// JSON file of the chat projects (`harness::projects`): named, coloured
    /// groups of folders. Resolved like every other worker path: absolute and
    /// `~/` paths are kept, relative paths resolve under `III_COMPOSE_DIR` (or
    /// the process cwd outside Compose). Until chat projects, this file held
    /// the saved-folder catalogue; at start the harness moves such a file to
    /// `folders_file_path` once. Changes take effect on the next project
    /// operation without restarting the worker.
    #[serde(default = "default_projects_file_path")]
    pub projects_file_path: String,

    /// JSON file of the saved-folder catalogue (`harness::folders`): the
    /// folders the IDE, the Chat and the console's folder pickers list.
    /// Resolved like `projects_file_path`; changes take effect on the next
    /// folder operation.
    #[serde(default = "default_folders_file_path")]
    pub folders_file_path: String,

    /// What an earlier harness stored here (`{ agent_writes }`, whether agents
    /// wrote conversation descriptions): read past and never written, so an
    /// entry that holds it still boots. Not a setting any more, so the schema
    /// only lets the key stand ([`WorkerConfig::json_schema`]).
    #[serde(default, skip_serializing)]
    #[schemars(skip)]
    pub descriptions: IgnoredAny,

    /// The global autocompact setting (chat-projects phase 3): a conversation
    /// compacts by itself at the end of a turn once its context passes
    /// `tokens`, or at the model's own limit when that comes first. Projects
    /// and conversations override it. Read and written by devices through
    /// `harness::chat-settings::get|set`. Left out of the stored entry while
    /// it is the default, so a harness older than 1.13 still boots on it.
    #[serde(default, skip_serializing_if = "AutocompactConfig::is_default")]
    pub autocompact: AutocompactConfig,

    /// [`ChatEntry::default_model`], filled from the chat entry when the
    /// configuration is read. Never in this entry: a harness older than 1.15
    /// (`deny_unknown_fields`) would not boot on it.
    #[serde(skip)]
    pub default_model: Option<DefaultModel>,

    /// [`ChatEntry::folder_preload`], filled from the chat entry when the
    /// configuration is read. Never in this entry, as `default_model`.
    #[serde(skip, default = "default_folder_preload")]
    pub folder_preload: Vec<String>,

    /// [`ChatEntry::handoff_budget_bytes`], filled from the chat entry. Never
    /// in this entry, as `default_model`.
    #[serde(skip, default = "default_handoff_budget_bytes")]
    pub handoff_budget_bytes: usize,

    /// [`ChatEntry::claude_code`], filled from the chat entry. Never in this
    /// entry, as `default_model`.
    #[serde(skip)]
    pub claude_code: ClaudeCodeConfig,

    /// [`ChatEntry::next_prompt`], filled from the chat entry. Never in this
    /// entry, as `default_model`.
    #[serde(skip)]
    pub next_prompt: NextPromptConfig,

    /// [`ChatEntry::limits`], filled from the chat entry. Never in this
    /// entry, as `default_model`.
    #[serde(skip)]
    pub limits: LimitsConfig,
}

/// The harness's second configuration entry, `<id>-chat`
/// (`default-harness-chat`; harness 1.15.0): the settings a harness older
/// than 1.15 would refuse in its own entry, whose `WorkerConfig` denies
/// unknown fields. An older harness never reads this one, so rolling back
/// keeps booting. Read leniently: a key this harness cannot read is left at
/// its default with a warning, so a later harness's entry never stops this
/// one either.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct ChatEntry {
    /// The model new conversations start with on this engine, for every
    /// device (chat-ux W1.7): the last one picked for a new conversation,
    /// also set from Settings. The harness does not apply it to sends:
    /// clients send the model. Read and written by devices through
    /// `harness::chat-settings::get|set`. Left out while unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<DefaultModel>,

    /// The functions whose contracts a conversation in a folder starts with
    /// (chat-ux W3.1): seeded as `<preloaded_functions>` on its first send,
    /// those present on the engine and allowed by its policy. Left out while
    /// it is the default.
    #[serde(
        default = "default_folder_preload",
        skip_serializing_if = "is_default_folder_preload"
    )]
    pub folder_preload: Vec<String>,

    /// Bytes of earlier conversation (harness::handoff::render) an agent
    /// session that starts on a chat with history gets as text. Message texts
    /// over a quarter of it and results over an eighth (at most 8 KiB) keep
    /// their head and tail. Left out while it is the default.
    #[serde(
        default = "default_handoff_budget_bytes",
        skip_serializing_if = "is_default_handoff_budget_bytes"
    )]
    pub handoff_budget_bytes: usize,

    /// The Chat's Claude Code settings (claude-code-skip-permissions §1):
    /// `skip_permissions`, the global default projects inherit. Read and
    /// written by devices through `harness::chat-settings::get|set`. Left
    /// out while it is the default.
    #[serde(default, skip_serializing_if = "ClaudeCodeConfig::is_default")]
    pub claude_code: ClaudeCodeConfig,

    /// Whether an open chat suggests the person's next message
    /// (`harness::next-prompt`). Read and written by devices through
    /// `harness::chat-settings::get|set`. Left out while it is the default.
    #[serde(default, skip_serializing_if = "NextPromptConfig::is_default")]
    pub next_prompt: NextPromptConfig,

    /// What a conversation does at its provider's usage limit. Read and
    /// written by devices through `harness::chat-settings::get|set`. Left out
    /// while it is the default.
    #[serde(default, skip_serializing_if = "LimitsConfig::is_default")]
    pub limits: LimitsConfig,
}

/// The keys a pre-release build kept in the harness entry, which live in the
/// chat entry.
pub const CHAT_ENTRY_KEYS: [&str; 2] = ["default_model", "folder_preload"];

impl Default for ChatEntry {
    fn default() -> Self {
        Self {
            default_model: None,
            folder_preload: default_folder_preload(),
            handoff_budget_bytes: default_handoff_budget_bytes(),
            claude_code: ClaudeCodeConfig::default(),
            next_prompt: NextPromptConfig::default(),
            limits: LimitsConfig::default(),
        }
    }
}

impl ChatEntry {
    /// The stored value, read key by key: a key that does not parse keeps
    /// its default (and is logged), unknown keys are ignored.
    pub fn from_stored(value: &Value) -> Self {
        let mut entry = Self::default();
        let Some(map) = value.as_object() else {
            if !value.is_null() {
                tracing::warn!("the harness chat entry is not an object; using its defaults");
            }
            return entry;
        };
        match map.get("default_model") {
            None | Some(Value::Null) => {}
            Some(stored) => match serde_json::from_value::<DefaultModel>(stored.clone()) {
                Ok(model) => entry.default_model = Some(model),
                Err(error) => {
                    tracing::warn!(%error, "unreadable default_model in the harness chat entry; left unset");
                }
            },
        }
        if let Some(stored) = map.get("folder_preload") {
            match serde_json::from_value::<Vec<String>>(stored.clone()) {
                Ok(list) => entry.folder_preload = list,
                Err(error) => {
                    tracing::warn!(%error, "unreadable folder_preload in the harness chat entry; using the default");
                }
            }
        }
        match map.get("handoff_budget_bytes") {
            None | Some(Value::Null) => {}
            Some(stored) => match serde_json::from_value::<usize>(stored.clone()) {
                Ok(bytes) => entry.handoff_budget_bytes = bytes,
                Err(error) => {
                    tracing::warn!(%error, "unreadable handoff_budget_bytes in the harness chat entry; using the default");
                }
            },
        }
        match map.get("claude_code") {
            None | Some(Value::Null) => {}
            Some(stored) => match serde_json::from_value::<ClaudeCodeConfig>(stored.clone()) {
                Ok(claude_code) => entry.claude_code = claude_code,
                Err(error) => {
                    tracing::warn!(%error, "unreadable claude_code in the harness chat entry; using the default");
                }
            },
        }
        match map.get("next_prompt") {
            None | Some(Value::Null) => {}
            Some(stored) => match serde_json::from_value::<NextPromptConfig>(stored.clone()) {
                Ok(next_prompt) => entry.next_prompt = next_prompt,
                Err(error) => {
                    // Not the default: somebody may have turned it off.
                    entry.next_prompt = NextPromptConfig { enabled: false };
                    tracing::warn!(%error, "unreadable next_prompt in the harness chat entry; turned off");
                }
            },
        }
        match map.get("limits") {
            None | Some(Value::Null) => {}
            Some(stored) => match serde_json::from_value::<LimitsConfig>(stored.clone()) {
                Ok(limits) => entry.limits = limits,
                Err(error) => {
                    tracing::warn!(%error, "unreadable limits in the harness chat entry; using the default");
                }
            },
        }
        entry
    }

    pub fn of(cfg: &WorkerConfig) -> Self {
        Self {
            default_model: cfg.default_model.clone(),
            folder_preload: cfg.folder_preload.clone(),
            handoff_budget_bytes: cfg.handoff_budget_bytes,
            claude_code: cfg.claude_code.clone(),
            next_prompt: cfg.next_prompt.clone(),
            limits: cfg.limits.clone(),
        }
    }

    /// Fill `cfg`'s chat fields with this entry's.
    pub fn apply(self, cfg: &mut WorkerConfig) {
        cfg.default_model = self.default_model;
        cfg.folder_preload = self.folder_preload;
        cfg.handoff_budget_bytes = self.handoff_budget_bytes;
        cfg.claude_code = self.claude_code;
        cfg.next_prompt = self.next_prompt;
        cfg.limits = self.limits;
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("ChatEntry serializes")
    }

    /// The JSON Schema registered for the chat entry.
    pub fn json_schema() -> Value {
        let root = schemars::schema_for!(ChatEntry);
        let mut schema =
            serde_json::to_value(&root.schema).expect("ChatEntry JSON Schema serializes");
        if let Some(obj) = schema.as_object_mut()
            && !root.definitions.is_empty()
        {
            obj.insert(
                "definitions".into(),
                serde_json::to_value(&root.definitions).expect("definitions serialize"),
            );
        }
        schema
    }
}

/// [`WorkerConfig::autocompact`]'s mode.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutocompactMode {
    /// Compact only at the model's own limit, as before autocompact.
    #[default]
    Off,
    /// Compact at `tokens` (or the model's limit, when smaller).
    Tokens,
}

/// [`WorkerConfig::autocompact`]. `tokens` and `instructions` are kept while
/// the mode is `off`, so turning it back on restores them.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AutocompactConfig {
    #[serde(default)]
    pub mode: AutocompactMode,
    /// The threshold in tokens, 20,000 to 2,000,000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    /// What the summary keeps, up to 1,000 characters: sent with every
    /// automatic compaction, as the text after `/compact` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
}

impl AutocompactConfig {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// [`ChatEntry::claude_code`]: the Chat's settings for the `claude-code`
/// harness (claude-code-skip-permissions §1). Read leniently: a key a later
/// harness adds is ignored, so its entry never stops this one.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq, JsonSchema)]
pub struct ClaudeCodeConfig {
    /// Claude Code runs with `--dangerously-skip-permissions` in the
    /// conversations of every project that inherits it: it edits files, runs
    /// commands and uses tools without asking. Off by default (D1). A
    /// project's `skip_permissions` overrides it.
    #[serde(default)]
    pub skip_permissions: bool,
    /// Where a conversation compacts when no Auto-compact size applies to it.
    #[serde(default)]
    pub auto_compact: ClaudeAutoCompact,
}

/// [`ClaudeCodeConfig::auto_compact`].
#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeAutoCompact {
    /// At 400,000 tokens on a model with a 1M window, Claude Code's own default
    /// there, unless the person's Claude Code settings name another size.
    #[default]
    Default,
    /// Only near the model's limit.
    ModelLimit,
}

impl ClaudeCodeConfig {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// [`ChatEntry::next_prompt`]: the suggested next prompt. Read leniently, as
/// [`ClaudeCodeConfig`].
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct NextPromptConfig {
    /// After a reply, the end of an open chat goes to the small writing model,
    /// whose provider can be another one than the chat's. On by default.
    #[serde(default = "default_next_prompt")]
    pub enabled: bool,
}

fn default_next_prompt() -> bool {
    true
}

impl Default for NextPromptConfig {
    fn default() -> Self {
        Self {
            enabled: default_next_prompt(),
        }
    }
}

impl NextPromptConfig {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// [`ChatEntry::limits`]: what a conversation does at its provider's usage
/// limit. Read leniently, as [`ClaudeCodeConfig`] is.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq, JsonSchema)]
pub struct LimitsConfig {
    /// A conversation whose answer hit the limit waits and carries on by
    /// itself when the limit is back. Off by default.
    #[serde(default)]
    pub carry_on: bool,
}

impl LimitsConfig {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The model new conversations start with, and its thinking level
/// ([`ChatEntry::default_model`]).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DefaultModel {
    /// The catalogue key `"<provider>::<id>"`, e.g.
    /// `anthropic::claude-haiku-5-5`. Not checked against the catalogue: a
    /// model can be offline.
    pub model: String,
    /// The thinking level (effort) it starts with; `null` for the model's
    /// default.
    #[serde(default)]
    pub thinking_level: Option<String>,
}

impl WorkerConfig {
    /// Parse a seed config from YAML, expanding `${NAME}` against the process
    /// env FIRST (only the seed path needs this — values from
    /// `configuration::get` are already env-expanded), then deserializing.
    pub fn from_yaml(yaml: &str) -> Result<Self, String> {
        let expanded = expand_env(yaml);
        serde_yaml_ng::from_str(&expanded).map_err(|e| format!("yaml parse: {e}"))
    }

    pub fn from_file(path: &str) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))?;
        Self::from_yaml(&raw)
    }

    /// Parse a config from a JSON value already env-expanded by the
    /// configuration worker (does NOT re-expand) and tolerant of a zero-field
    /// object (serde defaults fill in).
    pub fn from_json(value: &Value) -> Result<Self, String> {
        serde_json::from_value(value.clone()).map_err(|e| format!("json parse: {e}"))
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("WorkerConfig serializes")
    }

    /// The JSON Schema registered with the `configuration` worker. Field
    /// doc-comments become property descriptions; the shipped defaults are
    /// attached as a top-level `example`. The configuration worker refuses to
    /// hand out a stored value its schema does not allow, so the retired
    /// `descriptions` key is allowed as a pattern: forms list only
    /// `properties`.
    pub fn json_schema() -> Value {
        let root = schemars::schema_for!(WorkerConfig);
        let mut schema =
            serde_json::to_value(&root.schema).expect("WorkerConfig JSON Schema serializes");
        if let Some(obj) = schema.as_object_mut() {
            if !root.definitions.is_empty() {
                obj.insert(
                    "definitions".into(),
                    serde_json::to_value(&root.definitions).expect("definitions serialize"),
                );
            }
            obj.insert("patternProperties".into(), json!({ "^descriptions$": {} }));
            obj.insert("example".into(), WorkerConfig::default().to_json());
        }
        schema
    }

    /// The structural signature: the one field consumed by a live observer
    /// rather than per call. A change to it replaces the cron sweep observer.
    pub fn boot_signature(&self) -> BootSignature {
        BootSignature {
            sweep_expression: self.sweep_expression.clone(),
        }
    }

    /// The effective default working-directory root for new sessions (see
    /// [`WorkerConfig::default_filesystem_root`]): the configured path, the
    /// project directory when unset, or `None` when set to `"off"`.
    pub fn resolved_default_filesystem_root(&self) -> Option<String> {
        match self.default_filesystem_root.as_deref() {
            Some("off") => None,
            Some(path) => Some(path.to_string()),
            None => boot_project_dir().map(str::to_string),
        }
    }
}

/// The project directory captured once at first use (workers never chdir):
/// see [`project_dir`].
fn boot_project_dir() -> Option<&'static str> {
    static PROJECT_DIR: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    PROJECT_DIR
        .get_or_init(|| {
            let cwd = std::env::current_dir()
                .inspect_err(|e| tracing::warn!(error = %e, "cannot read process cwd"))
                .ok();
            let dir = project_dir(
                std::env::var_os(iii_worker_paths::COMPOSE_DIR_ENV).as_deref(),
                cwd,
            );
            if dir.is_none() {
                tracing::warn!("no project directory; no default filesystem root");
            }
            dir
        })
        .as_deref()
}

/// `III_COMPOSE_DIR` when Compose sets it, else `current_dir`. This is the
/// rule every worker path follows (`iii_worker_paths`). The result is
/// canonicalized so it matches the paths the shell worker echoes.
fn project_dir(
    compose_dir: Option<&std::ffi::OsStr>,
    current_dir: Option<std::path::PathBuf>,
) -> Option<String> {
    let dir = compose_dir
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .or(current_dir)?;
    let canon = std::fs::canonicalize(&dir).unwrap_or(dir);
    Some(canon.to_string_lossy().into_owned())
}

/// Signature of the structurally-bound config (see
/// [`WorkerConfig::boot_signature`]). Two configs with an equal signature
/// differ only in per-call tuning knobs that hot-apply via a snapshot swap.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct BootSignature {
    pub sweep_expression: String,
}

fn default_max_turns() -> u32 {
    500
}
fn default_pending_timeout_ms() -> u64 {
    1_800_000
}
fn default_max_depth() -> u32 {
    3
}
fn default_max_children() -> u32 {
    // Per-turn child-session creation total (re-tasking an existing session
    // does not consume another slot). Live
    // testing showed 6-wide fan-outs are a mundane ask ("one worker per
    // planet") that forced workarounds at 5; 8 covers the ordinary case
    // while the guard still stops runaways.
    8
}
fn default_max_validation_retries() -> u32 {
    2
}
pub fn default_folder_preload() -> Vec<String> {
    [
        "coder::read-file",
        "coder::update-file",
        "coder::create-file",
        "coder::search",
        "coder::tree",
        "coder::list-folder",
        "shell::exec",
        "web::fetch",
    ]
    .map(str::to_string)
    .to_vec()
}
fn is_default_folder_preload(list: &[String]) -> bool {
    list == default_folder_preload().as_slice()
}
fn default_handoff_budget_bytes() -> usize {
    64_000
}
fn is_default_handoff_budget_bytes(value: &usize) -> bool {
    *value == default_handoff_budget_bytes()
}
fn default_max_transient_resumes() -> u32 {
    // Provider overloads can span several generations of the same turn.
    3
}
/// Default for [`WorkerConfig::max_result_bytes`]: 256 KiB, the same ceiling
/// `database` uses for its history (MOT-4372); the 16 MiB frame limit is the
/// hard wall, the cap is also session hygiene.
fn default_max_result_bytes() -> usize {
    262_144
}
/// Default for [`WorkerConfig::turn_queue_concurrency`]: llm-router's
/// provider-call ceiling. At 10, 32 concurrent sessions waited ~14 s per turn.
fn default_turn_queue_concurrency() -> u32 {
    64
}
fn default_prompt_cache_sections() -> bool {
    true
}
fn default_co_author() -> bool {
    true
}
fn default_idem_ttl_secs() -> u64 {
    86_400
}
fn default_session_timeout_ms() -> u64 {
    10_000
}
fn default_context_timeout_ms() -> u64 {
    320_000
}
fn default_router_timeout_ms() -> u64 {
    // llm-router's 1500s stream budget plus its ack margin: the held-open
    // router::chat call must outlive the longest single provider stream,
    // and stay under the harness-turn queue's 1800s job timeout.
    1_520_000
}
fn default_dispatch_timeout_ms() -> u64 {
    300_000
}
fn default_stream_coalesce_ms() -> u64 {
    150
}
fn default_sweep_expression() -> String {
    // 6-field cron (engine cron worker, config key "expression"): once
    // daily at midnight.
    "0 0 0 * * *".to_string()
}
pub(crate) fn default_projects_file_path() -> String {
    iii_worker_paths::default_path("data/harness-projects.json")
}
pub(crate) fn default_folders_file_path() -> String {
    iii_worker_paths::default_path("data/harness-folders.json")
}
fn default_functions() -> Option<FunctionPolicy> {
    // Default policy for PARENTLESS spawns that carry no inherited policy
    // (direct/CLI/console calls). In-turn children inherit their parent
    // directly; every spawned child additionally gets the leaf
    // control-plane denies unless the spawn passed `options.orchestrator`.
    Some(FunctionPolicy {
        allow: vec!["*".to_string()],
        deny: vec![],
        expose: Default::default(),
        ..Default::default()
    })
}
fn default_side_chat_functions() -> Vec<String> {
    [
        "session::get",
        "session::messages-tail",
        "harness::status",
        "kanban::ticket::get",
        "kanban::ticket::list",
        "kanban::question::list",
        "coder::read-file",
        "memory::recall",
    ]
    .map(str::to_owned)
    .to_vec()
}
fn expand_env(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find('}') {
            Some(end) => {
                let name = &after[..end];
                match std::env::var(name) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => tracing::warn!(var = %name, "config references undefined env var"),
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str("${");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            default_max_turns: default_max_turns(),
            default_pending_timeout_ms: default_pending_timeout_ms(),
            max_depth: default_max_depth(),
            max_children: default_max_children(),
            max_validation_retries: default_max_validation_retries(),
            max_transient_resumes: default_max_transient_resumes(),
            max_result_bytes: default_max_result_bytes(),
            prompt_cache_sections: default_prompt_cache_sections(),
            co_author: default_co_author(),
            call_reconciliation: CallReconciliation::default(),
            idem_ttl_secs: default_idem_ttl_secs(),
            session_timeout_ms: default_session_timeout_ms(),
            context_timeout_ms: default_context_timeout_ms(),
            router_timeout_ms: default_router_timeout_ms(),
            dispatch_timeout_ms: default_dispatch_timeout_ms(),
            stream_coalesce_ms: default_stream_coalesce_ms(),
            turn_queue_concurrency: default_turn_queue_concurrency(),
            sweep_expression: default_sweep_expression(),
            default_functions: default_functions(),
            side_chat_functions: default_side_chat_functions(),
            default_filesystem_root: None,
            filesystem_boundary: Default::default(),
            projects_file_path: default_projects_file_path(),
            folders_file_path: default_folders_file_path(),
            descriptions: IgnoredAny,
            autocompact: AutocompactConfig::default(),
            default_model: None,
            folder_preload: default_folder_preload(),
            handoff_budget_bytes: default_handoff_budget_bytes(),
            claude_code: ClaudeCodeConfig::default(),
            next_prompt: NextPromptConfig::default(),
            limits: LimitsConfig::default(),
        }
    }
}

/// Harness 1.14.0's `WorkerConfig`, for the rollback tests: what this
/// harness writes to its own entry must still parse with it.
#[cfg(test)]
#[allow(dead_code, clippy::all)]
pub(crate) mod v1_14 {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/config_1_14.rs"
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `path://` worker runs inside its own folder, so the cwd is not the
    /// project; Compose's `III_COMPOSE_DIR` is (MOT-5340).
    #[test]
    fn project_dir_prefers_the_compose_dir_over_the_cwd() {
        let project = tempfile::tempdir().unwrap();
        let worker = tempfile::tempdir().unwrap();
        let canon = std::fs::canonicalize(project.path()).unwrap();
        assert_eq!(
            project_dir(
                Some(project.path().as_os_str()),
                Some(worker.path().to_path_buf())
            ),
            Some(canon.to_string_lossy().into_owned())
        );
    }

    #[test]
    fn project_dir_is_the_cwd_outside_compose() {
        let cwd = tempfile::tempdir().unwrap();
        let canon = std::fs::canonicalize(cwd.path())
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let empty = std::ffi::OsStr::new("");
        assert_eq!(
            project_dir(None, Some(cwd.path().to_path_buf())),
            Some(canon.clone())
        );
        assert_eq!(
            project_dir(Some(empty), Some(cwd.path().to_path_buf())),
            Some(canon)
        );
        assert_eq!(project_dir(None, None), None);
    }

    #[test]
    fn defaults_from_empty_object() {
        let cfg = WorkerConfig::from_json(&serde_json::json!({})).unwrap();
        assert_eq!(cfg, WorkerConfig::default());
        assert_eq!(cfg.default_max_turns, 500);
        assert_eq!(cfg.max_depth, 3);
        assert_eq!(cfg.max_children, 8);
        assert_eq!(cfg.max_transient_resumes, 3);
        assert_eq!(cfg.max_result_bytes, 262_144);
        assert!(cfg.prompt_cache_sections);
        assert!(cfg.co_author);
        assert_eq!(cfg.sweep_expression, "0 0 0 * * *");
        assert_eq!(cfg.projects_file_path, "data/harness-projects.json");
        assert_eq!(cfg.folders_file_path, "data/harness-folders.json");
        assert_eq!(cfg.autocompact.mode, AutocompactMode::Off);
    }

    /// The default stays out of the stored entry: a harness older than 1.13
    /// (`deny_unknown_fields`) still boots on a configuration nobody changed.
    #[test]
    fn the_default_autocompact_is_not_stored() {
        let json = WorkerConfig::default().to_json();
        assert!(json.get("autocompact").is_none(), "{json}");
        let set = WorkerConfig::from_json(&serde_json::json!({
            "autocompact": { "mode": "tokens", "tokens": 160_000, "instructions": "Keep the PR numbers." }
        }))
        .unwrap();
        assert_eq!(set.autocompact.mode, AutocompactMode::Tokens);
        assert_eq!(set.autocompact.tokens, Some(160_000));
        assert_eq!(
            set.to_json()["autocompact"],
            serde_json::json!({ "mode": "tokens", "tokens": 160_000, "instructions": "Keep the PR numbers." })
        );
        assert!(
            WorkerConfig::from_json(&serde_json::json!({ "autocompact": { "mode": "sometimes" } }))
                .is_err()
        );
    }

    /// The chat fields never reach the harness entry: what this harness
    /// writes there still parses with harness 1.14's `WorkerConfig`
    /// (`deny_unknown_fields`), so a rollback boots. They live in the chat
    /// entry instead, left out there while default.
    #[test]
    fn the_harness_entry_still_boots_harness_1_14() {
        let cfg = WorkerConfig {
            default_model: Some(DefaultModel {
                model: "anthropic::claude-haiku-5-5".into(),
                thinking_level: Some("low".into()),
            }),
            folder_preload: vec!["coder::read-file".into()],
            autocompact: AutocompactConfig {
                mode: AutocompactMode::Tokens,
                tokens: Some(160_000),
                instructions: Some("Keep the PR numbers.".into()),
            },
            ..WorkerConfig::default()
        };
        let stored = cfg.to_json();
        for key in CHAT_ENTRY_KEYS {
            assert!(
                stored.get(key).is_none(),
                "{key} stays out of the harness entry"
            );
        }
        let old = v1_14::WorkerConfig::from_json(&stored).expect("1.14 boots on it");
        assert_eq!(old.default_max_turns, cfg.default_max_turns);
        assert!(v1_14::WorkerConfig::from_json(&WorkerConfig::default().to_json()).is_ok());
        // This harness leaves `descriptions` out: 1.14 then has its default,
        // and a choice stored before this harness counts for it again.
        assert!(stored.get("descriptions").is_none(), "{stored}");
        assert!(old.descriptions.agent_writes);
        let mut chosen = stored.clone();
        chosen["descriptions"] = json!({ "agent_writes": false });
        let old = v1_14::WorkerConfig::from_json(&chosen).expect("1.14 boots on it");
        assert!(!old.descriptions.agent_writes);
        // What a pre-release build wrote is what 1.14 refuses, and what this
        // harness moves out.
        let mut written_by_a_pre_release = stored.clone();
        written_by_a_pre_release["default_model"] = serde_json::json!({ "model": "a::b" });
        assert!(v1_14::WorkerConfig::from_json(&written_by_a_pre_release).is_err());

        let chat = ChatEntry::of(&cfg).to_json();
        assert_eq!(
            chat,
            serde_json::json!({
                "default_model": { "model": "anthropic::claude-haiku-5-5", "thinking_level": "low" },
                "folder_preload": ["coder::read-file"],
            })
        );
        let mut loaded = WorkerConfig::from_json(&stored).unwrap();
        ChatEntry::from_stored(&chat).apply(&mut loaded);
        assert_eq!(loaded, cfg);
    }

    #[test]
    fn the_default_chat_entry_is_empty_and_read_key_by_key() {
        let cfg = WorkerConfig::default();
        assert_eq!(cfg.folder_preload.len(), 8);
        assert_eq!(ChatEntry::default().to_json(), serde_json::json!({}));
        assert_eq!(ChatEntry::from_stored(&Value::Null), ChatEntry::default());
        let empty = ChatEntry::from_stored(&serde_json::json!({ "folder_preload": [] }));
        assert!(empty.folder_preload.is_empty());
        // A key it cannot read keeps its default; unknown keys are ignored.
        let later = ChatEntry::from_stored(&serde_json::json!({
            "default_model": { "model": "a::b", "speed": "fast" },
            "folder_preload": ["coder::tree"],
            "something_new": true,
        }));
        assert_eq!(later.default_model, None);
        assert_eq!(later.folder_preload, ["coder::tree"]);
        assert!(WorkerConfig::from_json(&serde_json::json!({ "default_model": null })).is_err());
        // The hand-off budget: absent while default, read leniently, applied,
        // never in the harness entry (a harness older than this one refuses it there).
        assert_eq!(cfg.handoff_budget_bytes, 64_000);
        assert_eq!(ChatEntry::default().handoff_budget_bytes, 64_000);
        let set = ChatEntry::from_stored(&serde_json::json!({ "handoff_budget_bytes": 32_000 }));
        assert_eq!(
            set.to_json(),
            serde_json::json!({ "handoff_budget_bytes": 32_000 })
        );
        let mut applied = WorkerConfig::default();
        set.apply(&mut applied);
        assert_eq!(applied.handoff_budget_bytes, 32_000);
        assert_eq!(ChatEntry::of(&applied).handoff_budget_bytes, 32_000);
        let odd = ChatEntry::from_stored(&serde_json::json!({ "handoff_budget_bytes": "lots" }));
        assert_eq!(odd.handoff_budget_bytes, 64_000);
        assert!(applied.to_json().get("handoff_budget_bytes").is_none());
        assert!(
            WorkerConfig::from_json(&serde_json::json!({ "handoff_budget_bytes": 1 })).is_err()
        );
    }

    /// claude-code-skip-permissions §1: the global switch lives in the chat
    /// entry, left out while off, read leniently, and never in the harness
    /// entry, so a rollback to a harness without it still boots.
    #[test]
    fn the_claude_code_settings_live_in_the_chat_entry() {
        let cfg = WorkerConfig::default();
        assert!(!cfg.claude_code.skip_permissions);
        assert!(ChatEntry::of(&cfg).to_json().get("claude_code").is_none());
        let on = ChatEntry::from_stored(&serde_json::json!({
            "claude_code": { "skip_permissions": true }
        }));
        assert!(on.claude_code.skip_permissions);
        assert_eq!(
            on.to_json(),
            serde_json::json!({ "claude_code": { "skip_permissions": true, "auto_compact": "default" } })
        );
        let mut applied = WorkerConfig::default();
        on.apply(&mut applied);
        assert!(applied.claude_code.skip_permissions);
        assert!(ChatEntry::of(&applied).claude_code.skip_permissions);
        let stored = applied.to_json();
        assert!(stored.get("claude_code").is_none(), "{stored}");
        assert!(v1_14::WorkerConfig::from_json(&stored).is_ok());
        assert!(
            WorkerConfig::from_json(&serde_json::json!({ "claude_code": {} })).is_err(),
            "the harness entry refuses it"
        );
        // Off is the default, stored or not; a later harness's key is
        // ignored, and a value it cannot read is off.
        let off = ChatEntry::from_stored(&serde_json::json!({
            "claude_code": { "skip_permissions": false }
        }));
        assert_eq!(off, ChatEntry::default());
        let later = ChatEntry::from_stored(&serde_json::json!({
            "claude_code": { "skip_permissions": true, "something_new": 1 }
        }));
        assert!(later.claude_code.skip_permissions);
        for odd in [
            serde_json::json!({ "claude_code": { "skip_permissions": "yes" } }),
            serde_json::json!({ "claude_code": true }),
            serde_json::json!({ "claude_code": null }),
        ] {
            assert!(
                !ChatEntry::from_stored(&odd).claude_code.skip_permissions,
                "{odd}"
            );
        }
    }

    /// On unless somebody turned it off, and a value this harness can't read
    /// never turns it on: it sends the end of a chat to another model.
    #[test]
    fn the_next_prompt_setting_lives_in_the_chat_entry() {
        let cfg = WorkerConfig::default();
        assert!(cfg.next_prompt.enabled);
        assert!(ChatEntry::of(&cfg).to_json().get("next_prompt").is_none());
        let off = ChatEntry::from_stored(&serde_json::json!({
            "next_prompt": { "enabled": false }
        }));
        assert_eq!(
            off.to_json(),
            serde_json::json!({ "next_prompt": { "enabled": false } })
        );
        let mut applied = WorkerConfig::default();
        off.apply(&mut applied);
        assert!(!applied.next_prompt.enabled);
        assert!(applied.to_json().get("next_prompt").is_none());
        for (stored, enabled) in [
            (serde_json::json!({}), true),
            (serde_json::json!({ "next_prompt": null }), true),
            (serde_json::json!({ "next_prompt": { "later": 1 } }), true),
            (
                serde_json::json!({ "next_prompt": { "enabled": "no" } }),
                false,
            ),
            (serde_json::json!({ "next_prompt": false }), false),
        ] {
            assert_eq!(
                ChatEntry::from_stored(&stored).next_prompt.enabled,
                enabled,
                "{stored}"
            );
        }
    }

    /// As `claude_code`: in the chat entry only, left out while off, and a
    /// value this harness cannot read is off.
    #[test]
    fn the_usage_limit_settings_live_in_the_chat_entry() {
        assert!(!WorkerConfig::default().limits.carry_on);
        let stored = serde_json::json!({ "limits": { "carry_on": true } });
        let on = ChatEntry::from_stored(&stored);
        assert_eq!(on.to_json(), stored);
        let mut applied = WorkerConfig::default();
        on.apply(&mut applied);
        assert!(applied.limits.carry_on);
        assert!(ChatEntry::of(&applied).limits.carry_on);
        assert!(applied.to_json().get("limits").is_none());
        assert!(v1_14::WorkerConfig::from_json(&applied.to_json()).is_ok());
        for off in [
            serde_json::json!({ "limits": { "carry_on": false } }),
            serde_json::json!({ "limits": { "carry_on": "yes" } }),
            serde_json::json!({ "limits": true }),
            serde_json::json!({ "limits": null }),
        ] {
            assert_eq!(ChatEntry::from_stored(&off), ChatEntry::default(), "{off}");
        }
    }

    #[test]
    fn default_functions_allows_everything_and_is_nullable() {
        let cfg = WorkerConfig::from_json(&serde_json::json!({})).unwrap();
        let policy = cfg.default_functions.expect("policy present by default");
        assert_eq!(policy.allow, vec!["*"]);
        assert!(policy.deny.is_empty());
        // Explicit null restores deny-all.
        let cfg =
            WorkerConfig::from_json(&serde_json::json!({ "default_functions": null })).unwrap();
        assert!(cfg.default_functions.is_none());
    }

    #[test]
    fn side_chat_functions_defaults_and_override_are_in_the_schema() {
        let cfg = WorkerConfig::from_json(&serde_json::json!({})).unwrap();
        assert_eq!(
            cfg.side_chat_functions,
            [
                "session::get",
                "session::messages-tail",
                "harness::status",
                "kanban::ticket::get",
                "kanban::ticket::list",
                "kanban::question::list",
                "coder::read-file",
                "memory::recall",
            ]
        );
        let schema = WorkerConfig::json_schema();
        assert_eq!(schema["properties"]["side_chat_functions"]["type"], "array");
        let cfg = WorkerConfig::from_json(&serde_json::json!({"side_chat_functions":[]})).unwrap();
        assert!(cfg.side_chat_functions.is_empty());
    }

    #[test]
    fn filesystem_boundary_defaults_to_auto_and_parses() {
        use crate::filesystem_scope::BoundaryMode;
        let cfg = WorkerConfig::from_json(&serde_json::json!({})).unwrap();
        assert_eq!(cfg.filesystem_boundary, BoundaryMode::Auto);
        for (raw, mode) in [
            ("auto", BoundaryMode::Auto),
            ("workspace", BoundaryMode::Workspace),
            ("configured_roots", BoundaryMode::ConfiguredRoots),
        ] {
            let cfg = WorkerConfig::from_json(&serde_json::json!({ "filesystem_boundary": raw }))
                .unwrap();
            assert_eq!(cfg.filesystem_boundary, mode);
        }
        assert!(
            WorkerConfig::from_json(&serde_json::json!({ "filesystem_boundary": "jail" })).is_err()
        );
    }

    /// Every harness before this one stored `descriptions`: the entry still
    /// boots, past the configuration worker's schema check too, and the key
    /// is no setting: not read, not written, not in the form.
    #[test]
    fn a_stored_descriptions_key_still_boots_and_is_no_setting() {
        let schema = WorkerConfig::json_schema();
        let valid = jsonschema::JSONSchema::compile(&schema).unwrap();
        let mut stored = WorkerConfig::default().to_json();
        for descriptions in [
            json!({ "agent_writes": true }),
            json!({ "agent_writes": false }),
            json!({}),
        ] {
            stored["descriptions"] = descriptions;
            assert!(valid.is_valid(&stored), "{stored}");
            let cfg = WorkerConfig::from_json(&stored).unwrap();
            assert_eq!(cfg, WorkerConfig::default());
            assert!(cfg.to_json().get("descriptions").is_none());
        }
        let seeded = WorkerConfig::from_yaml("descriptions:\n  agent_writes: false\n").unwrap();
        assert_eq!(seeded, WorkerConfig::default());
        for part in ["properties", "definitions", "example"] {
            let text = schema[part].to_string();
            assert!(!text.contains("agent_writes"), "{part}: {text}");
            assert!(schema[part].get("descriptions").is_none(), "{part}");
        }
        // Any other unknown key is still refused.
        assert!(!valid.is_valid(&json!({ "max_turnz": 3 })));
        assert!(!valid.is_valid(&json!({ "descriptions_x": 3 })));
    }

    #[test]
    fn unknown_root_key_is_rejected() {
        let err = WorkerConfig::from_json(&serde_json::json!({ "max_turnz": 3 })).unwrap_err();
        assert!(err.contains("json parse"), "got: {err}");
    }

    #[test]
    fn from_json_round_trips() {
        let cfg = WorkerConfig {
            default_max_turns: 32,
            ..WorkerConfig::default()
        };
        let back = WorkerConfig::from_json(&cfg.to_json()).unwrap();
        assert_eq!(back, cfg);
    }

    #[test]
    fn projects_file_path_can_be_overridden() {
        let cfg = WorkerConfig::from_json(&serde_json::json!({
            "projects_file_path": "/var/lib/iii/projects.json"
        }))
        .unwrap();
        assert_eq!(cfg.projects_file_path, "/var/lib/iii/projects.json");
    }

    #[test]
    fn boot_signature_tracks_sweep_expression_only() {
        let base = WorkerConfig::default();
        let tuned = WorkerConfig {
            default_max_turns: base.default_max_turns + 1,
            ..base.clone()
        };
        assert_eq!(base.boot_signature(), tuned.boot_signature());
        let restructured = WorkerConfig {
            sweep_expression: "0 */5 * * * *".to_string(),
            ..base.clone()
        };
        assert_ne!(base.boot_signature(), restructured.boot_signature());
    }

    #[test]
    fn json_schema_has_properties_and_example() {
        let schema = WorkerConfig::json_schema();
        assert!(
            schema
                .get("properties")
                .and_then(|p| p.as_object())
                .is_some()
        );
        assert_eq!(
            schema.get("example"),
            Some(&WorkerConfig::default().to_json())
        );
    }

    #[test]
    fn from_yaml_expands_env_var() {
        const CHILD: &str = "III_EDITION_2024_ENV_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let module = module_path!().split_once("::").unwrap().1;
            let test_name = format!("{module}::from_yaml_expands_env_var");
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &test_name, "--nocapture"])
                .env(CHILD, "1")
                .env("HARNESS_TEST_CRON", "0 0 * * * *")
                .output()
                .expect("start isolated test process");
            assert!(
                output.status.success(),
                "isolated environment test failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "isolated test was not executed: {}",
                String::from_utf8_lossy(&output.stdout)
            );
            return;
        }
        let cfg = WorkerConfig::from_yaml("sweep_expression: \"${HARNESS_TEST_CRON}\"\n").unwrap();
        assert_eq!(cfg.sweep_expression, "0 0 * * * *");
    }
}
