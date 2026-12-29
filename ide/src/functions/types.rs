//! Typed request/response shapes for the 5 `shell::*` (non-fs) functions.
//! These mirror the inline `json!()` schemas that lived in `main.rs` before
//! the transition to `RegisterFunction::new_async`. The wire format is
//! unchanged from prior versions.
//!
//! `ExecRequest` and `ExecBgRequest` use per-field custom deserializers so the
//! published JSON schema (visible in the engine's function listing) tells the
//! caller `command: string` while keeping the loose `timeout_ms` semantic
//! and the actionable error texts on type mismatches.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};

use crate::exec::ExecOutcome;
use crate::exec::missing_secret::MissingSecrets;
use crate::fs::FsScope;
use crate::jobs::{JobRecord, JobStatus};
use crate::target::Target;

/// Helpful error text for the recurring "argv-as-array in `command`"
/// mistake. Surfaced both from `deserialize_command` (typed-request path)
/// and from any remaining `Value` parsing sites so the LLM gets the same
/// recovery hint regardless of how the request was deserialized.
const COMMAND_ARRAY_HINT: &str = "'command' must be a string (got array). Pass the program name in \
     'command' and arguments in 'args', e.g. \
     {\"command\": \"sh\", \"args\": [\"-lc\", \"ls -la\"]}";

/// Reject anything that isn't a JSON string with the same actionable text the
/// loose `Value` handler used to produce. Keeps the LLM-recovery message
/// stable while letting the rest of the field be typed.
fn deserialize_command<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    use serde::de::Error;
    let v = serde_json::Value::deserialize(d)?;
    match v {
        serde_json::Value::String(s) => Ok(s),
        serde_json::Value::Array(_) => Err(D::Error::custom(COMMAND_ARRAY_HINT)),
        other => Err(D::Error::custom(format!(
            "'command' must be a string (got {})",
            other
        ))),
    }
}

/// Validate every element is a string with a per-index error. Returns
/// `Option<Vec<String>>` so the handler can distinguish `args: null` /
/// absent (`None`) from an empty array (`Some(vec![])`) — `parse_argv` uses
/// that distinction to decide whether to tokenize `command` via shell-words
/// (the legacy single-string path).
fn deserialize_args<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    use serde::de::Error;
    let v = serde_json::Value::deserialize(d)?;
    match v {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for (i, el) in arr.into_iter().enumerate() {
                match el {
                    serde_json::Value::String(s) => out.push(s),
                    other => {
                        return Err(D::Error::custom(format!(
                            "'args[{}]' must be a string (got {})",
                            i, other
                        )));
                    }
                }
            }
            Ok(Some(out))
        }
        other => Err(D::Error::custom(format!(
            "'args' must be an array of strings (got {})",
            other
        ))),
    }
}

/// Permissive deserializer: negative integers and floats silently fall back
/// to `None` so the caller hits the default timeout. This preserves the
/// long-standing wire contract documented in `functions/exec.rs` (covered by
/// e2e: `cases-exec-sandbox.ts`).
fn deserialize_timeout_ms<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(v.as_u64())
}

/// `secret_env` is references by variable name. The field's own error text
/// never quotes the payload, as serde's would: a value may stand in it.
fn deserialize_secret_env<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<BTreeMap<String, String>>, D::Error> {
    use serde::de::Error;
    let malformed = || {
        D::Error::custom(
            "'secret_env' must be an object of references, e.g. {\"TOKEN\": \"secret://once.<id>\"}",
        )
    };
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::Object(fields) => {
            let mut references = BTreeMap::new();
            for (name, reference) in fields {
                let serde_json::Value::String(reference) = reference else {
                    return Err(malformed());
                };
                references.insert(name, reference);
            }
            Ok(Some(references))
        }
        _ => Err(malformed()),
    }
}

