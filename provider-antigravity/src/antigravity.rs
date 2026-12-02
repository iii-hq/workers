//! agy specifics: the binary, its environment, models and efforts, error
//! texts, the setup probe, one turn in a fresh workspace, and session cleanup.
//! [`crate::provider`] holds the llm-router plumbing around it.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::Duration;

use llm_router::types::events::{ErrorKind, Usage};
use llm_router::types::model::AgentFunction;
use regex::Regex;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::process::Command;
use tokio::sync::watch;

use crate::acp::{
    AcpTurn, AcpTurnOptions, AcpTurnResult, PromptBlock, TurnEvent, detach, fired, keep_tail,
    run_acp_turn, signal_group,
};
use crate::{host, lock};

pub const DEFAULT_MODEL: &str = "default";
/// The official installer (macOS and Linux); it puts agy in ~/.local/bin.
pub const INSTALL_COMMAND: &str = "curl -fsSL https://antigravity.google/cli/install.sh | bash";
const MODELS_TIMEOUT: Duration = Duration::from_millis(30_000);
const VERSION_TIMEOUT: Duration = Duration::from_millis(5_000);
const STDERR_TAIL_BYTES: usize = 4_096;
/// Tokens agy adds to every prompt: its own system prompt and tool schemas,
/// 10.7k to 19k measured on a one-word prompt.
pub const PROMPT_OVERHEAD_TOKENS: u64 = 20_000;

/// Workspace hook that blocks every agy tool call before it runs, in ACP as in
/// print mode. It also blocks the `iii` stub tools: those calls are taken from
/// the ACP stream and run by the caller.
pub const HOOKS_JSON: &str = r#"{"provider-antigravity-deny-all":{"PreToolUse":[{"matcher":"*","hooks":[{"type":"command","command":"cat >/dev/null; printf '%s' '{\"decision\":\"deny\",\"reason\":\"Blocked: the host runs iii functions itself; your own tools are disabled.\"}'","timeout":5}]}]}}"#;

pub const ICON_SVG: &str = include_str!("../assets/icon.svg");

/// Env vars agy needs: locale and temp, the keyring (Secret Service over
/// D-Bus on Linux), and the sign-in modes the Antigravity docs list (API key,
/// ADC). III_* and other worker secrets stay out.
pub const ENV_ALLOWLIST: [&str; 22] = [
    "HOME",
    "PATH",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "TMPDIR",
    "SHELL",
    "XDG_CONFIG_HOME",
    "XDG_CACHE_HOME",
    "XDG_DATA_HOME",
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "GEMINI_API_KEY",
    "GOOGLE_GEMINI_BASE_URL",
    "AGY_ADC_AUTH",
    "GOOGLE_CLOUD_PROJECT",
    "GOOGLE_CLOUD_LOCATION",
    "GOOGLE_CLOUD_QUOTA_PROJECT",
    "GOOGLE_APPLICATION_CREDENTIALS",
];

const EFFORTS: [&str; 4] = ["low", "medium", "high", "xhigh"];
static EFFORT_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.+)-(low|medium|high|xhigh)$").expect("valid regex"));
static EFFORT_LABEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s*\((low|medium|high|xhigh)\)\s*$").expect("valid regex"));

/// Where the agy binary came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum BinarySource {
    Setting,
    Env,
    Home,
    Path,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgyBinary {
    pub path: String,
    pub source: BinarySource,
}

/// One pickable model. `efforts` are the reasoning efforts it can run at, in UI order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentModel {
    pub id: String,
    pub label: String,
    pub efforts: Vec<String>,
    pub vision: bool,
    pub context_window: Option<u64>,
}

/// A failed model listing, with the router kind of the failure.
#[derive(Debug, Clone, PartialEq)]
pub struct AgyError {
    pub message: String,
    pub kind: ErrorKind,
}

/// What the setup screen shows about agy. Presence flags only, never secrets.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct BinaryProbe {
    pub path: String,
    pub source: BinarySource,
    pub version: Option<String>,
    pub error: Option<String>,
}

/// How agy may be signed in, as the Antigravity docs describe it. Hints only:
/// the keyring is not looked at, and `signed_in` in the status comes from what
/// agy actually did.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Credentials {
    /// ~/.gemini/antigravity-cli/antigravity-oauth-token exists (never read).
    pub token_file: bool,
    /// settings.json has `"modelProvider": "gemini"` and GEMINI_API_KEY is set for the worker.
    pub api_key: bool,
    /// AGY_ADC_AUTH=true: Application Default Credentials.
    pub adc: bool,
}

/// The interactive sign-in the user runs in a terminal.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Login {
    pub command: String,
    pub cwd: String,
}

#[derive(Debug, Clone)]
pub struct AgentProbe {
    pub binary: BinaryProbe,
    pub credentials: Credentials,
    pub login: Login,
}

