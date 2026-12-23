//! agy specifics: the binary, its environment, models and efforts, error
//! texts, the setup probe, one turn in a fresh workspace, and session cleanup.
//! [`crate::provider`] holds the llm-router plumbing around it.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::Duration;

use llm_router::types::events::{ErrorDetails, ErrorKind, Usage, UsageWindow};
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
/// `agy usage` takes about 3 s: it asks Google's servers.
const USAGE_TIMEOUT: Duration = Duration::from_millis(15_000);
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
/// ADC). [`NETWORK_ENV`] too. III_* and other worker secrets stay out.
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

/// Those of [`ENV_ALLOWLIST`] that say how agy signs in: its sign-in command
/// needs them too, or it would sign in where a turn doesn't look.
pub const SIGN_IN_ENV: [&str; 7] = [
    "GEMINI_API_KEY",
    "GOOGLE_GEMINI_BASE_URL",
    "AGY_ADC_AUTH",
    "GOOGLE_CLOUD_PROJECT",
    "GOOGLE_CLOUD_LOCATION",
    "GOOGLE_CLOUD_QUOTA_PROJECT",
    "GOOGLE_APPLICATION_CREDENTIALS",
];

/// How this computer reaches the network: its proxy, and the certificates of
/// one that opens TLS. Every agy gets them, turns too (P94), as a sign-in does
/// (`harness-accounts`).
pub const NETWORK_ENV: [&str; 13] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS",
    "CURL_CA_BUNDLE",
    "REQUESTS_CA_BUNDLE",
];

/// Where agy keeps its sign-in without a keyring: `agy acp --login`'s and
/// `agy login`'s.
const TOKEN_FILES: [&str; 2] = ["antigravity-oauth-token", "antigravity-oauth-token-unified"];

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
    /// agy's quota is spent; `message` is agy's own text. The provider adds what
    /// its last quota reading knows ([`usage_limit_error`]).
    UsageLimit {
        message: String,
    },
}

/// One limit of a model group, from `agy usage --json`.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct QuotaBucket {
    /// agy's id (`gemini-5h`, `3p-weekly`): its prefix names the model group.
    pub id: String,
    pub window: UsageWindow,
    /// What is left of the limit, 0 to 1.
    pub remaining_fraction: f64,
    /// When the window resets; `null` while it is idle.
    pub resets_at_ms: Option<u64>,
}

/// Models that share their limits, as agy groups them ("Gemini Models").
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct QuotaGroup {
    pub name: String,
    pub buckets: Vec<QuotaBucket>,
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
async fn signed_out_error(bin: &str, detail: &str) -> String {
    let (version, _) = agy_version(bin).await;
    format!(
        "The Antigravity CLI is not signed in on {}. Run `{}` in a terminal there, then try again. (agy: {})",
        host(),
        login_command(bin, version.as_deref()),
        detail.trim()
    )
}

/// The sign-in command as the user pastes it into a shell (P92): it works over
/// a sign-in that is there, where `agy acp --login` refuses.
pub fn login_command(bin: &str, version: Option<&str>) -> String {
    let agy = shell_word(bin);
    match version.is_some_and(too_old) {
        true => format!("{agy} update && {agy} login"),
        false => format!("{agy} login"),
    }
}

/// `agy login`, `agy logout` and `agy login --status` came with 1.5.28.
const SIGNS_IN_SINCE: [u64; 3] = [1, 5, 28];

/// Whether this agy has no `agy login`; one whose version isn't three numbers
/// is asked.
pub(crate) fn too_old(version: &str) -> bool {
    let numbers: Vec<u64> = version
        .split(['.', '-', ' '])
        .map_while(|part| part.parse().ok())
        .collect();
    numbers.len() >= 3 && numbers[..3] < SIGNS_IN_SINCE[..]
}

pub(crate) fn shell_word(word: &str) -> String {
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
        .chain(&NETWORK_ENV)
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

/// agy's texts for a spent quota (agy 1.5.22). Not "quota exceeded": Google
/// also says that for the per-minute 429s agy retries itself.
static QUOTA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)quota reached|individual quota|upgrade your subscription|exhausted your quota|quota exhausted|usage limit reached")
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
            let text = format!("{message}\n{stderr}");
            // Ahead of classify_agy_error: a quota text often carries a 429 too.
            if QUOTA.is_match(&text) {
                return TurnResult::UsageLimit { message };
            }
            let kind = classify_agy_error(&text, !rpc_error);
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
        other if other.to_ascii_lowercase().contains("quota") => TurnResult::UsageLimit {
            message: format!("stopReason {other}"),
        },
        other => TurnResult::Failed {
            message: format!("agy ended the turn unexpectedly ({other})"),
            kind: ErrorKind::Transient,
        },
    }
}