/// Wire request for `shell::exec`.
// The schema is published to the engine's function listing so callers see field
// types up front instead of guessing from the description.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExecRequest {
    /// Program name (PATH-resolved) or path to an executable, as a string; put
    /// arguments in `args`.
    #[serde(deserialize_with = "deserialize_command")]
    pub command: String,
    /// Arguments, in order (all strings). Omit/null to tokenize `command`
    /// shell-words style; pass an array (even empty) to use it verbatim.
    // See `parse_argv` in `crate::exec::host`.
    #[serde(default, deserialize_with = "deserialize_args")]
    pub args: Option<Vec<String>>,
    /// Per-call timeout in milliseconds, capped at the configured max; negative
    /// or fractional values fall back to the default.
    // Caps at `cfg.max_timeout_ms`, falls back to `cfg.default_timeout_ms`
    // (loose wire semantic, preserved on purpose).
    #[serde(default, deserialize_with = "deserialize_timeout_ms")]
    pub timeout_ms: Option<u64>,
    /// Working directory (host only, S210 on sandbox); jail-confined like
    /// shell::fs::* paths (S215 on escape), must be an existing directory.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Internal harness filesystem scope; omitted from published schema.
    #[serde(default)]
    #[schemars(skip)]
    pub fs_scope: Option<FsScope>,
    /// Per-call env values (host only, S210 on sandbox); exec-hijacking keys
    /// (PATH, IFS, HOME, LD_*/DYLD_*, …) reject the whole call S210, and so do
    /// ones that load code, name a command, a proxy or a settings file
    /// (PYTHONPATH, EDITOR, HTTPS_PROXY, GIT_CONFIG*, …) unless the value turns
    /// them off (GIT_PAGER=cat). Put those into the command: env PYTHONPATH=….
    // Deny-only: see refused_env_key; values override forwarded ones, and
    // `env.allow` only gates forwarding from the worker's own environment.
    #[serde(default)]
    pub env: Option<BTreeMap<String, String>>,
    /// Secrets the user entered for this command (harness::ask::secret), for the
    /// program's environment: { VAR: "secret://once.<id>" }, at most 8, host
    /// only, never a value. Each is good for one call with exactly the command,
    /// args, cwd and variable it was entered for: args has to be a list, cwd
    /// absolute, env and stdin left out. Shows as [VAR] in the output. If one
    /// can't be read, nothing runs (S223).
    // Checked and read in `crate::exec::secret_env`.
    #[serde(default, deserialize_with = "deserialize_secret_env")]
    pub secret_env: Option<BTreeMap<String, String>>,
    /// Bytes written to the program's stdin, then EOF (host only, S210 on
    /// sandbox); omit to leave stdin at /dev/null.
    #[serde(default)]
    pub stdin: Option<String>,
    /// Whether the session moves into a git worktree this call adds (default
    /// true). Pass `false` to keep the session in its folder.
    // The turn hook reads it from the raw call (`worktree_follow`).
    #[allow(dead_code)]
    #[serde(default)]
    pub follow_worktree: Option<bool>,
    /// Where to run the command. Defaults to the host worker; pass
    /// `{ kind: "sandbox", sandbox_id }` to forward the call to a microVM.
    #[serde(default)]
    pub target: Target,
}

/// Wire request for `shell::exec_bg`.
// Extends `ExecRequest` with a caller-supplied background job ID.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExecBgRequest {
    /// Optional non-blank ID for observing shell::on-job-finished before
    /// execution. Must be unique among retained jobs in this worker. Omit
    /// or pass null to generate a job-UUID automatically.
    #[serde(default)]
    #[schemars(length(min = 1))]
    pub job_id: Option<String>,
    /// Program name (PATH-resolved) or path to an executable, as a string; put
    /// arguments in `args`.
    #[serde(deserialize_with = "deserialize_command")]
    pub command: String,
    /// Arguments, in order (all strings). Omit/null to tokenize `command`
    /// shell-words style; pass an array (even empty) to use it verbatim.
    // See `parse_argv` in `crate::exec::host`.
    #[serde(default, deserialize_with = "deserialize_args")]
    pub args: Option<Vec<String>>,
    /// Per-call timeout in milliseconds; ignored by host background jobs,
    /// forwarded to sandbox targets.
    // Sandbox targets go through `cfg.resolve_timeout`.
    #[serde(default, deserialize_with = "deserialize_timeout_ms")]
    pub timeout_ms: Option<u64>,
    /// Working directory (host only, S210 on sandbox); jail-confined like
    /// shell::fs::* paths (S215 on escape), must be an existing directory.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Internal harness filesystem scope; omitted from published schema.
    #[serde(default)]
    #[schemars(skip)]
    pub fs_scope: Option<FsScope>,
    /// Internal owning harness session, stamped (overwritten) by the harness
    /// call chokepoint; omitted from published schema. The job ends with that
    /// session, and shows in its Chat only when `vouched`.
    #[serde(default)]
    #[schemars(skip)]
    pub session_id: Option<String>,
    /// The call's metadata names the same session (`exec_bg::vouched`). Never
    /// read from the payload.
    #[serde(skip)]
    pub vouched: bool,
    /// Internal id of the agent's call, stamped with `session_id`; omitted
    /// from published schema.
    #[serde(default)]
    #[schemars(skip)]
    pub function_call_id: Option<String>,
    /// What it is, for the person: "Dev server".
    #[serde(default)]
    pub description: Option<String>,
    /// Per-call env values (host only, S210 on sandbox); exec-hijacking keys
    /// (PATH, IFS, HOME, LD_*/DYLD_*, …) reject the whole call S210, and so do
    /// ones that load code, name a command, a proxy or a settings file
    /// (PYTHONPATH, EDITOR, HTTPS_PROXY, GIT_CONFIG*, …) unless the value turns
    /// them off (GIT_PAGER=cat). Put those into the command: env PYTHONPATH=….
    // Deny-only: see refused_env_key; values override forwarded ones, and
    // `env.allow` only gates forwarding from the worker's own environment.
    #[serde(default)]
    pub env: Option<BTreeMap<String, String>>,
    /// Secrets the user entered for this command (harness::ask::secret), for the
    /// program's environment: { VAR: "secret://once.<id>" }, at most 8, host
    /// only, never a value. Each is good for one call with exactly the command,
    /// args, cwd and variable it was entered for: args has to be a list, cwd
    /// absolute, env and stdin left out. Shows as [VAR] in the output. If one
    /// can't be read, nothing runs (S223).
    // Checked and read in `crate::exec::secret_env`.
    #[serde(default, deserialize_with = "deserialize_secret_env")]
    pub secret_env: Option<BTreeMap<String, String>>,
    /// Bytes written to the program's stdin, then EOF (host only, S210 on
    /// sandbox); omit to leave stdin at /dev/null.
    #[serde(default)]
    pub stdin: Option<String>,
    /// Where to run: the host (default) or { kind: "sandbox", sandbox_id }.
    #[serde(default)]
    pub target: Target,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ExecResponse {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u64,
    pub timed_out: bool,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    /// True when the command exited while a process it left running still
    /// held its output. Each stream is then read until it closes, has been
    /// quiet for about a second, or is still being written at timeout_ms (and
    /// for at least a second after the exit, so a command that exits just
    /// before timeout_ms is read up to a second past it). The call returns
    /// when both reads have stopped. A stream holds what was written
    /// to it until its own read stopped: one that went quiet first misses
    /// what came later, and later output of that process is not captured. A
    /// process that must stay up belongs in shell::exec_bg.
    /// Host target only: a sandbox target does not report it (always false).
    pub output_open: bool,
    /// Credentials the output of a failed command says aren't set, and the
    /// command it was. Only for an agent's call.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing_secrets: Option<MissingSecrets>,
}