pub struct TurnOptions {
    /// Upstream model id, or `default` to keep agy's own configured model.
    pub model: String,
    /// The caller's `thinking_level`, mapped onto one of the model's efforts.
    pub effort: Option<String>,
    pub system_prompt: String,
    /// The conversation, flattened into one user message, then its images.
    pub prompt: Vec<PromptBlock>,
    /// Functions the caller offers; the agent sees them as tools of an MCP server.
    pub tools: Vec<AgentFunction>,
    pub cancel: watch::Receiver<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TurnResult {
    Ok {
        usage: Option<Usage>,
        truncated: bool,
    },
    Aborted,
    Failed {
        message: String,
        kind: ErrorKind,
    },
}

/// The agy binary and where it came from: the saved setting wins over
/// AGY_BIN, then ~/.local/bin/agy, then `agy` on PATH. A relative path is
/// taken from the worker's cwd (a turn runs agy in its own workspace); a bare
/// name stays a PATH lookup.
pub fn resolve_agy_binary(configured: &str, env_bin: Option<&str>, home: &Path) -> AgyBinary {
    let found = |path: &str, source| AgyBinary {
        path: match std::path::absolute(path) {
            Ok(absolute) if path.contains('/') => absolute.to_string_lossy().into_owned(),
            _ => path.to_string(),
        },
        source,
    };
    if !configured.trim().is_empty() {
        return found(configured.trim(), BinarySource::Setting);
    }
    if let Some(env_bin) = env_bin.map(str::trim).filter(|bin| !bin.is_empty()) {
        return found(env_bin, BinarySource::Env);
    }
    let local = home.join(".local").join("bin").join("agy");
    if local.exists() {
        return found(&local.to_string_lossy(), BinarySource::Home);
    }
    found("agy", BinarySource::Path)
}

/// A binary that cannot start: missing, not executable, a directory.
pub fn binary_error(error: &io::Error, bin: &str) -> String {
    if error.kind() == io::ErrorKind::NotFound {
        return format!("agy binary not found ({bin})");
    }
    format!("agy binary not usable: {} ({bin})", error_code(error))
}

/// The errno name Node puts in `error.code`, for the usual spawn failures.
fn error_code(error: &io::Error) -> String {
    match error.raw_os_error() {
        Some(libc::EACCES) => "EACCES".into(),
        Some(libc::ENOTDIR) => "ENOTDIR".into(),
        Some(libc::ENOEXEC) => "ENOEXEC".into(),
        Some(libc::ELOOP) => "ELOOP".into(),
        Some(libc::ETXTBSY) => "ETXTBSY".into(),
        _ => error.to_string(),
    }
}

/// What a chat user reads when agy cannot start: what is wrong, on which machine, and the fix.
pub fn setup_error(error: &io::Error, bin: &str, host: &str) -> String {
    if error.kind() != io::ErrorKind::NotFound {
        return format!(
            "{} on {host}; set the agy path in Settings > Antigravity or AGY_BIN",
            binary_error(error, bin)
        );
    }
    format!(
        "The Antigravity CLI is not installed on {host} ({}). Install it there with `{INSTALL_COMMAND}`, or set the agy path in Settings > Antigravity.",
        binary_error(error, bin)
    )
}

/// What a chat user reads when agy is signed out: the command that fixes it, on which machine.
pub fn signed_out_error(bin: &str, detail: &str, host: &str) -> String {
    format!(
        "The Antigravity CLI is not signed in on {host}. Run `{}` in a terminal there, then try again. (agy: {})",
        login_command(bin),
        detail.trim()
    )
}

/// The sign-in command as the user pastes it into a shell.
pub fn login_command(bin: &str) -> String {
    format!("{} acp --login", shell_word(bin))
}

fn shell_word(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_./-".contains(c));
    if plain {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// The allowlisted part of an environment, `lookup` reading one variable.
pub fn child_env(lookup: impl Fn(&str) -> Option<OsString>) -> Vec<(&'static str, OsString)> {
    ENV_ALLOWLIST
        .iter()
        .filter_map(|key| lookup(key).map(|value| (*key, value)))
        .collect()
}

fn worker_env() -> Vec<(&'static str, OsString)> {
    child_env(|key| std::env::var_os(key))
}

/// `agy models` prints `id<TAB>label` rows after a "Fetching..." line.
pub fn parse_model_list(stdout: &str) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = Vec::new();
    for line in stdout.split('\n') {
        let mut parts = line.split('\t').map(str::trim);
        let (Some(id), Some(label)) = (parts.next(), parts.next()) else {
            continue;
        };
        if id.is_empty() || label.is_empty() || rows.iter().any(|(seen, _)| seen == id) {
            continue;
        }
        rows.push((id.to_string(), label.to_string()));
    }
    rows
}

/// agy lists one id per model and effort (`gemini-4-neon-high`). Folds them
/// into one model per family with its efforts, the way agy's own model
/// switcher shows them.
pub fn group_models(rows: &[(String, String)]) -> Vec<AgentModel> {
    let mut families: Vec<AgentModel> = Vec::new();
    for (id, label) in rows {
        let (family_id, effort) = match EFFORT_ID.captures(id) {
            Some(found) => (found[1].to_string(), Some(found[2].to_string())),
            None => (id.clone(), None),
        };
        let index = match families.iter().position(|family| family.id == family_id) {
            Some(index) => index,
            None => {
                families.push(AgentModel {
                    label: EFFORT_LABEL.replace(label, "").into_owned(),
                    efforts: Vec::new(),
                    vision: has_vision(&family_id),
                    context_window: Some(context_window(&family_id)),
                    id: family_id,
                });
                families.len() - 1
            }
        };
        families[index].efforts.extend(effort);
    }
    for family in &mut families {
        family.efforts = EFFORTS
            .iter()
            .filter(|effort| family.efforts.iter().any(|have| have == *effort))
            .map(|effort| effort.to_string())
            .collect();
    }
    families
}

/// Context window per family, as agy reports it in ACP (`usage_update.size`, agy 1.5.18).
/// shortcut: a name rule, since `agy models` does not say; an unknown family gets the smallest seen.
pub fn context_window(id: &str) -> u64 {
    if id.starts_with("gemini") {
        return 1_048_576;
    }
    if id.starts_with("claude") {
        return 1_000_000;
    }
    131_072 // gpt-oss, and any family agy adds before this rule knows it
}

/// agy's Gemini and Claude models read images; its text-only gpt-oss drops them without an error.
/// shortcut: a name rule, since `agy models` does not say; add a family here when agy ships one.
pub fn has_vision(id: &str) -> bool {
    !id.starts_with("gpt-oss")
}

/// The model a new agy session starts on (gemini-4-neon-high), which the catalog offers as `default`.
pub fn default_model() -> AgentModel {
    AgentModel {
        id: DEFAULT_MODEL.into(),
        label: String::new(),
        efforts: Vec::new(),
        vision: true,
        context_window: Some(context_window("gemini-4-neon")),
    }
}

/// The agy model id for a family and a requested effort; ids without efforts pass through.
pub fn agy_model_id(model: &str, effort: Option<&str>, families: &[AgentModel]) -> String {
    let Some(efforts) = families
        .iter()
        .find(|family| family.id == model)
        .map(|family| &family.efforts)
        .filter(|efforts| !efforts.is_empty())
    else {
        return model.to_string();
    };
    let has = |effort: &str| efforts.iter().any(|have| have == effort);
    let wanted = match effort {
        Some("minimal" | "off") => Some("low"),
        other => other,
    };
    if let Some(wanted) = wanted
        && has(wanted)
    {
        return format!("{model}-{wanted}");
    }
    // No or unknown effort: agy's own switcher starts at high.
    let fallback = ["high", "medium", "low", "xhigh"]
        .into_iter()
        .find(|candidate| has(candidate))
        .unwrap_or("high");
    format!("{model}-{fallback}")
}

static QUOTA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)quota reached|individual quota|upgrade your subscription")
        .expect("valid regex")
});
static RATE_LIMITED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b429\b|RESOURCE_EXHAUSTED|rate.?limit|too many requests")
        .expect("valid regex")
});
static SIGNED_OUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)UNAUTHENTICATED|\b401\b|auth(entication)? required|not signed in|not logged in|please sign in|sign in again|log ?in again|interactive login").expect("valid regex")
});
static CONTEXT_OVERFLOW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)context (window|length)|too many tokens|prompt is too long")
        .expect("valid regex")
});
static BAD_REQUEST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(invalid|unknown|unsupported) model|unknown flag|flag provided but not defined|unknown command").expect("valid regex")
});