/// What a turn that hit agy's quota reports: the chat user's text, and the
/// usage-limit details that keep the router from retrying it. The window and
/// reset are those of the spent bucket of the model's group in `groups` (the
/// last quota reading), when it shows one.
pub fn usage_limit_error(
    model: &str,
    agy_text: &str,
    groups: &[QuotaGroup],
    now_ms: i64,
) -> (String, ErrorDetails) {
    // shortcut: `default` counts as Gemini, agy's own default (see default_model); a user who set
    // agy's default to Claude gets no window here.
    let (prefix, fallback) = if model == DEFAULT_MODEL || model.starts_with("gemini") {
        ("gemini-", "Gemini Models")
    } else {
        ("3p-", "Claude and GPT models")
    };
    let group = groups.iter().find(|group| {
        group
            .buckets
            .iter()
            .any(|bucket| bucket.id.starts_with(prefix))
    });
    // A bucket whose reset has passed is from an older window: it says nothing about this one.
    let spent = group
        .into_iter()
        .flat_map(|group| &group.buckets)
        .filter(|bucket| {
            bucket.remaining_fraction <= 0.0
                && bucket
                    .resets_at_ms
                    .is_none_or(|at| i64::try_from(at).is_ok_and(|at| at > now_ms))
        })
        .max_by_key(|bucket| bucket.resets_at_ms);
    let details = ErrorDetails::usage_limit(
        spent.map(|bucket| bucket.window),
        spent.and_then(|bucket| bucket.resets_at_ms),
    );
    let name = group
        .map(|group| group.name.as_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(fallback);
    let mut message = format!("Antigravity usage limit reached ({name}).");
    if let Some(at) = details.resets_at_ms {
        message.push_str(&format!(" Resets at {}.", rfc3339(at)));
    }
    message.push_str(&format!(" (agy: {})", agy_text.trim()));
    (message, details)
}

/// The groups of `agy usage --json` (agy 1.5.22: `command.data.groups[].buckets[]`);
/// `None` when none has a bucket. A bucket without an id or fraction, or with a
/// window other than `5h` and `weekly`, is skipped, and so is a group left with none.
pub fn parse_usage(stdout: &str) -> Option<Vec<QuotaGroup>> {
    let value: Value = serde_json::from_str(stdout.trim()).ok()?;
    let groups = value.pointer("/command/data/groups")?.as_array()?;
    let bucket = |bucket: &Value| {
        let window = match bucket["window"].as_str()? {
            "5h" => UsageWindow::FiveHour,
            "weekly" => UsageWindow::Week,
            _ => return None,
        };
        Some(QuotaBucket {
            id: bucket["id"].as_str()?.to_string(),
            window,
            remaining_fraction: bucket["remaining_fraction"].as_f64()?.clamp(0.0, 1.0),
            // agy sends 1970-01-01T00:00:00Z for a window that is idle.
            resets_at_ms: bucket["reset_time"]
                .as_str()
                .and_then(rfc3339_ms)
                .filter(|at| *at > 0),
        })
    };
    let groups: Vec<QuotaGroup> = groups
        .iter()
        .map(|group| QuotaGroup {
            name: group["name"].as_str().unwrap_or_default().to_string(),
            buckets: group["buckets"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(bucket)
                .collect(),
        })
        .filter(|group| !group.buckets.is_empty())
        .collect();
    (!groups.is_empty()).then_some(groups)
}

/// Milliseconds since the epoch of an RFC 3339 time (`2026-12-09T12:40:53Z`,
/// with or without a fraction, `Z` or an offset); `None` for anything else
/// or a time before 1970.
pub fn rfc3339_ms(text: &str) -> Option<u64> {
    fn number(digits: &[u8]) -> Option<i64> {
        (!digits.is_empty() && digits.iter().all(u8::is_ascii_digit))
            .then(|| digits.iter().fold(0, |n, d| n * 10 + i64::from(d - b'0')))
    }
    let text = text.trim().as_bytes();
    let at = |index: usize, allowed: &[u8]| text.get(index).is_some_and(|c| allowed.contains(c));
    if text.len() < 20
        || !(at(4, b"-") && at(7, b"-") && at(10, b"Tt ") && at(13, b":") && at(16, b":"))
    {
        return None;
    }
    let (year, month, day) = (
        number(&text[..4])?,
        number(&text[5..7])?,
        number(&text[8..10])?,
    );
    let (hour, minute, second) = (
        number(&text[11..13])?,
        number(&text[14..16])?,
        number(&text[17..19])?,
    );
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let mut rest = &text[19..];
    let mut millis = 0;
    if let Some(fraction) = rest.strip_prefix(b".") {
        let len = fraction.iter().take_while(|c| c.is_ascii_digit()).count();
        let mut digits = fraction[..len].to_vec();
        digits.resize(3, b'0');
        millis = number(&digits[..3])?;
        rest = &fraction[len..];
    }
    let offset_minutes = match rest {
        [b'Z' | b'z'] => 0,
        [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
            let minutes = number(&[*h1, *h2])? * 60 + number(&[*m1, *m2])?;
            if *sign == b'-' { -minutes } else { minutes }
        }
        _ => return None,
    };
    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second
        - offset_minutes * 60;
    u64::try_from(seconds * 1_000 + millis).ok()
}

/// `2026-12-09T12:40:53Z` for milliseconds since the epoch.
pub fn rfc3339(ms: u64) -> String {
    let seconds = i64::try_from(ms / 1_000).unwrap_or(i64::MAX);
    let (days, time) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        time / 3_600,
        time / 60 % 60,
        time % 60
    )
}

/// Days from 1970-01-01 to a Gregorian date (Howard Hinnant's days_from_civil).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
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

    /// agy's own folder.
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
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
        let stdout = run_agy(bin, &["models"], MODELS_TIMEOUT).await?;
        let families = group_models(&parse_model_list(&stdout));
        // A listing of a binary replaced meanwhile must not become the new one's catalog.
        if self.binary().path == bin {
            *lock(&self.families) = Some((bin.to_string(), families.clone()));
        }
        Ok(families)
    }

    /// The account's quota per model group: `agy usage --json` at `bin` (read-only, needs the network).
    pub async fn usage(&self, bin: &str) -> Result<Vec<QuotaGroup>, AgyError> {
        let stdout = run_agy(bin, &["usage", "--json"], USAGE_TIMEOUT).await?;
        if let Some(groups) = parse_usage(&stdout) {
            return Ok(groups);
        }
        // agy's JSON answer says why in `response`.
        let mut said = serde_json::from_str::<Value>(stdout.trim())
            .ok()
            .and_then(|answer| answer["response"].as_str().map(String::from))
            .unwrap_or(stdout);
        keep_tail(&mut said, STDERR_TAIL_BYTES);
        let detail = format!("agy usage --json gave no quota: {}", said.trim());
        Err(agy_failure(bin, detail, &said).await)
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
                command: login_command(&path, version.as_deref()),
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
                token_file: TOKEN_FILES
                    .iter()
                    .any(|file| self.data_dir.join(file).exists()),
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
        let mut cancel = turn.cancel.clone();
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
        Ok(match agy_turn_result(acp.result, bin, &host()) {
            TurnResult::Failed {
                message,
                kind: kind @ ErrorKind::AuthExpired,
            } => tokio::select! {
                message = signed_out_error(bin, &message) => TurnResult::Failed { message, kind },
                () = fired(&mut cancel) => TurnResult::Aborted,
            },
            result => result,
        })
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
pub(crate) async fn agy_version(bin: &str) -> (Option<String>, Option<String>) {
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

/// How `agy <args>` ended, whatever it said: killed after `timeout`, which is
/// an error, as is an agy that doesn't start.
pub(crate) async fn agy_output(
    bin: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<Output, AgyError> {
    let what = format!("agy {}", args.join(" "));
    let mut command = Command::new(bin);
    command
        .args(args)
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
        message: format!("{what} failed: {error}"),
        kind: ErrorKind::Transient,
    })?;
    // Killed by the timer: a stall, not a verdict on the request.
    if !output.status.success() && timed_out.load(Ordering::SeqCst) {
        return Err(AgyError {
            message: format!("{what} timed out after {timeout:?}"),
            kind: ErrorKind::Transient,
        });
    }
    Ok(output)
}

/// The stdout of `agy <args>` (`models`, `usage --json`), killed after
/// `timeout`; the error carries the kind the settings screen needs to tell a
/// signed-out agy from any other failure.
async fn run_agy(bin: &str, args: &[&str], timeout: Duration) -> Result<String, AgyError> {
    let output = agy_output(bin, args, timeout).await?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    // An agy that explains itself on stdout (a JSON answer) and not on stderr is still read.
    let said = if output.stderr.is_empty() {
        &output.stdout
    } else {
        &output.stderr
    };
    let mut said = String::from_utf8_lossy(said).into_owned();
    keep_tail(&mut said, STDERR_TAIL_BYTES);
    let code = output
        .status
        .code()
        .map_or_else(|| "null".into(), |code| code.to_string());
    let detail = format!("agy {} exited with {code}: {}", args.join(" "), said.trim());
    Err(agy_failure(bin, detail, &said).await)
}

/// A failure agy explained in `said`: classified, and a signed-out one says how to sign in.
async fn agy_failure(bin: &str, detail: String, said: &str) -> AgyError {
    let kind = classify_agy_error(said, false);
    let message = if kind == ErrorKind::AuthExpired {
        signed_out_error(bin, &detail).await
    } else {
        detail
    };
    AgyError { message, kind }
}

/// An agy run of [`agy_output`] (its own process group). Dropped before it ended
/// (a cancelled turn, the worker shutting down), the group is killed.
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

    fn failed(message: &str, rpc_error: bool) -> AcpTurnResult {
        AcpTurnResult::Failed {
            message: message.into(),
            rpc_error,
            stderr: String::new(),
            spawn_error: None,
        }
    }

    #[test]
    fn every_quota_text_of_agy_is_a_usage_limit_and_never_a_plain_rate_limit() {
        for text in [
            "Individual quota reached. Resets in 0s.",
            "You have exhausted your quota on this model.",
            "USAGE LIMIT REACHED",
            "Quota exhausted",
            "RESOURCE_EXHAUSTED (code 429): You have exhausted your quota on this model.",
        ] {
            assert_ne!(
                classify_agy_error(text, true),
                ErrorKind::RateLimited,
                "{text}"
            );
            assert_eq!(
                agy_turn_result(failed(text, true), "agy", "build-box"),
                TurnResult::UsageLimit {
                    message: text.into()
                },
                "{text}"
            );
        }
        // Google's per-minute limit, which agy retries itself, stays a plain rate limit.
        let per_minute = "RESOURCE_EXHAUSTED (code 429): Quota exceeded for requests per minute";
        assert!(matches!(
            agy_turn_result(failed(per_minute, true), "agy", "build-box"),
            TurnResult::Failed {
                kind: ErrorKind::RateLimited,
                ..
            }
        ));
    }

    #[test]
    fn a_stop_reason_naming_the_quota_is_the_usage_limit_not_an_unexpected_end() {
        let done = |stop_reason: &str| AcpTurnResult::Done {
            stop_reason: stop_reason.into(),
            usage: None,
            calls: 0,
        };
        assert_eq!(
            agy_turn_result(done("quota_exhausted"), "agy", "build-box"),
            TurnResult::UsageLimit {
                message: "stopReason quota_exhausted".into()
            }
        );
        assert!(matches!(
            agy_turn_result(done("something_new"), "agy", "build-box"),
            TurnResult::Failed {
                kind: ErrorKind::Transient,
                ..
            }
        ));
    }

    const USAGE_SAMPLE: &str = include_str!("../tests/fixtures/agy-usage.json");

    #[test]
    fn parse_usage_reads_a_real_agy_answer_and_an_idle_window_has_no_reset() {
        // As serde_json reads it, which can differ from the literal in the last bit.
        let fraction = |text: &str| serde_json::from_str::<f64>(text).unwrap();
        let bucket = |id: &str, window, remaining_fraction, resets_at_ms| QuotaBucket {
            id: id.into(),
            window,
            remaining_fraction,
            resets_at_ms,
        };
        assert_eq!(
            parse_usage(USAGE_SAMPLE),
            Some(vec![
                QuotaGroup {
                    name: "Gemini Models".into(),
                    buckets: vec![
                        bucket(
                            "gemini-weekly",
                            UsageWindow::Week,
                            fraction("0.9955401420593262"),
                            rfc3339_ms("2026-12-09T12:40:53Z")
                        ),
                        bucket(
                            "gemini-5h",
                            UsageWindow::FiveHour,
                            1.0,
                            Some(1_796_251_253_000)
                        ),
                    ],
                },
                QuotaGroup {
                    name: "Claude and GPT models".into(),
                    buckets: vec![
                        bucket(
                            "3p-weekly",
                            UsageWindow::Week,
                            fraction("0.9824401140213013"),
                            rfc3339_ms("2026-12-04T17:32:25Z")
                        ),
                        // reset_time 1970-01-01T00:00:00Z: the window is idle.
                        bucket("3p-5h", UsageWindow::FiveHour, 1.0, None),
                    ],
                },
            ])
        );
    }

    #[test]
    fn parse_usage_skips_what_it_does_not_know_and_clamps_the_fraction() {
        let answer = json!({ "command": { "data": { "groups": [{ "name": "G", "buckets": [
            { "id": "g-day", "window": "daily", "remaining_fraction": 0.5 },
            { "id": "g-5h", "window": "5h", "remaining_fraction": 1.5, "reset_time": "soon" },
            { "id": "g-weekly", "window": "weekly", "remaining_fraction": -1 },
            { "window": "weekly", "remaining_fraction": 1 },
        ] }] } } });
        let groups = parse_usage(&answer.to_string()).unwrap();
        let buckets: Vec<(&str, f64, Option<u64>)> = groups[0]
            .buckets
            .iter()
            .map(|bucket| {
                (
                    bucket.id.as_str(),
                    bucket.remaining_fraction,
                    bucket.resets_at_ms,
                )
            })
            .collect();
        assert_eq!(buckets, [("g-5h", 1.0, None), ("g-weekly", 0.0, None)]);
        // No limit it knows: no quota, so usage() reports agy's answer as the error.
        let unknown = json!({ "command": { "data": { "groups": [
            { "name": "H", "buckets": [{ "id": "h-day", "window": "daily", "remaining_fraction": 1 }] },
        ] } } });
        assert_eq!(parse_usage(&unknown.to_string()), None);
        assert_eq!(parse_usage(r#"{"command":{"data":{"groups":[]}}}"#), None);
        assert_eq!(parse_usage("Please sign in to view account usage."), None);
        assert_eq!(parse_usage(r#"{"status":"ERROR","response":"x"}"#), None);
    }

    #[test]
    fn rfc3339_times_parse_to_epoch_milliseconds_and_format_back() {
        assert_eq!(rfc3339_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(rfc3339_ms("2026-12-02T22:40:53Z"), Some(1_796_251_253_000));
        assert_eq!(
            rfc3339_ms("2026-12-02T22:40:53.5Z"),
            Some(1_796_251_253_500)
        );
        assert_eq!(
            rfc3339_ms("2026-12-03T00:10:53+01:30"),
            Some(1_796_251_253_000)
        );
        assert_eq!(rfc3339_ms("2024-02-29T00:00:00Z"), Some(1_709_164_800_000));
        for bad in [
            "",
            "2026-12-02",
            "2026-13-02T00:00:00Z",
            "2026-12-02T22:40:53",
            "soon",
        ] {
            assert_eq!(rfc3339_ms(bad), None, "{bad}");
        }
        assert_eq!(rfc3339(1_796_251_253_000), "2026-12-02T22:40:53Z");
        assert_eq!(rfc3339(1_709_164_800_000), "2024-02-29T00:00:00Z");
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
    }

    #[test]
    fn usage_limit_error_takes_the_window_and_reset_of_the_models_spent_bucket() {
        let mut groups = parse_usage(USAGE_SAMPLE).unwrap();
        let now = 1_796_240_000_000; // before every reset in the sample
        // Nothing spent in the reading: a usage limit all the same, with nothing more to say.
        let (message, details) =
            usage_limit_error("gemini-4-neon", "Quota exhausted", &groups, now);
        assert_eq!(details, ErrorDetails::usage_limit(None, None));
        assert_eq!(
            message,
            "Antigravity usage limit reached (Gemini Models). (agy: Quota exhausted)"
        );
        groups[1].buckets[0].remaining_fraction = 0.0; // 3p-weekly
        groups[0].buckets[1].remaining_fraction = 0.0; // gemini-5h
        let (message, details) =
            usage_limit_error("claude-opus-5-5", "Quota exhausted", &groups, now);
        assert_eq!(
            details,
            ErrorDetails::usage_limit(Some(UsageWindow::Week), rfc3339_ms("2026-12-04T17:32:25Z"))
        );
        assert_eq!(
            message,
            "Antigravity usage limit reached (Claude and GPT models). Resets at 2026-12-04T17:32:25Z. (agy: Quota exhausted)"
        );
        for model in ["gemini-4-neon", DEFAULT_MODEL] {
            let (_, details) = usage_limit_error(model, "x", &groups, now);
            assert_eq!(details.window, Some(UsageWindow::FiveHour), "{model}");
        }
        // A reading from before that window reset says nothing about this limit.
        let later = 1_796_251_253_001;
        let (_, details) = usage_limit_error("gemini-4-neon", "x", &groups, later);
        assert_eq!(details, ErrorDetails::usage_limit(None, None));
        // No reading at all.
        let (message, details) = usage_limit_error("gpt-oss-120b", "x", &[], now);
        assert_eq!(details, ErrorDetails::usage_limit(None, None));
        assert!(message.contains("(Claude and GPT models)"), "{message}");
    }

    #[test]
    fn classify_agy_error_a_signed_out_agy_models_is_an_auth_failure() {
        let stderr = "agy models exited with 1: Error: Please sign in to view available models. Launch the CLI without arguments to sign in.";
        assert_eq!(classify_agy_error(stderr, false), ErrorKind::AuthExpired);
        let usage = "Error: Please sign in to view account usage. Launch the CLI without arguments to sign in.";
        assert_eq!(classify_agy_error(usage, false), ErrorKind::AuthExpired);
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
        let listed = run_agy(
            &bin.to_string_lossy(),
            &["models"],
            Duration::from_millis(200),
        )
        .await;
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
    fn an_agy_without_login_is_known_by_its_version() {
        assert!(too_old("1.5.27"));
        assert!(too_old("1.4.99"));
        assert!(!too_old("1.5.28"));
        assert!(!too_old("1.6.1"));
        assert!(!too_old("2.0.0-rc.1"));
        assert!(!too_old("dev"));
        let command = |version| login_command("/opt/agy", version);
        assert_eq!(command(Some("1.6.1")), "/opt/agy login");
        assert_eq!(command(None), "/opt/agy login");
        assert_eq!(command(Some("1.5.27")), "/opt/agy update && /opt/agy login");
    }

    #[test]
    fn child_env_passes_the_keyring_sign_in_and_network_variables_and_drops_iii_and_other_secrets()
    {
        let env: HashMap<&str, &str> = HashMap::from([
            ("HOME", "/h"),
            ("PATH", "/bin"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/bus"),
            ("AGY_ADC_AUTH", "true"),
            ("GOOGLE_CLOUD_QUOTA_PROJECT", "p"),
            ("https_proxy", "http://proxy.example:3128"),
            ("SSL_CERT_FILE", "/etc/ssl/proxy.pem"),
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
            ("https_proxy", "http://proxy.example:3128"),
            ("SSL_CERT_FILE", "/etc/ssl/proxy.pem"),
        ]
        .into_iter()
        .map(|(key, value)| (key, OsString::from(value)))
        .collect();
        assert_eq!(passed, expected);
    }
}