// `ExecOutcome` (backend-side) and `ExecResponse` (wire-side) hold the
// same 8 fields, and `missing_secrets` is the handler's; the conversion is a structural copy. Going through
// `From` instead of an inline manual copy in handlers means a future
// field added to one but not the other surfaces as a compile error
// rather than a silent drop.
impl From<ExecOutcome> for ExecResponse {
    fn from(o: ExecOutcome) -> Self {
        Self {
            exit_code: o.exit_code,
            stdout: o.stdout,
            stderr: o.stderr,
            duration_ms: o.duration_ms,
            timed_out: o.timed_out,
            stdout_truncated: o.stdout_truncated,
            stderr_truncated: o.stderr_truncated,
            output_open: o.output_open,
            missing_secrets: None,
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ExecBgResponse {
    pub job_id: String,
    pub argv: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KillRequest {
    pub job_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct KillResponse {
    pub job_id: String,
    pub killed: bool,
    pub status: JobStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Wire request for `shell::kill-session-jobs` (harness-internal).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct KillSessionJobsRequest {
    /// Harness sessions whose running background jobs are killed.
    pub session_ids: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct KillSessionJobsResponse {
    /// Ids of the jobs this call killed.
    pub killed: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StatusRequest {
    pub job_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StatusResponse {
    pub job: JobRecord,
    /// Present when the person stopped the job.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<&'static str>,
}

/// `shell::list` returns one `JobSummary` per record. argv, stdout, and
/// stderr are deliberately omitted: the global JOBS map is process-wide and
/// has no per-caller scope, so any caller could otherwise read every other
/// caller's command line and captured output (which may embed credentials).
/// Full records remain reachable via `shell::status <job_id>` — the random
/// UUID acts as an unguessable capability for that record.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JobSummary {
    pub id: String,
    pub status: JobStatus,
    pub started_at_ms: u64,
    pub finished_at_ms: Option<u64>,
    pub exit_code: Option<i32>,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

impl From<&JobRecord> for JobSummary {
    fn from(r: &JobRecord) -> Self {
        Self {
            id: r.id.clone(),
            status: r.status.clone(),
            started_at_ms: r.started_at_ms,
            finished_at_ms: r.finished_at_ms,
            exit_code: r.exit_code,
            stdout_truncated: r.stdout_truncated,
            stderr_truncated: r.stderr_truncated,
        }
    }
}

/// `shell::list` takes no arguments.
// Empty struct publishes an accurate (empty-object) request schema.
// Deliberately NOT `#[serde(deny_unknown_fields)]`: the engine injects a
// `_caller_worker_id` field into every call's payload, so a strict no-arg
// struct would reject EVERY call. The handler ignores the payload entirely
// (`move |_req: Value|` in main.rs) for the same reason.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListRequest {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListResponse {
    pub jobs: Vec<JobSummary>,
    pub count: usize,
}

/// `shell::config-status` takes no arguments.
// Empty struct publishes an accurate (empty-object) request schema, mirroring
// `ListRequest`. The response is `configuration::ReloadStatus`. NOT
// `deny_unknown_fields` — the engine-injected `_caller_worker_id` would
// otherwise be rejected; the handler ignores the payload.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConfigStatusRequest {}