/// The router kind of an agy failure text; `retryable` decides the unrecognized case.
pub fn classify_agy_error(text: &str, retryable: bool) -> ErrorKind {
    // A subscription quota does not clear in seconds; the router retries rate_limited, so it is permanent.
    if QUOTA.is_match(text) {
        ErrorKind::Permanent
    } else if RATE_LIMITED.is_match(text) {
        ErrorKind::RateLimited
    } else if SIGNED_OUT.is_match(text) {
        ErrorKind::AuthExpired
    } else if CONTEXT_OVERFLOW.is_match(text) {
        ErrorKind::ContextOverflow
    } else if BAD_REQUEST.is_match(text) || !retryable {
        ErrorKind::Permanent
    } else {
        ErrorKind::Transient
    }
}

/// Router outcome of one ACP turn.
pub fn agy_turn_result(result: AcpTurnResult, bin: &str, host: &str) -> TurnResult {
    let (stop_reason, usage, calls) = match result {
        AcpTurnResult::Aborted => return TurnResult::Aborted,
        // A binary that cannot start is a setup error, not a blip.
        AcpTurnResult::Failed {
            spawn_error: Some(error),
            ..
        } => {
            return TurnResult::Failed {
                message: setup_error(&error, bin, host),
                kind: ErrorKind::Permanent,
            };
        }
        // agy dying before it answered is a crash: safe to retry. An error it answered is not.
        AcpTurnResult::Failed {
            message,
            rpc_error,
            stderr,
            ..
        } => {
            let kind = classify_agy_error(&format!("{message}\n{stderr}"), !rpc_error);
            let message = if kind == ErrorKind::AuthExpired {
                signed_out_error(bin, &message, host)
            } else {
                message
            };
            return TurnResult::Failed { message, kind };
        }
        AcpTurnResult::Done {
            stop_reason,
            usage,
            calls,
        } => (stop_reason, usage, calls),
    };
    // The turn is cancelled on purpose once the model has made its calls.
    if calls > 0 {
        return TurnResult::Ok {
            usage,
            truncated: false,
        };
    }
    match stop_reason.as_str() {
        "end_turn" => TurnResult::Ok {
            usage,
            truncated: false,
        },
        // agy hit its own limit (output tokens, or model requests) before the answer was complete.
        "max_tokens" | "max_turn_requests" => TurnResult::Ok {
            usage,
            truncated: true,
        },
        "refusal" => TurnResult::Failed {
            message: "agy refused the request".into(),
            kind: ErrorKind::Permanent,
        },
        other => TurnResult::Failed {
            message: format!("agy ended the turn unexpectedly ({other})"),
            kind: ErrorKind::Transient,
        },
    }
}

/// agy's session ids are uuids (8-4-4-4-12 hex); anything else never becomes a path.
pub fn is_uuid(id: &str) -> bool {
    id.len() == 36
        && id.char_indices().all(|(index, c)| match index {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// agy keeps every session as a conversation under its data dir (~0.5 MB each,
/// with the whole flattened history and tool results). Each router call is a
/// throwaway session, so its records go.
/// shortcut: rows in the shared conversation_summaries.db stay; prune them if that file grows.
pub async fn forget_session(data_dir: &Path, session_id: &str) {
    if !is_uuid(session_id) {
        return;
    }
    let paths = [
        format!("conversations/{session_id}.db"),
        format!("conversations/{session_id}.db-wal"),
        format!("conversations/{session_id}.db-shm"),
        format!("brain/{session_id}"),
        format!("annotations/{session_id}.pbtxt"),
    ];
    for path in paths {
        remove_path(&data_dir.join(path)).await;
    }
}

/// `rm -rf` of one path: a missing one is fine.
async fn remove_path(path: &Path) {
    let _ = match tokio::fs::symlink_metadata(path).await {
        Ok(meta) if meta.is_dir() => tokio::fs::remove_dir_all(path).await,
        Ok(_) => tokio::fs::remove_file(path).await,
        Err(_) => Ok(()),
    };
}

/// The user's home: $HOME, else `/`.
pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

/// The Antigravity boundary: what [`crate::provider`] needs from agy.
pub struct Antigravity {
    /// The saved agy path (empty = auto), read on every call so a saved change applies at once.
    bin: Arc<RwLock<String>>,
    home: PathBuf,
    data_dir: PathBuf,
    /// The catalog of the last successful listing, and the binary that listed it.
    families: Mutex<Option<(String, Vec<AgentModel>)>>,
}

impl Antigravity {
    pub fn new(bin: Arc<RwLock<String>>) -> Self {
        let home = home_dir();
        let data_dir = home.join(".gemini").join("antigravity-cli");
        Self::with_dirs(bin, home, data_dir)
    }

    /// `home` decides where agy is looked for; `data_dir` is agy's own data dir.
    pub fn with_dirs(bin: Arc<RwLock<String>>, home: PathBuf, data_dir: PathBuf) -> Self {
        Self {
            bin,
            home,
            data_dir,
            families: Mutex::new(None),
        }
    }

    pub fn binary(&self) -> AgyBinary {
        let configured = self
            .bin
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let env_bin = std::env::var("AGY_BIN").ok();
        resolve_agy_binary(&configured, env_bin.as_deref(), &self.home)
    }

    /// Lists and groups the models of agy at `bin` (from [`Self::binary`]).
    pub async fn list_models(&self, bin: &str) -> Result<Vec<AgentModel>, AgyError> {
        let families = group_models(&list_agy_models(bin, MODELS_TIMEOUT).await?);
        // A listing of a binary replaced meanwhile must not become the new one's catalog.
        if self.binary().path == bin {
            *lock(&self.families) = Some((bin.to_string(), families.clone()));
        }
        Ok(families)
    }

    /// Cheap setup check: no model listing, no prompt.
    pub async fn probe(&self) -> AgentProbe {
        let AgyBinary { path, source } = self.binary();
        let (version, error) = agy_version(&path).await;
        // GEMINI_API_KEY alone does nothing: agy uses it only once settings.json picks the gemini provider.
        let api_key = std::env::var_os("GEMINI_API_KEY").is_some_and(|key| !key.is_empty())
            && model_provider(&self.data_dir).await == Some(json!("gemini"));
        AgentProbe {
            login: Login {
                command: login_command(&path),
                cwd: self.home.to_string_lossy().into_owned(),
            },
            binary: BinaryProbe {
                path,
                source,
                version,
                error,
            },
            // Presence only: the token file is never read and the key's value never leaves the worker.
            credentials: Credentials {
                token_file: self.data_dir.join("antigravity-oauth-token").exists(),
                api_key,
                adc: std::env::var("AGY_ADC_AUTH").as_deref() == Ok("true"),
            },
        }
    }

    /// One turn with agy at `bin` (from [`Self::binary`]). `Err` is a local
    /// failure (the workspace could not be prepared).
    pub async fn run(
        &self,
        bin: &str,
        turn: TurnOptions,
        on_event: &mut (dyn FnMut(TurnEvent) + Send),
    ) -> Result<TurnResult, String> {
        if *turn.cancel.borrow() {
            return Ok(TurnResult::Aborted);
        }
        // The catalog is normally loaded at registration; a turn that beats it loads it once.
        let cached = lock(&self.families)
            .clone()
            .filter(|(listed_by, _)| listed_by == bin);
        let known = match cached {
            Some((_, families)) => families,
            None => {
                let mut cancel = turn.cancel.clone();
                // Dropping the listing on an abort kills it.
                let listed = tokio::select! {
                    listed = self.list_models(bin) => listed,
                    () = fired(&mut cancel) => return Ok(TurnResult::Aborted),
                };
                match listed {
                    Ok(families) => families,
                    // Without a listing a family id cannot be mapped; an id with an effort is agy's own.
                    Err(error)
                        if turn.model != DEFAULT_MODEL && !EFFORT_ID.is_match(&turn.model) =>
                    {
                        return Ok(TurnResult::Failed {
                            message: error.message,
                            kind: error.kind,
                        });
                    }
                    Err(_) => Vec::new(),
                }
            }
        };
        let model = agy_model_id(&turn.model, turn.effort.as_deref(), &known);
        // Fresh empty workspace per turn: nothing for agy to read, and the deny hook lives here.
        let cwd = make_workspace().await.map_err(|error| error.to_string())?;
        let acp = turn_in(&cwd, bin, model, turn, on_event).await;
        // run_acp_turn has waited for agy to exit, so nothing writes these files any more.
        remove_path(&cwd).await;
        if let Ok(AcpTurn {
            session_id: Some(session_id),
            ..
        }) = &acp
        {
            forget_session(&self.data_dir, session_id).await;
        }
        let acp = acp.map_err(|error| error.to_string())?;
        Ok(agy_turn_result(acp.result, bin, &host()))
    }
}

async fn turn_in(
    cwd: &Path,
    bin: &str,
    model: String,
    turn: TurnOptions,
    on_event: &mut (dyn FnMut(TurnEvent) + Send),
) -> io::Result<AcpTurn> {
    let agents = cwd.join(".agents");
    tokio::fs::create_dir(&agents).await?;
    tokio::fs::write(agents.join("hooks.json"), HOOKS_JSON).await?;
    if *turn.cancel.borrow() {
        return Ok(AcpTurn {
            result: AcpTurnResult::Aborted,
            session_id: None,
        });
    }
    let session_meta = (!turn.system_prompt.trim().is_empty())
        .then(|| json!({ "antigravity": { "systemPrompt": { "append": turn.system_prompt } } }));
    let log_file = cwd.join("agy.log").to_string_lossy().into_owned();
    let options = AcpTurnOptions {
        bin,
        args: vec![
            "acp".into(),
            "--disable-telemetry".into(),
            "--log-file".into(),
            log_file,
        ],
        cwd,
        env: worker_env(),
        model_id: (model != DEFAULT_MODEL).then_some(model),
        session_meta,
        prompt: turn.prompt,
        tools: &turn.tools,
        mcp_tool_name: |name| format!("mcp_iii_{name}"),
        cancel: turn.cancel,
    };
    run_acp_turn(options, on_event).await
}

/// A private (0700) directory `provider-antigravity-XXXXXX` under the temp dir.
async fn make_workspace() -> io::Result<PathBuf> {
    loop {
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let dir = std::env::temp_dir().join(format!("provider-antigravity-{}", &suffix[..6]));
        match tokio::fs::DirBuilder::new().mode(0o700).create(&dir).await {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            created => return created.map(|()| dir),
        }
    }
}

/// Only `modelProvider` of agy's settings.json is looked at; a missing or broken file reads as unset.
async fn model_provider(data_dir: &Path) -> Option<Value> {
    let text = tokio::fs::read(data_dir.join("settings.json")).await.ok()?;
    serde_json::from_slice::<Value>(&text)
        .ok()?
        .get("modelProvider")
        .cloned()
}

/// `agy --version`: the version, or why agy cannot run.
async fn agy_version(bin: &str) -> (Option<String>, Option<String>) {
    let mut command = Command::new(bin);
    command
        .arg("--version")
        .env_clear()
        .envs(worker_env())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return (None, Some(binary_error(&error, bin))),
    };
    // As Node's execFile words a failed or timed-out command.
    let failed = |stderr: &[u8]| {
        format!(
            "Command failed: {bin} --version\n{}",
            String::from_utf8_lossy(stderr)
        )
    };
    match tokio::time::timeout(VERSION_TIMEOUT, child.wait_with_output()).await {
        Ok(Ok(output)) if output.status.success() => {
            let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
            ((!version.is_empty()).then_some(version), None)
        }
        Ok(Ok(output)) => (None, Some(failed(&output.stderr))),
        Ok(Err(error)) => (None, Some(error.to_string())),
        Err(_elapsed) => (None, Some(failed(b""))),
    }
}

/// `agy models` rows, killed after `timeout`; the error carries the kind the
/// settings screen needs to tell a signed-out agy from any other failure.
async fn list_agy_models(bin: &str, timeout: Duration) -> Result<Vec<(String, String)>, AgyError> {
    let mut command = Command::new(bin);
    command
        .arg("models")
        .env_clear()
        .envs(worker_env())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    detach(&mut command);
    let child = command.spawn().map_err(|error| AgyError {
        message: setup_error(&error, bin, &host()),
        kind: ErrorKind::Permanent,
    })?;
    let pid = child.id();
    let timed_out = Arc::new(AtomicBool::new(false));
    let mut listing = Listing {
        pid,
        timer: tokio::spawn({
            let timed_out = timed_out.clone();
            async move {
                tokio::time::sleep(timeout).await;
                timed_out.store(true, Ordering::SeqCst);
                signal_group(pid, libc::SIGKILL);
            }
        }),
        ended: false,
    };
    let output = child.wait_with_output().await;
    listing.ended = true;
    drop(listing);
    let output = output.map_err(|error| AgyError {
        message: format!("agy models failed: {error}"),
        kind: ErrorKind::Transient,
    })?;
    if output.status.success() {
        return Ok(parse_model_list(&String::from_utf8_lossy(&output.stdout)));
    }
    // Killed by the timer: a stall, not a verdict on the request.
    if timed_out.load(Ordering::SeqCst) {
        return Err(AgyError {
            message: format!("agy models timed out after {timeout:?}"),
            kind: ErrorKind::Transient,
        });
    }
    let mut stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    keep_tail(&mut stderr, STDERR_TAIL_BYTES);
    let code = output
        .status
        .code()
        .map_or_else(|| "null".into(), |code| code.to_string());
    let detail = format!("agy models exited with {code}: {}", stderr.trim());
    let kind = classify_agy_error(&stderr, false);
    let message = if kind == ErrorKind::AuthExpired {
        signed_out_error(bin, &detail, &host())
    } else {
        detail
    };
    Err(AgyError { message, kind })
}

/// An `agy models` run (its own process group). Dropped before it ended (a
/// cancelled turn, the worker shutting down), the group is killed.
struct Listing {
    pid: Option<u32>,
    timer: tokio::task::JoinHandle<()>,
    ended: bool,
}

impl Drop for Listing {
    fn drop(&mut self) {
        self.timer.abort();
        if !self.ended {
            signal_group(self.pid, libc::SIGKILL);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn rows(text: &str) -> Vec<(String, String)> {
        parse_model_list(text)
    }

    fn family(id: &str, label: &str, efforts: &[&str], vision: bool, window: u64) -> AgentModel {
        AgentModel {
            id: id.into(),
            label: label.into(),
            efforts: efforts.iter().map(|effort| effort.to_string()).collect(),
            vision,
            context_window: Some(window),
        }
    }

    #[test]
    fn parse_model_list_reads_agy_models_rows_and_skips_the_banner() {
        let rows = rows(
            "Fetching available models...\ngemini-4-neon-high\tGemini 4 Neon (High)\nclaude-opus-5-5-low\tClaude Opus 5.5 (Low)\n\n",
        );
        assert_eq!(
            rows,
            [
                ("gemini-4-neon-high", "Gemini 4 Neon (High)"),
                ("claude-opus-5-5-low", "Claude Opus 5.5 (Low)"),
            ]
            .map(|(id, label)| (id.to_string(), label.to_string()))
        );
    }

    #[test]
    fn group_models_folds_effort_variants_into_one_family_like_agys_own_switcher() {
        let rows = rows(
            &[
                "gemini-4-neon-high\tGemini 4 Neon (High)",
                "gemini-4-neon-xhigh\tGemini 4 Neon (XHigh)",
                "gemini-4-neon-low\tGemini 4 Neon (Low)",
                "gemini-pro-orchestrator-neon\tOrchestrator (Neon)",
                "gpt-oss-120b-medium\tGPT-OSS 120B (Medium)",
            ]
            .join("\n"),
        );
        assert_eq!(
            group_models(&rows),
            [
                family(
                    "gemini-4-neon",
                    "Gemini 4 Neon",
                    &["low", "high", "xhigh"],
                    true,
                    1_048_576
                ),
                family(
                    "gemini-pro-orchestrator-neon",
                    "Orchestrator (Neon)",
                    &[],
                    true,
                    1_048_576
                ),
                family("gpt-oss-120b", "GPT-OSS 120B", &["medium"], false, 131_072),
            ]
        );
    }

    #[test]
    fn context_window_matches_what_agy_reports_per_family_and_is_small_for_an_unknown_one() {
        assert_eq!(context_window("gemini-3.8-flash"), 1_048_576);
        assert_eq!(context_window("claude-opus-5-5"), 1_000_000);
        assert_eq!(context_window("gpt-oss-120b"), 131_072);
        assert_eq!(context_window("some-new-family"), 131_072);
    }

    #[test]
    fn agy_model_id_maps_a_family_and_effort_to_the_agy_id() {
        let families = [
            family(
                "gemini-4-neon",
                "Gemini 4 Neon",
                &["low", "medium", "high", "xhigh"],
                true,
                1,
            ),
            family("gpt-oss-120b", "GPT-OSS 120B", &["medium"], false, 1),
        ];
        assert_eq!(
            agy_model_id("gemini-4-neon", Some("xhigh"), &families),
            "gemini-4-neon-xhigh"
        );
        assert_eq!(
            agy_model_id("gemini-4-neon", Some("minimal"), &families),
            "gemini-4-neon-low"
        );
        assert_eq!(
            agy_model_id("gemini-4-neon", None, &families),
            "gemini-4-neon-high"
        );
        assert_eq!(
            agy_model_id("gpt-oss-120b", Some("high"), &families),
            "gpt-oss-120b-medium"
        );
        // exact agy ids still work
        assert_eq!(
            agy_model_id("gemini-4-neon-low", Some("high"), &families),
            "gemini-4-neon-low"
        );
        assert_eq!(agy_model_id("default", Some("high"), &families), "default");
    }

    #[test]
    fn classify_agy_error_quota_is_permanent_short_limits_retry_deterministic_failures_do_not() {
        let kind = classify_agy_error;
        assert_eq!(
            kind("Individual quota reached. Resets in 0s.", true),
            ErrorKind::Permanent
        );
        assert_eq!(
            kind("RESOURCE_EXHAUSTED (code 429): per-minute limit", true),
            ErrorKind::RateLimited
        );
        assert_eq!(
            kind("HTTP 429 too many requests", false),
            ErrorKind::RateLimited
        );
        assert_eq!(kind("UNAUTHENTICATED (401)", false), ErrorKind::AuthExpired);
        assert_eq!(
            kind("Authentication required", false),
            ErrorKind::AuthExpired
        );
        assert_eq!(
            kind("error: unknown flag: --frobnicate", true),
            ErrorKind::Permanent
        );
        assert_eq!(kind("model not found", false), ErrorKind::Permanent);
        assert_eq!(kind("stream reset", true), ErrorKind::Transient);
    }

    #[test]
    fn classify_agy_error_a_signed_out_agy_models_is_an_auth_failure() {
        let stderr = "agy models exited with 1: Error: Please sign in to view available models. Launch the CLI without arguments to sign in.";
        assert_eq!(classify_agy_error(stderr, false), ErrorKind::AuthExpired);
    }

    #[test]
    fn resolve_agy_binary_the_saved_setting_wins_over_agy_bin_then_the_usual_places() {
        let home = std::env::temp_dir().join(format!(
            "provider-antigravity-home-{}",
            uuid::Uuid::new_v4()
        ));
        let found = |path: &str, source| AgyBinary {
            path: path.into(),
            source,
        };
        assert_eq!(
            resolve_agy_binary(" /opt/agy ", Some("/env/agy"), &home),
            found("/opt/agy", BinarySource::Setting)
        );
        assert_eq!(
            resolve_agy_binary("", Some("/env/agy"), &home),
            found("/env/agy", BinarySource::Env)
        );
        assert_eq!(
            resolve_agy_binary("", None, &home),
            found("agy", BinarySource::Path)
        );
        // A turn runs agy from its own workspace: a relative path is resolved against the worker's cwd now.
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(
            resolve_agy_binary("", Some("./bin/agy"), &home),
            found(
                &cwd.join("bin").join("agy").to_string_lossy(),
                BinarySource::Env
            )
        );
        assert_eq!(
            resolve_agy_binary("", Some("agy"), &home),
            found("agy", BinarySource::Env),
            "a bare name stays a PATH lookup"
        );
        let local = home.join(".local").join("bin");
        std::fs::create_dir_all(&local).unwrap();
        std::fs::write(local.join("agy"), "").unwrap();
        assert_eq!(
            resolve_agy_binary("", None, &home),
            found(&local.join("agy").to_string_lossy(), BinarySource::Home)
        );
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn agy_turn_result_calls_win_over_the_cancel_a_crash_retries_a_refusal_does_not() {
        let usage = Some(Usage {
            input: Some(1),
            ..Usage::default()
        });
        let done = |stop_reason: &str, calls| AcpTurnResult::Done {
            stop_reason: stop_reason.into(),
            usage: usage.clone(),
            calls,
        };
        let failed = |message: &str, rpc_error, spawn_error| AcpTurnResult::Failed {
            message: message.into(),
            rpc_error,
            stderr: String::new(),
            spawn_error,
        };
        assert_eq!(
            agy_turn_result(done("cancelled", 2), "agy", "build-box"),
            TurnResult::Ok {
                usage: usage.clone(),
                truncated: false
            }
        );
        assert_eq!(
            agy_turn_result(done("max_tokens", 0), "agy", "build-box"),
            TurnResult::Ok {
                usage: usage.clone(),
                truncated: true
            }
        );
        assert_eq!(
            agy_turn_result(done("max_turn_requests", 0), "agy", "build-box"),
            TurnResult::Ok {
                usage: usage.clone(),
                truncated: true
            },
            "agy's request limit cut the answer short"
        );
        assert!(matches!(
            agy_turn_result(done("refusal", 0), "agy", "build-box"),
            TurnResult::Failed { .. }
        ));
        let kind = |result| match result {
            TurnResult::Failed { kind, .. } => Some(kind),
            _ => None,
        };
        let crash = agy_turn_result(
            failed("agent exited with 1", false, None),
            "agy",
            "build-box",
        );
        assert_eq!(kind(crash), Some(ErrorKind::Transient));
        let rpc = agy_turn_result(failed("bad request", true, None), "agy", "build-box");
        assert_eq!(kind(rpc), Some(ErrorKind::Permanent));
        let spawn_error = io::Error::from_raw_os_error(libc::EACCES);
        let no_exec = agy_turn_result(
            failed("spawn agy EACCES", false, Some(spawn_error)),
            "/x/agy",
            "build-box",
        );
        assert_eq!(
            no_exec,
            TurnResult::Failed {
                kind: ErrorKind::Permanent,
                message: "agy binary not usable: EACCES (/x/agy) on build-box; set the agy path in Settings > Antigravity or AGY_BIN".into(),
            }
        );
    }

    #[tokio::test]
    async fn a_stalled_agy_models_is_killed_at_the_timeout_and_reads_as_transient() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "provider-antigravity-stalled-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&dir).unwrap();
        let bin = dir.join("agy");
        std::fs::write(&bin, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let listed = list_agy_models(&bin.to_string_lossy(), Duration::from_millis(200)).await;
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            listed,
            Err(AgyError {
                message: "agy models timed out after 200ms".into(),
                kind: ErrorKind::Transient,
            })
        );
    }

    #[test]
    fn hooks_json_denies_every_tool_with_a_pre_tool_use_hook() {
        let hooks: Value = serde_json::from_str(HOOKS_JSON).unwrap();
        let hook = &hooks["provider-antigravity-deny-all"]["PreToolUse"][0];
        assert_eq!(hook["matcher"], "*");
        let command = hook["hooks"][0]["command"].as_str().unwrap();
        assert!(command.contains(r#""decision":"deny""#), "{command}");
    }

    #[test]
    fn child_env_passes_the_keyring_and_sign_in_variables_and_drops_iii_and_other_secrets() {
        let env: HashMap<&str, &str> = HashMap::from([
            ("HOME", "/h"),
            ("PATH", "/bin"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/bus"),
            ("AGY_ADC_AUTH", "true"),
            ("GOOGLE_CLOUD_QUOTA_PROJECT", "p"),
            ("III_URL", "ws://x"),
            ("III_TOKEN", "s"),
            ("OPENAI_API_KEY", "k"),
        ]);
        let passed: HashMap<&str, OsString> = child_env(|key| env.get(key).map(OsString::from))
            .into_iter()
            .collect();
        let expected: HashMap<&str, OsString> = [
            ("HOME", "/h"),
            ("PATH", "/bin"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/bus"),
            ("AGY_ADC_AUTH", "true"),
            ("GOOGLE_CLOUD_QUOTA_PROJECT", "p"),
        ]
        .into_iter()
        .map(|(key, value)| (key, OsString::from(value)))
        .collect();
        assert_eq!(passed, expected);
    }
}
