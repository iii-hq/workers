use anyhow::{Context, Result};
use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Root configuration for the shell worker: exec policy (timeouts, output
/// caps, allow/denylist, env forwarding), the fs jail, the sandbox toggle,
/// and the folded `coder::*` code surface. Stored in the `configuration`
/// worker under id `shell` and hot-reloaded on change.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ShellConfig {
    /// Hard cap, in milliseconds, on a foreground `shell::exec` call. A
    /// per-call `timeout_ms` above this is clamped down to it. Default 30000
    /// (30s); the shipped dev seed raises it to 120000 so real builds/tests
    /// are not reaped.
    #[serde(default = "default_max_timeout_ms")]
    pub max_timeout_ms: u64,

    /// Hard cap, in milliseconds, on a HOST background job (`shell::exec_bg`).
    /// `0` (the default) means UNBOUNDED — a host bg job runs until it exits or
    /// `shell::kill` terminates it. This is deliberately separate from
    /// `max_timeout_ms` (which bounds foreground `shell::exec`): background jobs
    /// are how callers run long work (installs, builds, dev servers), so binding
    /// them to the short foreground cap would kill legitimate jobs. Set a
    /// positive value to force-kill runaway bg jobs after that long.
    #[serde(default = "default_max_bg_timeout_ms")]
    pub max_bg_timeout_ms: u64,

    /// Timeout, in milliseconds, applied to a foreground `shell::exec` call
    /// when the caller omits `timeout_ms`. Always clamped to `max_timeout_ms`.
    /// Default 10000 (10s).
    #[serde(default = "default_default_timeout_ms")]
    pub default_timeout_ms: u64,

    /// Per-stream cap, in bytes, on captured stdout and stderr. Output beyond
    /// the cap is dropped and the response flags `stdout_truncated` /
    /// `stderr_truncated`. Default 1048576 (1 MiB).
    #[serde(default = "default_max_output_bytes")]
    pub max_output_bytes: usize,

    /// Default working directory for spawned commands. `null` (the default)
    /// runs children in the worker's own cwd. A per-call `cwd` or a
    /// harness-stamped session `base_dir` overrides it for that one call.
    #[serde(default)]
    pub working_dir: Option<PathBuf>,

    /// Environment policy for spawned commands (host target): whether the
    /// worker's env is forwarded to children, and which keys are
    /// forwardable/settable. See the field docs on `EnvConfig`.
    #[serde(default)]
    pub env: EnvConfig,

    /// ADVISORY ONLY. Regular expressions matched against the whole command
    /// line (`argv.join(" ")`). A match rejects the exec, but this is a
    /// best-effort guardrail, NOT the security boundary — the sandbox backend
    /// is. Do not rely on it to contain untrusted input: regexes over a joined
    /// argv are trivially evadable (quoting, env indirection, alternate paths).
    #[serde(default)]
    pub denylist_patterns: Vec<String>,

    /// Maximum number of live background jobs (`shell::exec_bg`). A spawn past
    /// the cap is rejected until a job finishes or is killed. Default 16.
    #[serde(default = "default_max_concurrent_jobs")]
    pub max_concurrent_jobs: usize,

    /// How long, in seconds, a FINISHED job record (status, exit code,
    /// captured output) stays queryable via `shell::status` before a
    /// background reaper evicts it. Default 3600 (1h).
    #[serde(default = "default_job_retention_secs")]
    pub job_retention_secs: u64,

    /// The filesystem jail shared by `shell::fs::*`, `coder::*`, and per-call
    /// exec `cwd` confinement. See the field docs on `FsConfig`.
    #[serde(default)]
    pub fs: FsConfig,

    /// The `iii-sandbox` microVM backend toggle for sandbox-targeted calls.
    #[serde(default)]
    pub sandbox: SandboxConfig,

    /// The folded `code` surface (`coder::*`) config: glob protection
    /// (`non_accessible_globs`), noise excludes (`default_exclude_globs`), and
    /// per-file/response budgets. The code resolver's ROOTS are NOT taken from
    /// here — it uses `fs.host_roots` so there is a single jail config
    /// (`code.base_path`/`base_paths` were removed from the schema in 0.7.0;
    /// stored values still carrying them are rejected at parse).
    #[serde(default)]
    pub code: crate::code::config::CoderConfig,

    /// Durable per-session change history (`shell::turns::*`): where the
    /// records and pre-image blobs live and how much disk they may use.
    #[serde(default)]
    pub turns: TurnsConfig,

    /// The Commit panel's "Generate" button (`shell::scm::commit-message`):
    /// repository conventions for the message, and a model of its own if the
    /// router's small model shouldn't write it. Read live on every call, so an
    /// edit applies without a restart.
    #[serde(default)]
    pub commit_messages: CommitMessagesConfig,

    /// Git worktrees made by `shell::worktree::create`. Read live on every
    /// call.
    #[serde(default)]
    pub worktrees: WorktreesConfig,

    /// Limits for `shell::repository::clone`, for clones that start after a
    /// change. `worktrees.keep_free_mb` holds for them too.
    #[serde(default)]
    pub repositories: RepositoriesConfig,

    #[serde(default, skip)]
    #[schemars(skip)]
    pub compiled_denylist: Vec<Regex>,
}

/// On-disk store for the per-session change history. Records are small JSON
/// files; pre-image bodies are content-addressed blobs shared across turns
/// and sessions, pruned oldest-first once `max_blob_bytes` is exceeded.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct TurnsConfig {
    /// Directory for `sessions/<id>.json` and `objects/<sha>`. Relative paths
    /// resolve against `III_COMPOSE_DIR` when available.
    #[serde(default = "default_turns_data_dir")]
    pub data_dir: String,
    /// Cap on the blob store in bytes. Default 256 MiB.
    #[serde(default = "default_turns_max_blob_bytes")]
    pub max_blob_bytes: u64,
    /// Largest file a turn snapshot takes, in bytes. Bigger files
    /// (databases, media, disk images, logs) are left out of the trees.
    /// Default 16 MiB.
    #[serde(default = "default_turns_snapshot_max_file_bytes")]
    pub snapshot_max_file_bytes: u64,
}

impl Default for TurnsConfig {
    fn default() -> Self {
        Self {
            data_dir: default_turns_data_dir(),
            max_blob_bytes: default_turns_max_blob_bytes(),
            snapshot_max_file_bytes: default_turns_snapshot_max_file_bytes(),
        }
    }
}

impl TurnsConfig {
    /// `data_dir` resolved against the Compose project directory.
    pub fn resolved_data_dir(&self) -> PathBuf {
        iii_worker_paths::resolve_path(&self.data_dir)
    }
}

/// Settings for `shell::worktree::create`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(default)]
pub struct WorktreesConfig {
    /// Keep up to three checkouts per repository, and let the files of a new
    /// worktree share their disk space with one of them until they change
    /// (APFS, Btrfs, XFS). Any other disk gets an ordinary checkout. Default
    /// true.
    pub fast_checkout: bool,
    /// How much of the disk a new worktree has to leave free, in MB. One that
    /// would leave less is refused before anything is fetched or written. `0`
    /// turns this off. Default 10240 (10 GB).
    pub keep_free_mb: u64,
    /// Give a new worktree the packages pnpm installed in the main checkout,
    /// when its lockfile asks for the same ones. They share their disk space
    /// until they change (APFS, Btrfs, XFS); on any other disk nothing is
    /// copied. Default true.
    pub packages: bool,
}

impl Default for WorktreesConfig {
    fn default() -> Self {
        Self {
            fast_checkout: true,
            keep_free_mb: 10_240,
            packages: true,
        }
    }
}

/// Settings for `shell::repository::clone`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(default)]
pub struct RepositoriesConfig {
    /// The largest repository that is cloned, with its files, in MB. A clone
    /// that gets larger is stopped and deleted. `0` turns this off. Default
    /// 51200 (50 GB).
    pub max_size_mb: u64,
    /// The most files a repository may have. One with more is refused before
    /// any of them is written. `0` turns this off. Default 1000000.
    pub max_files: u64,
    /// After so many seconds without any sign of progress a clone is stopped.
    /// `0` turns this off. Default 600.
    pub stall_secs: u64,
    /// The longest a clone may take altogether, in seconds. `0` turns this
    /// off. Default 86400 (a day).
    pub max_secs: u64,
    /// The hosts a clone may go to: `github.com` for https, with a port when it
    /// is not the usual one, and `ssh://git.example.com` for ssh. Empty (the
    /// default) allows every host.
    pub hosts: Vec<String>,
}

impl Default for RepositoriesConfig {
    fn default() -> Self {
        Self {
            max_size_mb: 51_200,
            max_files: 1_000_000,
            stall_secs: 600,
            max_secs: 86_400,
            hosts: Vec::new(),
        }
    }
}

/// Settings for LLM-written commit messages (`shell::scm::commit-message`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(default)]
pub struct CommitMessagesConfig {
    /// `llm-router` model that writes the message: `provider::model` or a bare
    /// model id. `null` (the default) lets the router's small model write it,
    /// in your style. With an `llm-router` too old for that, the chat's model
    /// writes.
    pub model: Option<String>,
    /// Reasoning effort sent to the model: `default` sends no reasoning
    /// override (the model's own default); otherwise `minimal`, `low`
    /// (the default), `medium`, `high` or `xhigh`. The router's `writing`
    /// settings have one of their own for this.
    pub thinking: CommitThinking,
    /// Free text appended to the prompt, e.g. "Use Conventional Commits".
    /// Takes precedence over the built-in style rules and over the router's
    /// `writing` settings. Empty by default.
    pub instructions: String,
}

impl CommitMessagesConfig {
    /// `model` trimmed; `None` when unset or blank.
    pub fn model_id(&self) -> Option<&str> {
        self.model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
    }
}

/// Reasoning effort for commit-message generation. Plain comments on the
/// variants (not doc comments) keep the published schema a flat `enum`.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CommitThinking {
    // Send no `thinking_level`: the model's own default applies.
    Default,
    Minimal,
    #[default]
    Low,
    Medium,
    High,
    Xhigh,
}

impl CommitThinking {
    /// The router `thinking_level` value, or `None` for `Default`.
    pub fn level(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::Minimal => Some("minimal"),
            Self::Low => Some("low"),
            Self::Medium => Some("medium"),
            Self::High => Some("high"),
            Self::Xhigh => Some("xhigh"),
        }
    }
}

fn default_turns_data_dir() -> String {
    iii_worker_paths::default_path("data/shell/turns")
}

/// Largest file a turn snapshot takes, by default. Bigger files (databases,
/// media, disk images, logs) are left out of the trees: re-hashing and storing
/// a whole copy of each every turn is what filled disks, and no turn reverts a
/// database from its history.
pub const DEFAULT_SNAPSHOT_MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

fn default_turns_snapshot_max_file_bytes() -> u64 {
    DEFAULT_SNAPSHOT_MAX_FILE_BYTES
}

fn default_turns_max_blob_bytes() -> u64 {
    256 * 1024 * 1024
}

fn default_max_timeout_ms() -> u64 {
    30_000
}
fn default_max_bg_timeout_ms() -> u64 {
    // 0 == unbounded: a host bg job is not force-killed by time, only by
    // shell::kill or natural exit. Operators set a positive cap to bound
    // runaway jobs.
    0
}
fn default_default_timeout_ms() -> u64 {
    10_000
}
fn default_max_output_bytes() -> usize {
    1_048_576
}
fn default_max_concurrent_jobs() -> usize {
    16
}
fn default_job_retention_secs() -> u64 {
    3600
}

/// A removed config key: `old` is gone; `new` is where it moved (`Some`), or
/// `None` if it has NO replacement (a pure removal — nothing to migrate to,
/// the value should simply be deleted). This crate does a HARD migration:
/// every 0.6.x key that no longer exists is rejected at parse, never
/// silently ignored or tolerated — there is no soft/gradual transition path.
struct RemovedKey {
    old: &'static str,
    new: Option<&'static str>,
    /// Version that removed the key — rendered per-hit so 0.7.0 and 0.8.0
    /// removals can share one error message.
    since: &'static str,
}
const fn renamed(old: &'static str, new: &'static str) -> RemovedKey {
    RemovedKey {
        old,
        new: Some(new),
        since: "0.7.0",
    }
}
const fn deleted(old: &'static str) -> RemovedKey {
    RemovedKey {
        old,
        new: None,
        since: "0.7.0",
    }
}
const fn deleted_in(old: &'static str, since: &'static str) -> RemovedKey {
    RemovedKey {
        old,
        new: None,
        since,
    }
}

/// Top-level keys removed in 0.7.0.
const REMOVED_TOP_LEVEL_KEYS: &[RemovedKey] = &[
    renamed("inherit_env", "env.inherit"),
    renamed("allowed_env", "env.allow"),
    // The one-shot coder->shell migration marker: pure internal bookkeeping
    // an operator never set, but still no exception — a hard migration means
    // EVERY 0.6.x artifact is rejected, not just the operator-facing ones.
    deleted("migrated_from_coder"),
];

/// Keys removed from the nested `fs` block in 0.7.0.
const REMOVED_FS_KEYS: &[RemovedKey] = &[renamed("host_root", "fs.host_roots")];

/// Keys removed from the nested `env` block in 0.7.0: an operator
/// half-migrating by nesting the OLD field names under the new block (e.g.
/// `env: { inherit_env: true }`) would otherwise hit `EnvConfig`'s
/// `deny_unknown_fields` with a generic serde "unknown field" error and no
/// migration guidance. Give it the same friendly hint as every other
/// removed-key case.
const REMOVED_ENV_KEYS: &[RemovedKey] = &[
    renamed("inherit_env", "env.inherit"),
    renamed("allowed_env", "env.allow"),
];

/// Keys removed from the nested `code` block in 0.7.0. Both were already
/// inert before removal — the code resolver has always taken its roots from
/// `fs.host_roots` — but "never had an effect" is not an exception to a hard
/// migration: a 0.6.x stored value carrying them must still be cleaned up,
/// not silently tolerated forever.
const REMOVED_CODE_KEYS: &[RemovedKey] = &[deleted("base_path"), deleted("base_paths")];

/// Exec-policy keys removed in 0.8.0: the shell is deny-only; command
/// allow/ask policy lives in the approval-gate (see
/// tech-specs/2026-06-agentic/shell-deny-only-policy.md).
const REMOVED_EXEC_KEYS: &[RemovedKey] = &[deleted_in("allowlist", "0.8.0")];

const CONFIGURATION_SET_HINT: &str =
    "If this is the stored value, rewrite it via configuration::set (id: shell).";

/// Check one nested object (or the top-level document, via `prefix == ""`)
/// against a table of removed keys, pushing a hint for every hit into `hits`.
/// Returns whether anything in `table` matched, so the caller can decide
/// which remedy sentence(s) to attach. Iterates the WHOLE table — never
/// short-circuits — so a value carrying multiple removed keys under the same
/// object gets every one named, not just the first.
fn scan_removed(
    obj: &serde_json::Map<String, serde_json::Value>,
    prefix: &str,
    table: &[RemovedKey],
    hits: &mut Vec<String>,
) -> bool {
    let mut hit = false;
    for key in table {
        if obj.contains_key(key.old) {
            hit = true;
            match key.new {
                Some(new) => hits.push(format!(
                    "`{prefix}{}` -> `{new}` (removed in {})",
                    key.old, key.since
                )),
                None => hits.push(format!(
                    "`{prefix}{}` (removed in {}, no replacement)",
                    key.old, key.since
                )),
            }
        }
    }
    hit
}

/// Fail closed on any 0.7.0-removed key, wherever serde would otherwise
/// silently ignore it and boot with a narrower (env forwarding), absent (fs
/// jail), or merely STALE (coder migration marker, inert code roots) state
/// than the operator intended. One traversal over the top-level document and
/// the nested `fs`/`env`/`code` objects, shared by `from_yaml` (via a
/// text->Value bridge, see its doc comment) and `from_json` — a future
/// removed key is wired into ONE place, not duplicated per funnel. Reports
/// every hit in a single error so an operator who left MULTIPLE removed keys
/// unmigrated fixes everything in one pass. This is a HARD migration: there
/// is no silent-ignore path for ANY removed key, including ones (like
/// `code.base_path`/`migrated_from_coder`) that were already inert before
/// removal — "harmless to keep" is not the same as "supported."
fn check_removed_keys(value: &serde_json::Value) -> Result<(), String> {
    let Some(obj) = value.as_object() else {
        return Ok(());
    };

    let mut hits = Vec::new();
    let env_hit = scan_removed(obj, "", REMOVED_TOP_LEVEL_KEYS, &mut hits);

    let fs_hit = obj
        .get("fs")
        .and_then(serde_json::Value::as_object)
        .is_some_and(|fs| scan_removed(fs, "fs.", REMOVED_FS_KEYS, &mut hits));

    // Half-migration: the OLD key names nested under the NEW `env:` block.
    let env_nested_hit = obj
        .get("env")
        .and_then(serde_json::Value::as_object)
        .is_some_and(|env| scan_removed(env, "env.", REMOVED_ENV_KEYS, &mut hits));

    let code_hit = obj
        .get("code")
        .and_then(serde_json::Value::as_object)
        .is_some_and(|code| scan_removed(code, "code.", REMOVED_CODE_KEYS, &mut hits));

    let exec_hit = scan_removed(obj, "", REMOVED_EXEC_KEYS, &mut hits);

    if hits.is_empty() {
        return Ok(());
    }

    let mut remedies = Vec::new();
    if env_hit || env_nested_hit {
        remedies
            .push("Nest env keys under `env:` (e.g. env: { inherit: true, allow: [PATH, HOME] }).");
    }
    if fs_hit {
        remedies.push("Set the fs jail under `fs: { host_roots: [<path>] }`.");
    }
    if code_hit {
        remedies.push("Delete `code.base_path`/`code.base_paths` — the code resolver's roots always come from `fs.host_roots`.");
    }
    if exec_hit {
        remedies.push(
            "Delete `allowlist` — the shell worker is deny-only (denylist_patterns); \
             command allow/ask policy lives in the approval-gate.",
        );
    }

    Err(format!(
        "removed config keys: {}. {} {CONFIGURATION_SET_HINT}",
        hits.join(", "),
        remedies.join(" "),
    ))
}

/// Environment policy for spawned commands (host target). Replaces the
/// 0.6.x top-level `inherit_env` / `allowed_env` keys (renamed in 0.7.0;
/// the old keys are rejected at parse with a migration hint).
///
/// `deny_unknown_fields`: unlike the request types (which deliberately
/// tolerate unknown fields the engine may inject), this struct has no such
/// fields and no forward-compat need to ignore extras. `check_removed_keys`
/// catches the anticipated half-migration (old names nested under `env:`)
/// with a friendly hint BEFORE deserialization; this attribute is the
/// backstop for anything that check doesn't know about (e.g. a typo).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvConfig {
    /// Forward the worker's ENTIRE environment to child processes. Toolchains
    /// (cargo, rustup, git, node) need this to find PATH/HOME/CARGO_HOME.
    /// WARNING: it also forwards any secrets in the worker's env to every
    /// command — run the worker with a clean environment if that matters.
    /// Even then a command gets no `III_URL`, `III_COMPOSE_*` or
    /// `III_CONFIG_NAME` unless `allow` lists the key.
    /// When false (the default), children start from a clean env containing
    /// only the keys listed in `allow`, plus the engine's telemetry opt-outs
    /// (`III_TELEMETRY_ENABLED`, `III_TELEMETRY_DEV` and the CI markers) when
    /// they are set.
    #[serde(default)]
    pub inherit: bool,
    /// Forwarding allowlist: when `inherit` is false, ONLY these keys (and the
    /// telemetry opt-outs, see `inherit`) are copied from the worker's env
    /// into the child. Has NO effect on the
    /// per-call `env` override on `shell::exec`/`shell::exec_bg` — that is
    /// deny-only, gated solely by the hardcoded dangerous-key list (PATH,
    /// IFS, HOME, LD_*/DYLD_*, GCONV_PATH, BASH_ENV, PYTHONSTARTUP,
    /// NODE_OPTIONS, ...), never by this list. Default: [PATH, HOME, LANG,
    /// LC_ALL, TERM]. git fetch/push over SSH needs the agent socket
    /// (SSH_AUTH_SOCK), but every child command then gets the agent's keys:
    /// add it only if that is intended.
    #[serde(default = "default_env_allow")]
    pub allow: Vec<String>,
}

fn default_env_allow() -> Vec<String> {
    vec!["PATH", "HOME", "LANG", "LC_ALL", "TERM"]
        .into_iter()
        .map(String::from)
        .collect()
}

impl Default for EnvConfig {
    fn default() -> Self {
        Self {
            inherit: false,
            allow: default_env_allow(),
        }
    }
}

#[cfg(test)]
impl EnvConfig {
    /// Test fixture: forward the worker's full env, like the shipped dev
    /// seed. Several unrelated test modules need an open exec env and would
    /// otherwise repeat `EnvConfig { inherit: true, ..Default::default() }`.
    pub fn inherit_all() -> Self {
        Self {
            inherit: true,
            ..Default::default()
        }
    }
}

/// The filesystem jail: which host roots are reachable through
/// `shell::fs::*`, `coder::*`, and per-call exec `cwd`, plus read/write
/// budgets and hard-denied paths.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FsConfig {
    /// Allowed jail roots. The FIRST entry is the PRIMARY root: relative wire
    /// paths and a relative per-call `cwd`/`base_dir` resolve against it.
    /// Absolute paths are accepted when they canonicalize inside ANY listed
    /// root. Empty means unjailed — refused at boot unless `allow_unjailed`
    /// is true. (The 0.6.x single-root `host_root` alias was removed in
    /// 0.7.0 and is rejected at parse with a migration hint.)
    #[serde(default)]
    pub host_roots: Vec<PathBuf>,
    /// Operator opt-in for running with an empty `host_roots`. When false
    /// (the default) the worker refuses to start unjailed — the entire host
    /// filesystem is reachable through `shell::fs::*` aside from the small
    /// denylist, which is rarely what the operator actually wants. Setting
    /// this to true is equivalent to acknowledging that fact (test
    /// harnesses, sandbox-only deployments).
    #[serde(default)]
    pub allow_unjailed: bool,
    /// Cap, in bytes, on a single `shell::fs::read` (S218 when exceeded).
    /// `0` (the default) means unlimited — safe because reads stream over a
    /// channel in 64 KiB chunks rather than buffering the file in memory; the
    /// cap exists to bound CALLER cost, not worker memory. The shipped seed
    /// sets 16777216 (16 MiB).
    #[serde(default = "default_max_read_bytes")]
    pub max_read_bytes: usize,
    /// Cap, in bytes, on a single `shell::fs::write` (S218 mid-stream when
    /// exceeded). `0` (the default) means unlimited — writes stream like
    /// reads, so the cap bounds caller cost, not worker memory. The shipped
    /// seed sets 16777216 (16 MiB).
    #[serde(default = "default_max_write_bytes")]
    pub max_write_bytes: usize,
    /// Absolute path prefixes that are hard-rejected (S215) by every fs
    /// operation and per-call exec `cwd`, even inside a jail root. A separate
    /// layer from `code.non_accessible_globs` (glob-based, show-but-lock).
    /// The folders where the `secrets` worker keeps its values, their keys and
    /// the manager token are denied without being listed.
    #[serde(default)]
    pub denylist_paths: Vec<PathBuf>,
    /// Permit setuid/setgid/sticky bits (the top octal digit, `mode & 0o7000`)
    /// in mkdir/chmod/write modes. Default false: a chmod to e.g. `4755`
    /// (setuid) is a privilege-escalation primitive when the worker runs as
    /// root, so the top bits are rejected with S210 unless an operator
    /// explicitly opts in here.
    #[serde(default)]
    pub allow_special_bits: bool,
    /// Process-level write confinement for a host `shell::exec`/`exec_bg`
    /// that carries the harness `fs_scope`. `off` (the default) runs it
    /// unconfined. `landlock` lets the child write only under the scope root,
    /// its grants, `exec_writable`, and the git dir of the root's repository;
    /// reads stay open. It fails closed: without Landlock a scoped exec is
    /// refused (S222), never run unconfined. Unscoped execs (console
    /// terminal, other workers) and sandbox targets are never confined.
    #[serde(default)]
    pub exec_confinement: ExecConfinement,
    /// Extra paths a confined exec may write under (temp, devices, caches,
    /// toolchains). A leading `~/` expands to `$HOME`; missing paths are
    /// skipped.
    #[serde(default = "default_exec_writable")]
    pub exec_writable: Vec<String>,
}

/// How a scoped host exec is confined. Plain comments on the variants keep
/// the published schema a flat `enum`.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExecConfinement {
    // No process-level confinement.
    #[default]
    Off,
    // Landlock write confinement (Linux 5.13+).
    Landlock,
}

/// Toggle for the `iii-sandbox` microVM exec backend.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SandboxConfig {
    /// Accept `target: { kind: "sandbox", sandbox_id }` calls and forward
    /// them to the `iii-sandbox` worker. When false, sandbox-targeted calls
    /// are rejected with S210. Default true.
    #[serde(default = "default_sandbox_enabled")]
    pub enabled: bool,
}

fn default_max_read_bytes() -> usize {
    0
}
fn default_max_write_bytes() -> usize {
    0
}
fn default_sandbox_enabled() -> bool {
    true
}
fn default_exec_writable() -> Vec<String> {
    [
        "/tmp",
        "/dev",
        "~/.cache",
        "~/.cargo",
        "~/.local/share/pnpm",
        "~/.gnupg",
    ]
    .map(String::from)
    .into()
}

impl FsConfig {
    /// Effective jail roots, in priority order (index 0 = primary). Empty
    /// means unjailed. Does NOT canonicalize — that happens once at backend
    /// construction.
    pub fn roots(&self) -> Vec<PathBuf> {
        self.host_roots.clone()
    }

    /// `denylist_paths`, and always where the `secrets` worker keeps what it
    /// holds ([`crate::kept_secrets`]). Every check reads this one.
    pub fn denied_paths(&self) -> Vec<PathBuf> {
        let mut paths = self.denylist_paths.clone();
        paths.extend(crate::kept_secrets::folders());
        paths
    }

    /// True when a jail boundary is configured (at least one root).
    pub fn is_jailed(&self) -> bool {
        !self.host_roots.is_empty()
    }
}

impl Default for FsConfig {
    fn default() -> Self {
        Self {
            host_roots: Vec::new(),
            allow_unjailed: false,
            max_read_bytes: default_max_read_bytes(),
            max_write_bytes: default_max_write_bytes(),
            denylist_paths: Vec::new(),
            allow_special_bits: false,
            exec_confinement: ExecConfinement::Off,
            exec_writable: default_exec_writable(),
        }
    }
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            enabled: default_sandbox_enabled(),
        }
    }
}

impl Default for ShellConfig {
    fn default() -> Self {
        Self {
            max_timeout_ms: default_max_timeout_ms(),
            max_bg_timeout_ms: default_max_bg_timeout_ms(),
            default_timeout_ms: default_default_timeout_ms(),
            max_output_bytes: default_max_output_bytes(),
            working_dir: None,
            env: EnvConfig::default(),
            denylist_patterns: Vec::new(),
            max_concurrent_jobs: default_max_concurrent_jobs(),
            job_retention_secs: default_job_retention_secs(),
            fs: FsConfig::default(),
            sandbox: SandboxConfig::default(),
            code: crate::code::config::CoderConfig::default(),
            turns: TurnsConfig::default(),
            commit_messages: CommitMessagesConfig::default(),
            worktrees: WorktreesConfig::default(),
            repositories: RepositoriesConfig::default(),
            compiled_denylist: Vec::new(),
        }
    }
}

/// Optional wrapper-invocation chain (`sudo`, `doas`, `nohup`, `env`
/// — optionally with `KEY=VALUE` assignments, its idiomatic form — or
/// `timeout [duration]`, each optionally path-qualified) a command-shaped
/// denylist pattern tolerates before the real command name. mkfs/dd-to-device/
/// shutdown/reboot normally require root, so `sudo shutdown -h now` is
/// arguably the MOST likely accidental invocation — anchoring bare argv[0]
/// without this silently drops the exact case the tripwire exists to catch.
///
/// Still advisory-only, deliberately so (see the crate-level threat model:
/// the fs jail and sandbox backend are the actual security boundary, not
/// this list). Known gaps this tolerance does NOT close: a wrapper not named
/// here; flags interposed before the wrapped command (`sudo -u root
/// shutdown`); or the command spawned indirectly via `sh -c`. Closing those
/// would need per-argv-token wrapper-skipping instead of a joined-string
/// regex — a bigger design change than a tripwire warrants.
const DENYLIST_WRAPPER_PREFIX: &str = r"(?:(?:\S*/)?env(?:\s+\S+=\S*)*\s+|(?:\S*/)?(?:sudo|doas|nohup)\s+|(?:\S*/)?timeout(?:\s+\S+)?\s+)*";

/// Build a command-shaped denylist pattern: anchored to the start of the
/// joined argv line, tolerant of [`DENYLIST_WRAPPER_PREFIX`], tolerant of a
/// path-qualified command name, then `cmd_pattern` verbatim. Case-insensitive
/// (`(?i)`): the wrapper names and dangerous commands are conventionally
/// lowercase, but the tripwire should still fire on `SUDO shutdown` — this
/// pattern exists to catch mistakes, not to reward exact casing.
fn command_shaped_denylist_pattern(cmd_pattern: &str) -> String {
    format!("(?i)^{DENYLIST_WRAPPER_PREFIX}(\\S*/)?{cmd_pattern}")
}

impl ShellConfig {
    /// The bootable, zero-config default: seeded as `initial_value` on first
    /// registration and used as the runtime fallback when the stored value is
    /// null, so the worker boots with no config file at all (database-style
    /// zero-config). Unjailed by design (`allow_unjailed: true`, empty
    /// `host_roots`): `shell::fs::*`, `coder::*`, and the per-call `cwd` on
    /// `shell::exec` all operate against the real filesystem, confined only
    /// by `denylist_paths` + `code.non_accessible_globs` — one deny-only
    /// policy across both surfaces. `coder::*` keeps its fallback roots
    /// (engine workspace cwd + `/tmp`, see `code::path::default_roots`) as
    /// relative-path anchors only. `Default::default()` is ALSO unjailed (empty
    /// `host_roots`) but leaves `allow_unjailed: false`, so an operator config
    /// that merely omits the `fs` section — never explicitly opting in —
    /// still fails closed; only this seed opts in explicitly. This seed is
    /// the shipped permissive dev default: env forwarded, open exec with a
    /// catastrophic-only denylist. It is kept in sync with `config.yaml` by a
    /// unit test.
    pub fn seed_default() -> Self {
        Self {
            max_timeout_ms: 120_000,
            // 30s (not the 10s code default): the dev seed raises max_timeout_ms
            // to 120s so real builds survive — a 10s default for callers that
            // omit timeout_ms would undercut that on the first `cargo build`.
            default_timeout_ms: 30_000,
            env: EnvConfig {
                inherit: true,
                ..EnvConfig::default()
            },
            // Command-SHAPED patterns (mkfs/shutdown/reboot/dd) are anchored to
            // argv[0] (tolerating a sudo/doas/nohup/env/timeout wrapper — see
            // DENYLIST_WRAPPER_PREFIX) — they fire when the tool IS the
            // command, not when the word appears in an argument, so
            // `grep -rn shutdown src/` or `rg "dd if=" docs/` are not
            // rejected. Argument-shaped patterns (rm -rf /, the fork bomb,
            // /etc/shadow) stay full-line: their dangerous form lives in the
            // arguments.
            denylist_patterns: vec![
                r"rm\s+-rf\s+/".into(),
                r":\(\)\s*\{\s*:\|".into(),
                command_shaped_denylist_pattern("mkfs"),
                command_shaped_denylist_pattern(r"dd\s+if="),
                command_shaped_denylist_pattern(r"shutdown\b"),
                command_shaped_denylist_pattern(r"reboot\b"),
                "/etc/shadow".into(),
            ],
            fs: FsConfig {
                allow_unjailed: true,
                max_read_bytes: 16_777_216,
                max_write_bytes: 16_777_216,
                denylist_paths: vec![PathBuf::from("/etc/passwd"), PathBuf::from("/etc/shadow")],
                ..FsConfig::default()
            },
            // D4: secrets are protected out of the box, so a zero-config boot
            // matches the shipped config.yaml's `code.non_accessible_globs`.
            // Both surfaces (coder::* C211, shell::fs::* S215) honor these.
            code: crate::code::config::CoderConfig {
                non_accessible_globs: vec![
                    "**/.env".into(),
                    "**/.env.*".into(),
                    "**/*.pem".into(),
                    "**/*.key".into(),
                    "**/secrets/**".into(),
                ],
                ..Default::default()
            },
            ..Self::default()
        }
    }

    /// Assemble the `CoderConfig` the code `PathResolver` is built from: the
    /// glob/budget settings from the `code` block, with ROOTS taken from
    /// `fs.host_roots` (the unified jail) — `code.base_paths` is runtime
    /// plumbing filled here, never read from config. This is what keeps the
    /// merge's promise that the operator sets the root once. The unjailed
    /// opt-in and `fs.denylist_paths` ride along the same way, so the coder
    /// resolver applies the SAME deny-only policy as `shell::fs::*` when the
    /// operator runs unjailed.
    pub fn code_resolver_config(&self) -> crate::code::config::CoderConfig {
        let mut c = self.code.clone();
        c.base_paths = self.fs.roots();
        c.unjailed = self.fs.allow_unjailed && self.fs.host_roots.is_empty();
        c.denylist_paths = self.fs.denied_paths();
        c
    }
}

/// Outcome of loading the optional `--config` seed file at boot.
#[derive(Debug)]
pub enum SeedFile {
    /// No file at the path — the zero-config path (stored value if present,
    /// else the built-in seed default).
    Missing,
    /// The file exists and parses as a YAML mapping, but shares no top-level
    /// key with the shell schema and carries no removed/renamed shell key: it
    /// is some other tool's config (in managed installs, the engine's project
    /// roster), not a shell seed. Treated exactly like [`SeedFile::Missing`];
    /// `keys` is what was found, for the boot log.
    Foreign { keys: Vec<String> },
    /// A shell seed: at least one recognized top-level key. Parsed and
    /// migration-checked (jail validation still runs in `build_runtime`).
    /// Boxed: `ShellConfig` dwarfs the other variants.
    Seed(Box<ShellConfig>),
}

impl ShellConfig {
    pub fn compile_denylist(&mut self) -> Result<()> {
        self.compiled_denylist = self
            .denylist_patterns
            .iter()
            .map(|p| Regex::new(p).with_context(|| format!("bad denylist pattern: {}", p)))
            .collect::<Result<Vec<_>>>()?;
        Ok(())
    }

    /// Refuse to start with the host backend exposing the entire filesystem
    /// behind only the (advisory) denylist — the operator must either pin
    /// `fs.host_roots` or explicitly opt in via `fs.allow_unjailed: true`.
    pub fn validate_fs_jail(&self) -> Result<()> {
        if !self.fs.is_jailed() && !self.fs.allow_unjailed {
            anyhow::bail!(
                "fs.host_roots is empty and fs.allow_unjailed is false — refusing \
                 to start unjailed. Set fs.host_roots to the directories you intend to expose, or \
                 set fs.allow_unjailed: true to accept that the entire host filesystem is \
                 reachable through shell::fs::* (subject only to the advisory denylist)."
            );
        }
        Ok(())
    }

    pub fn is_command_allowed(&self, argv: &[String]) -> Result<(), String> {
        if argv.is_empty() {
            return Err("empty command".to_string());
        }
        let joined = argv.join(" ");
        for re in &self.compiled_denylist {
            if re.is_match(&joined) {
                return Err(format!(
                    "command matches denylist pattern '{}' — an advisory tripwire for \
                     catastrophic mistakes, not a security boundary; rephrase the command \
                     to avoid the pattern",
                    re.as_str()
                ));
            }
        }
        Ok(())
    }

    pub fn resolve_timeout(&self, requested: Option<u64>) -> u64 {
        let t = requested.unwrap_or(self.default_timeout_ms);
        t.min(self.max_timeout_ms)
    }

    /// Parse a YAML seed (no denylist compile, no jail validation — those run
    /// in `configuration::build_runtime`).
    ///
    /// The removed-key check runs over a `serde_json::Value` bridged from the
    /// parsed YAML (`serde_yaml_ng::Value` implements `Serialize`, so
    /// `serde_json::to_value` round-trips it) so `from_yaml`/`from_json` share
    /// ONE traversal (`check_removed_keys`) instead of duplicating the
    /// top-level/`fs`/`env` walk per funnel. The config itself still
    /// deserializes from the ORIGINAL TEXT, not the bridged Value:
    /// `serde_yaml_ng::from_value` self-tags plain scalars (an unquoted `false`
    /// in `denylist_patterns` becomes `Bool` and can no longer deserialize into
    /// `String`), while `from_str` drives parsing by the target type.
    /// Double-parsing a config-sized string is free.
    pub fn from_yaml(yaml: &str) -> Result<Self, String> {
        let raw: serde_yaml_ng::Value =
            serde_yaml_ng::from_str(yaml).map_err(|e| format!("yaml parse: {e}"))?;
        let bridged = serde_json::to_value(&raw).map_err(|e| format!("yaml->json bridge: {e}"))?;
        check_removed_keys(&bridged)?;
        serde_yaml_ng::from_str(yaml).map_err(|e| format!("yaml parse: {e}"))
    }

    /// Load and classify the optional `--config` seed file. Boot uses this
    /// instead of a plain parse so a config file that belongs to some
    /// OTHER tool is not misread as a shell policy: managed installs run the
    /// worker with cwd = the engine's project directory, where the default
    /// `./config.yaml` is the engine's own worker roster (`workers: [...]`).
    /// Serde tolerates unknown top-level fields, so that roster used to parse
    /// as an all-defaults ShellConfig, fail the fail-closed jail validation,
    /// and leave the worker in a permanent boot loop with no functions
    /// registered (MOT-4252).
    pub fn load_seed_file(path: &str) -> Result<SeedFile, String> {
        let raw = match std::fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(SeedFile::Missing),
            Err(e) => return Err(format!("read {path}: {e}")),
        };
        Self::seed_from_yaml(&raw)
    }

    /// Classification core of [`Self::load_seed_file`], split from the file
    /// read so it is testable on plain strings.
    fn seed_from_yaml(yaml: &str) -> Result<SeedFile, String> {
        let parsed: serde_yaml_ng::Value =
            serde_yaml_ng::from_str(yaml).map_err(|e| format!("yaml parse: {e}"))?;
        let bridged =
            serde_json::to_value(&parsed).map_err(|e| format!("yaml->json bridge: {e}"))?;
        // Removed-key hints BEFORE the foreign check: an un-migrated shell
        // config whose keys have all since been renamed must keep failing
        // loudly with the migration hint — never be classified as foreign and
        // silently replaced by the permissive built-in default.
        check_removed_keys(&bridged)?;
        if let Some(obj) = bridged.as_object() {
            let known = Self::schema_property_names();
            if !obj.keys().any(|k| known.contains(k)) {
                return Ok(SeedFile::Foreign {
                    keys: obj.keys().cloned().collect(),
                });
            }
        }
        Self::from_yaml(yaml).map(|cfg| SeedFile::Seed(Box::new(cfg)))
    }

    /// Top-level field names of the registered schema — the recognizer for
    /// "is this file a shell config at all". Derived from the JSON Schema so
    /// a new config field automatically counts.
    fn schema_property_names() -> std::collections::BTreeSet<String> {
        Self::json_schema()["properties"]
            .as_object()
            .map(|props| props.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// Deserialize the live value fetched from the configuration worker.
    pub fn from_json(value: &serde_json::Value) -> Result<Self, String> {
        check_removed_keys(value)?;
        serde_json::from_value(value.clone()).map_err(|e| format!("json parse: {e}"))
    }

    /// Serialize for `initial_value` when registering with the configuration worker.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("ShellConfig serializes")
    }

    /// JSON Schema registered with the configuration worker so operators get
    /// a typed editing surface.
    pub fn json_schema() -> serde_json::Value {
        let root =
            schemars::r#gen::SchemaGenerator::default().into_root_schema_for::<ShellConfig>();
        serde_json::to_value(root).expect("ShellConfig JSON Schema serializes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg_with_deny(deny: Vec<&str>) -> ShellConfig {
        let mut c = ShellConfig {
            denylist_patterns: deny.into_iter().map(String::from).collect(),
            ..Default::default()
        };
        c.compile_denylist().unwrap();
        c
    }

    #[test]
    fn test_defaults() {
        let c = ShellConfig::default();
        assert_eq!(c.max_timeout_ms, 30_000);
        assert_eq!(c.default_timeout_ms, 10_000);
        assert!(!c.env.inherit);
        assert_eq!(c.env.allow, default_env_allow());
        assert_eq!(c.max_concurrent_jobs, 16);
    }

    #[test]
    fn test_denylist_blocks() {
        let c = cfg_with_deny(vec![r"rm\s+-rf\s+/"]);
        let err = c
            .is_command_allowed(&["rm".into(), "-rf".into(), "/".into()])
            .expect_err("must reject");
        assert!(err.contains("denylist"));
    }

    #[test]
    fn test_empty_argv_rejected() {
        let c = ShellConfig::default();
        assert!(c.is_command_allowed(&[]).is_err());
    }

    /// With no allowlist there is no policy for a command path to bypass:
    /// running a file inside the jail grants nothing `sh -c` doesn't already
    /// grant, and the old guard blocked the legitimate case of executing your
    /// own build output. Paths — inside the jail, outside it, and bare names —
    /// all pass policy; a nonexistent path fails at spawn, not here.
    #[test]
    fn command_paths_are_permitted() {
        let root = std::env::temp_dir().join(format!("shell-cfg-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("mytool"), "#!/bin/sh\necho built\n").unwrap();

        let mut c = ShellConfig::default();
        c.fs.host_roots = vec![root.clone()];
        c.compile_denylist().unwrap();

        let in_jail = root.join("mytool").to_string_lossy().to_string();
        assert!(
            c.is_command_allowed(&[in_jail]).is_ok(),
            "own build output runs"
        );
        assert!(c.is_command_allowed(&["/bin/ls".into()]).is_ok());
        assert!(c.is_command_allowed(&["ls".into()]).is_ok());

        // Unjailed mode too — the blanket path rejection is gone with the guard.
        let mut u = ShellConfig::default();
        u.fs.allow_unjailed = true;
        u.compile_denylist().unwrap();
        assert!(u.is_command_allowed(&["/bin/ls".into()]).is_ok());

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn test_denylist_blocks_dangerous_form_but_not_benign() {
        let c = cfg_with_deny(vec![r"--checkpoint-action"]);
        assert!(
            c.is_command_allowed(&["tar".into(), "-czf".into(), "out.tgz".into()])
                .is_ok()
        );
        let err = c
            .is_command_allowed(&[
                "tar".into(),
                "--checkpoint-action=exec=sh".into(),
                "x".into(),
            ])
            .expect_err("dangerous form must trip the denylist");
        assert!(err.contains("denylist"), "got: {err}");
    }

    /// Exec confinement is opt-in: omitting it keeps today's unconfined exec,
    /// and `exec_writable` falls back to the documented cache/toolchain list.
    #[test]
    fn exec_confinement_defaults_off_and_parses_landlock() {
        let c: FsConfig = serde_yaml_ng::from_str("{}").unwrap();
        assert_eq!(c.exec_confinement, ExecConfinement::Off);
        assert_eq!(
            c.exec_writable,
            [
                "/tmp",
                "/dev",
                "~/.cache",
                "~/.cargo",
                "~/.local/share/pnpm",
                "~/.gnupg"
            ]
        );
        let c: FsConfig =
            serde_yaml_ng::from_str("{exec_confinement: landlock, exec_writable: [/x]}").unwrap();
        assert_eq!(c.exec_confinement, ExecConfinement::Landlock);
        assert_eq!(c.exec_writable, ["/x"]);
        assert!(serde_yaml_ng::from_str::<FsConfig>("{exec_confinement: seccomp}").is_err());
    }

    /// Loads the shipped `config.yaml` and pins the permissive standard:
    /// arbitrary commands are allowed (cargo/git/bash/…) because there is no
    /// allow policy shell-side, while the catastrophic-only denylist still
    /// trips on host-wrecking patterns. Parses the YAML directly (skipping the
    /// fs-jail check, which is unrelated to the exec policy under test).
    #[test]
    fn shipped_config_is_open_exec_with_catastrophic_denylist() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/config.yaml");
        let content = std::fs::read_to_string(path).expect("read config.yaml");
        let mut c: ShellConfig = serde_yaml_ng::from_str(&content).expect("config.yaml parses");
        c.compile_denylist().expect("denylist compiles");
        // Open exec: every command a coding agent needs is permitted.
        for cmd in ["cargo", "git", "bash", "make", "node", "python3"] {
            assert!(
                c.is_command_allowed(&[cmd.into()]).is_ok(),
                "no allow policy exists to block {cmd}"
            );
        }
        // The previously-blocked exec-escape (`env <cmd>`) is now permitted —
        // there is no allow policy to reject it, only the denylist can.
        assert!(c.is_command_allowed(&["env".into(), "nmap".into()]).is_ok());
        // The catastrophic denylist is still a live tripwire.
        let err = c
            .is_command_allowed(&["rm".into(), "-rf".into(), "/".into()])
            .expect_err("rm -rf / must still trip the denylist");
        assert!(err.contains("denylist"), "got: {err}");

        // Command-shaped patterns are anchored to argv[0]: they fire when the
        // tool IS the command (bare or path-qualified)...
        for argv in [
            vec!["shutdown".to_string(), "-h".into(), "now".into()],
            vec!["/sbin/shutdown".to_string(), "-r".into()],
            vec!["reboot".to_string()],
            vec!["mkfs.ext4".to_string(), "/dev/sda1".into()],
            vec![
                "dd".to_string(),
                "if=/dev/zero".into(),
                "of=/dev/sda".into(),
            ],
        ] {
            assert!(
                c.is_command_allowed(&argv).is_err(),
                "{argv:?} must trip the anchored denylist"
            );
        }
        // ...and a bounded set of wrapper prefixes are tolerated too: mkfs/
        // dd-to-device/shutdown/reboot normally require root, so `sudo
        // shutdown -h now` is arguably the MOST likely accidental invocation
        // — anchoring bare argv[0] alone would silently drop exactly this
        // case (a real regression caught in review).
        for argv in [
            vec![
                "sudo".to_string(),
                "shutdown".into(),
                "-h".into(),
                "now".into(),
            ],
            vec!["/usr/bin/sudo".to_string(), "reboot".into()],
            vec!["doas".to_string(), "reboot".into()],
            vec!["nohup".to_string(), "shutdown".into(), "-r".into()],
            vec![
                "sudo".to_string(),
                "dd".to_string(),
                "if=/dev/zero".into(),
                "of=/dev/sda".into(),
            ],
            vec![
                "timeout".to_string(),
                "10".into(),
                "shutdown".into(),
                "now".into(),
            ],
            // env's idiomatic form: KEY=VALUE assignments before the command
            // — a bare `env cmd` check alone would miss the common case.
            vec![
                "env".to_string(),
                "FOO=bar".into(),
                "shutdown".into(),
                "-h".into(),
                "now".into(),
            ],
            vec![
                "env".to_string(),
                "A=1".into(),
                "B=2".into(),
                "reboot".into(),
            ],
            // Case-insensitive: the tripwire exists to catch mistakes, not
            // to reward exact casing.
            vec![
                "SUDO".to_string(),
                "shutdown".into(),
                "-h".into(),
                "now".into(),
            ],
            vec!["Sudo".to_string(), "Shutdown".into()],
        ] {
            assert!(
                c.is_command_allowed(&argv).is_err(),
                "{argv:?} (wrapped) must trip the anchored denylist"
            );
        }
        // ...but NOT when the word merely appears in an argument — a coding
        // agent grepping a codebase for "shutdown" is not a mistake.
        for argv in [
            vec![
                "grep".to_string(),
                "-rn".into(),
                "shutdown".into(),
                "src/".into(),
            ],
            vec!["cargo".to_string(), "test".into(), "reboot".into()],
            vec!["rg".to_string(), "dd if=".into(), "docs/".into()],
            vec![
                "git".to_string(),
                "log".into(),
                "--grep".into(),
                "mkfs".into(),
            ],
        ] {
            assert!(
                c.is_command_allowed(&argv).is_ok(),
                "{argv:?} must NOT trip the denylist (argument, not command)"
            );
        }
    }

    /// `seed_default()` is the in-code twin of the shipped `config.yaml` — the
    /// file the registry publishes and that `cargo run` loads. If they drift, a
    /// zero-config boot and a `config.yaml` boot would diverge silently.
    /// Routed through `from_yaml` so the shipped seed also passes the
    /// removed-key check production uses.
    #[test]
    fn seed_default_matches_shipped_config_yaml() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/config.yaml");
        let content = std::fs::read_to_string(path).expect("read config.yaml");
        let from_file = ShellConfig::from_yaml(&content).expect("config.yaml parses");
        assert_eq!(
            from_file.to_json(),
            ShellConfig::seed_default().to_json(),
            "config.yaml and ShellConfig::seed_default() must stay in sync"
        );
        // The registry publishes this file through PyYAML (YAML 1.1), which
        // reads a bare `off` as `false`, and the enum rejects a boolean.
        assert!(
            content.contains("exec_confinement: \"off\""),
            "quote exec_confinement's `off` in config.yaml"
        );
    }

    /// A 0.6.x seed carrying the removed top-level `inherit_env` must be
    /// rejected with a hint naming the new key — serde would otherwise ignore
    /// it and silently boot with env forwarding OFF.
    #[test]
    fn from_yaml_rejects_removed_inherit_env_with_hint() {
        let err = ShellConfig::from_yaml("inherit_env: true\n").expect_err("removed key rejects");
        assert!(err.contains("removed in 0.7.0"), "{err}");
        assert!(err.contains("`inherit_env` -> `env.inherit`"), "{err}");
    }

    /// Same for `allowed_env` through the live-value (JSON) funnel, which is
    /// what an un-migrated stored configuration hits at boot and hot-reload.
    #[test]
    fn from_json_rejects_removed_allowed_env_with_hint() {
        let v = serde_json::json!({"allowed_env": ["PATH"], "fs": {"allow_unjailed": true}});
        let err = ShellConfig::from_json(&v).expect_err("removed key rejects");
        assert!(err.contains("`allowed_env` -> `env.allow`"), "{err}");
        assert!(err.contains("configuration::set"), "{err}");
    }

    /// Both removed keys present → both mappings named, so an operator fixes
    /// the config in one pass instead of playing whack-a-mole.
    #[test]
    fn removed_keys_error_names_both_mappings() {
        let err = ShellConfig::from_yaml("inherit_env: true\nallowed_env: [PATH]\n")
            .expect_err("removed keys reject");
        assert!(err.contains("`inherit_env` -> `env.inherit`"), "{err}");
        assert!(err.contains("`allowed_env` -> `env.allow`"), "{err}");
    }

    /// Round-trip realism: exactly what a live 0.6.x STORED value looks like —
    /// the old seed serialized with top-level `inherit_env`/`allowed_env` and
    /// no `env` block — must fail closed through `from_json`.
    #[test]
    fn stored_060_shape_fails_closed_with_hint() {
        // Realistic: a real 0.6.x stored value that went through the
        // coder->shell fold also carries `migrated_from_coder: true` — the
        // hard-migration check must reject this shape wholesale, not just
        // the env keys.
        let mut v = ShellConfig::seed_default().to_json();
        let obj = v.as_object_mut().unwrap();
        obj.remove("env");
        obj.insert("inherit_env".into(), serde_json::Value::Bool(true));
        obj.insert("allowed_env".into(), serde_json::json!(["PATH", "HOME"]));
        obj.insert("migrated_from_coder".into(), serde_json::Value::Bool(true));
        let err = ShellConfig::from_json(&v).expect_err("0.6.x shape fails closed");
        assert!(err.contains("removed in 0.7.0"), "{err}");
        assert!(err.contains("`inherit_env` -> `env.inherit`"), "{err}");
        assert!(
            err.contains("`migrated_from_coder` (removed in 0.7.0, no replacement)"),
            "{err}"
        );
    }

    /// Hard migration: `migrated_from_coder` is pure internal bookkeeping an
    /// operator never set, but a hard migration has NO exception for
    /// "harmless" removed keys — every 0.6.x artifact is rejected, not just
    /// the operator-facing ones.
    #[test]
    fn from_json_rejects_migrated_from_coder_marker() {
        let v = serde_json::json!({
            "migrated_from_coder": true,
            "fs": {"allow_unjailed": true},
        });
        let err = ShellConfig::from_json(&v).expect_err("removed marker rejects");
        assert!(err.contains("removed in 0.7.0"), "{err}");
        assert!(
            err.contains("`migrated_from_coder` (removed in 0.7.0, no replacement)"),
            "{err}"
        );
        assert!(err.contains("configuration::set"), "{err}");
    }

    /// Hard migration: `code.base_path`/`code.base_paths` were already
    /// inert before removal (the resolver always used `fs.host_roots`), but
    /// "never had an effect" is not an exception — a stored value still
    /// carrying either is rejected, not silently tolerated.
    #[test]
    fn from_json_rejects_removed_code_base_path_keys() {
        let v = serde_json::json!({
            "code": {"base_path": "/tmp", "base_paths": ["/tmp/a"]},
            "fs": {"allow_unjailed": true},
        });
        let err = ShellConfig::from_json(&v).expect_err("removed code keys reject");
        assert!(err.contains("removed in 0.7.0"), "{err}");
        assert!(
            err.contains("`code.base_path` (removed in 0.7.0, no replacement)"),
            "{err}"
        );
        assert!(
            err.contains("`code.base_paths` (removed in 0.7.0, no replacement)"),
            "{err}"
        );
        assert!(err.contains("configuration::set"), "{err}");
    }

    /// Regression: the removed-key pre-parse must NOT change how scalars
    /// deserialize. An unquoted `false` in a string list self-tags as Bool
    /// through `serde_yaml_ng::from_value`, so `from_yaml` must re-deserialize
    /// from the text, where the target type drives parsing.
    #[test]
    fn from_yaml_keeps_unquoted_boolean_like_strings() {
        let c = ShellConfig::from_yaml("denylist_patterns: [echo, false, \"true\"]\n")
            .expect("boolean-looking list entries parse as strings");
        assert_eq!(c.denylist_patterns, vec!["echo", "false", "true"]);
    }

    /// The nested block parses, and every omitted field takes the EnvConfig
    /// default (inherit false, standard allow list).
    #[test]
    fn env_block_parses_and_defaults() {
        let c = ShellConfig::from_yaml("env:\n  inherit: true\n").expect("nested env parses");
        assert!(c.env.inherit);
        assert_eq!(c.env.allow, default_env_allow());

        let d = ShellConfig::from_yaml("{}").expect("empty config parses");
        assert!(!d.env.inherit);
        assert_eq!(d.env.allow, default_env_allow());
    }

    /// Every operator-visible config field must carry a schema description —
    /// the console configuration UI renders them, and a bare field name is
    /// exactly the DX gap this schema exists to close. Also pins that the
    /// nested `EnvConfig` definition documents the dual role of `allow`.
    #[test]
    fn json_schema_every_field_has_description() {
        let schema = ShellConfig::json_schema();
        let props = schema["properties"]
            .as_object()
            .expect("top-level properties");
        assert!(!props.is_empty());
        for (name, prop) in props {
            assert!(
                prop.get("description")
                    .and_then(|d| d.as_str())
                    .is_some_and(|s| !s.is_empty()),
                "config field `{name}` has no schema description (console UI shows it bare)"
            );
        }
        // Same rule for every nested definition (EnvConfig, FsConfig,
        // SandboxConfig, CoderConfig, and anything added later): the console
        // renders their fields too.
        let defs = schema["definitions"]
            .as_object()
            .expect("nested definitions");
        for (def_name, def) in defs {
            let Some(props) = def["properties"].as_object() else {
                continue; // non-object definitions (enums etc.) have no fields
            };
            for (name, prop) in props {
                assert!(
                    prop.get("description")
                        .and_then(|d| d.as_str())
                        .is_some_and(|s| !s.is_empty()),
                    "{def_name}.{name} has no schema description (console UI shows it bare)"
                );
            }
        }
        let allow_desc = schema["definitions"]["EnvConfig"]["properties"]["allow"]["description"]
            .as_str()
            .expect("env.allow described");
        assert!(
            allow_desc.contains("Forwarding"),
            "env.allow description must explain its (now sole) forwarding role: {allow_desc}"
        );
        assert!(
            !allow_desc.contains("Per-call"),
            "env.allow no longer gates the per-call env override (deny-only); \
             the description must not claim it does: {allow_desc}"
        );
    }

    #[test]
    fn test_resolve_timeout_caps_at_max() {
        let c = ShellConfig::default();
        assert_eq!(c.resolve_timeout(Some(60_000)), 30_000);
        assert_eq!(c.resolve_timeout(Some(5_000)), 5_000);
        assert_eq!(c.resolve_timeout(None), 10_000);
    }

    #[test]
    fn defaults_include_fs_and_sandbox_sections() {
        let c = ShellConfig::default();
        assert_eq!(c.fs.max_read_bytes, 0);
        assert_eq!(c.fs.max_write_bytes, 0);
        assert!(c.sandbox.enabled);
        assert!(c.fs.host_roots.is_empty());
    }

    #[test]
    fn yaml_with_fs_section_parses() {
        let yaml = r#"
fs:
  host_roots: [/tmp/shell]
  max_read_bytes: 1024
  denylist_paths:
    - /etc
sandbox:
  enabled: false
"#;
        let c: ShellConfig = serde_yaml_ng::from_str(yaml).unwrap();
        assert_eq!(
            c.fs.host_roots,
            vec![std::path::PathBuf::from("/tmp/shell")]
        );
        assert_eq!(c.fs.max_read_bytes, 1024);
        assert!(!c.sandbox.enabled);
        assert_eq!(c.fs.denylist_paths.len(), 1);
    }

    #[test]
    fn missing_fs_section_uses_defaults() {
        let yaml = "max_timeout_ms: 30000\n";
        let c: ShellConfig = serde_yaml_ng::from_str(yaml).unwrap();
        assert_eq!(c.fs.max_read_bytes, 0);
        assert_eq!(c.fs.max_write_bytes, 0);
        assert!(c.sandbox.enabled);
    }

    #[test]
    fn validate_fs_jail_rejects_default_unjailed_config() {
        let c = ShellConfig::default();
        let err = c.validate_fs_jail().expect_err("must reject default");
        let msg = format!("{err}");
        assert!(msg.contains("host_roots"));
        assert!(msg.contains("allow_unjailed"));
    }

    #[test]
    fn validate_fs_jail_accepts_explicit_opt_in() {
        let mut c = ShellConfig::default();
        c.fs.allow_unjailed = true;
        c.validate_fs_jail().expect("explicit opt-in is valid");
    }

    #[test]
    fn validate_fs_jail_accepts_single_host_root() {
        let mut c = ShellConfig::default();
        c.fs.host_roots = vec![std::path::PathBuf::from("/tmp/something")];
        c.validate_fs_jail()
            .expect("a one-entry host_roots is valid");
    }

    #[test]
    fn validate_fs_jail_accepts_host_roots_list() {
        let mut c = ShellConfig::default();
        c.fs.host_roots = vec!["/tmp/a".into(), "/tmp/b".into()];
        c.validate_fs_jail().expect("host_roots list is valid");
    }

    #[test]
    fn roots_returns_host_roots_and_empty_means_unjailed() {
        let mut c = FsConfig::default();
        assert!(c.roots().is_empty(), "unset = unjailed");
        assert!(!c.is_jailed());
        c.host_roots = vec!["/tmp/a".into(), "/tmp/b".into()];
        assert_eq!(
            c.roots(),
            vec![
                std::path::PathBuf::from("/tmp/a"),
                std::path::PathBuf::from("/tmp/b")
            ]
        );
        assert!(c.is_jailed());
    }

    #[test]
    fn json_schema_has_top_level_keys() {
        let schema = ShellConfig::json_schema();
        let obj = schema.as_object().expect("schema is an object");
        assert!(obj.contains_key("properties"));
        let props = obj["properties"].as_object().expect("properties object");
        // `allowlist` was removed in 0.8.0 and must NOT reappear in the schema.
        assert!(!props.contains_key("allowlist"));
        assert!(props.contains_key("fs"));
        // compiled_denylist must NOT leak into the published schema.
        assert!(!props.contains_key("compiled_denylist"));
    }

    /// The resolver-roots wiring hop: `code_resolver_config` must copy
    /// `fs.roots()` into `code.base_paths` while preserving the rest of the
    /// `code` block. Since 0.7.0 `code.base_paths` is serde-skipped, this
    /// copy is the ONLY source of coder roots — a regression dropping it
    /// would hand `PathResolver` an empty root set, which falls back to the
    /// default `["./", "/tmp"]` jail: coder::* silently jailed WIDER than
    /// the operator's fs jail. (Same wiring class as the D4 glob test in
    /// tests/code_unified_protection.rs.)
    #[test]
    fn code_resolver_config_fills_roots_from_fs_jail() {
        let mut c = ShellConfig::default();
        c.fs.host_roots = vec!["/tmp/a".into(), "/tmp/b".into()];
        c.code.non_accessible_globs = vec!["**/.env".into()];
        let resolved = c.code_resolver_config();
        assert_eq!(
            resolved.base_paths,
            c.fs.roots(),
            "coder roots must come from the unified fs jail"
        );
        assert_eq!(
            resolved.non_accessible_globs,
            vec!["**/.env".to_string()],
            "the rest of the code block is preserved"
        );
        assert!(
            !resolved.unjailed,
            "explicit host_roots must never mark the resolver unjailed"
        );
    }

    /// The unjailed opt-in and `fs.denylist_paths` ride the same wiring hop
    /// as the roots: unjailed only when `allow_unjailed` AND empty
    /// `host_roots`; the denied paths are the same in every mode.
    #[test]
    fn code_resolver_config_threads_unjailed_and_denylist() {
        let seed = ShellConfig::seed_default();
        let resolved = seed.code_resolver_config();
        assert!(resolved.unjailed, "seed (allow_unjailed + empty roots)");
        assert_eq!(resolved.denylist_paths, seed.fs.denied_paths());

        let mut pinned = ShellConfig::seed_default();
        pinned.fs.host_roots = vec!["/tmp".into()];
        assert!(
            !pinned.code_resolver_config().unjailed,
            "pinned roots override the allow_unjailed opt-in"
        );

        let no_opt_in = ShellConfig::default();
        assert!(
            !no_opt_in.code_resolver_config().unjailed,
            "empty roots WITHOUT the opt-in stay jailed"
        );
    }

    #[test]
    fn to_json_from_json_round_trips() {
        let mut c = ShellConfig::default();
        c.fs.host_roots = vec![std::path::PathBuf::from("/tmp/shell")];
        c.denylist_patterns = vec![r"rm\s+-rf\s+/".into()];
        let v = c.to_json();
        let back = ShellConfig::from_json(&v).expect("from_json round-trips");
        assert_eq!(back.denylist_patterns, c.denylist_patterns);
        assert_eq!(back.fs.host_roots, c.fs.host_roots);
    }

    #[test]
    fn commit_messages_defaults_to_low_thinking_and_no_model() {
        let c = ShellConfig::default().commit_messages;
        assert_eq!(c.model, None);
        assert_eq!(c.thinking, CommitThinking::Low);
        assert_eq!(c.instructions, "");
        assert_eq!(ShellConfig::seed_default().commit_messages, c);
    }

    /// A stored value written before `commit_messages` existed must keep
    /// parsing, and a partial block fills the rest from the defaults.
    #[test]
    fn commit_messages_is_optional_everywhere() {
        let mut stored = ShellConfig::seed_default().to_json();
        stored.as_object_mut().unwrap().remove("commit_messages");
        let back = ShellConfig::from_json(&stored).expect("pre-commit_messages value parses");
        assert_eq!(back.commit_messages, CommitMessagesConfig::default());

        let c = ShellConfig::from_yaml("commit_messages:\n  model: anthropic::sonnet\n")
            .expect("partial block parses");
        assert_eq!(
            c.commit_messages.model.as_deref(),
            Some("anthropic::sonnet")
        );
        assert_eq!(c.commit_messages.thinking, CommitThinking::Low);
        assert_eq!(c.commit_messages.instructions, "");
    }

    #[test]
    fn commit_messages_round_trips_and_rejects_unknown_thinking() {
        let c = ShellConfig {
            commit_messages: CommitMessagesConfig {
                model: Some(" openai::gpt-5 ".into()),
                thinking: CommitThinking::Xhigh,
                instructions: "Use Conventional Commits".into(),
            },
            ..Default::default()
        };
        let back = ShellConfig::from_json(&c.to_json()).expect("round-trips");
        assert_eq!(back.commit_messages, c.commit_messages);
        assert_eq!(back.commit_messages.model_id(), Some("openai::gpt-5"));

        let err = ShellConfig::from_yaml("commit_messages:\n  thinking: extreme\n")
            .expect_err("unknown effort rejects");
        assert!(err.contains("extreme"), "{err}");
        let blank = CommitMessagesConfig {
            model: Some("   ".into()),
            ..Default::default()
        };
        assert_eq!(blank.model_id(), None);
    }

    /// The `thinking` values the router understands, and the schema the
    /// console renders as a dropdown.
    #[test]
    fn commit_thinking_schema_is_an_enum_matching_the_wire_values() {
        let all = [
            (CommitThinking::Default, "default", None),
            (CommitThinking::Minimal, "minimal", Some("minimal")),
            (CommitThinking::Low, "low", Some("low")),
            (CommitThinking::Medium, "medium", Some("medium")),
            (CommitThinking::High, "high", Some("high")),
            (CommitThinking::Xhigh, "xhigh", Some("xhigh")),
        ];
        let schema = ShellConfig::json_schema();
        let values: Vec<&str> = schema["definitions"]["CommitThinking"]["enum"]
            .as_array()
            .expect("CommitThinking publishes an enum")
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert_eq!(values, all.map(|(_, name, _)| name));
        for (variant, name, level) in all {
            assert_eq!(serde_json::to_value(variant).unwrap(), name);
            assert_eq!(variant.level(), level);
        }
        assert!(schema["properties"]["commit_messages"].is_object());
    }

    #[test]
    fn from_yaml_parses_seed() {
        let c = ShellConfig::from_yaml("fs:\n  host_roots: [/tmp/x]\n").expect("seed yaml parses");
        assert_eq!(c.fs.host_roots, vec![std::path::PathBuf::from("/tmp/x")]);
    }

    /// The engine's project roster (`workers: [...]`) — what the default
    /// `./config.yaml` resolves to in a managed install — must classify as
    /// foreign, not parse as an all-defaults (and unbootable) shell config.
    #[test]
    fn seed_from_yaml_classifies_engine_roster_as_foreign() {
        let out = ShellConfig::seed_from_yaml("workers:\n  - name: shell\n  - name: harness\n")
            .expect("roster classifies");
        match out {
            SeedFile::Foreign { keys } => assert_eq!(keys, vec!["workers".to_string()]),
            other => panic!("expected Foreign, got {other:?}"),
        }
    }

    /// One recognized top-level key is enough to be a shell seed — even
    /// alongside unknown keys, which serde tolerates.
    #[test]
    fn seed_from_yaml_accepts_shell_shaped_file() {
        let out = ShellConfig::seed_from_yaml("fs:\n  allow_unjailed: true\n")
            .expect("shell seed classifies");
        match out {
            SeedFile::Seed(cfg) => assert!(cfg.fs.allow_unjailed),
            other => panic!("expected Seed, got {other:?}"),
        }
    }

    /// An empty mapping expresses no policy — same as no file at all.
    #[test]
    fn seed_from_yaml_classifies_empty_mapping_as_foreign() {
        let out = ShellConfig::seed_from_yaml("{}\n").expect("empty mapping classifies");
        assert!(
            matches!(out, SeedFile::Foreign { ref keys } if keys.is_empty()),
            "got {out:?}"
        );
    }

    /// Removed/renamed shell keys win over the foreign check: an un-migrated
    /// config whose every key was since renamed must keep the loud migration
    /// error, never be silently replaced by the permissive default.
    #[test]
    fn seed_from_yaml_prefers_removed_key_hint_over_foreign() {
        let err =
            ShellConfig::seed_from_yaml("allowlist: [ls]\n").expect_err("removed key must error");
        assert!(err.contains("removed config keys"), "got: {err}");
    }

    /// Non-mapping YAML is neither a shell seed nor a recognizable foreign
    /// config — keep the fail-closed parse error.
    #[test]
    fn seed_from_yaml_rejects_non_mapping() {
        ShellConfig::seed_from_yaml("- just\n- a\n- list\n").expect_err("non-mapping must error");
    }

    #[test]
    fn load_seed_file_missing_path_is_missing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("does-not-exist.yaml");
        let out = ShellConfig::load_seed_file(path.to_str().unwrap()).expect("missing classifies");
        assert!(matches!(out, SeedFile::Missing), "got {out:?}");
    }

    /// A 0.6.x seed still carrying the removed single-root alias must be
    /// rejected with a hint naming the list form — serde would otherwise
    /// ignore it and parse a config with NO jail configured.
    #[test]
    fn from_yaml_rejects_removed_fs_host_root_with_hint() {
        let err =
            ShellConfig::from_yaml("fs:\n  host_root: /tmp\n").expect_err("removed key rejects");
        assert!(err.contains("removed in 0.7.0"), "{err}");
        assert!(err.contains("fs.host_roots"), "{err}");
    }

    /// Same through the live-value (JSON) funnel — what an un-migrated stored
    /// configuration hits at boot and hot-reload.
    #[test]
    fn from_json_rejects_removed_fs_host_root_with_hint() {
        let v = serde_json::json!({"fs": {"host_root": "/tmp"}});
        let err = ShellConfig::from_json(&v).expect_err("removed key rejects");
        assert!(err.contains("removed in 0.7.0"), "{err}");
        assert!(err.contains("fs.host_roots"), "{err}");
        assert!(err.contains("configuration::set"), "{err}");
    }

    /// `allowlist` was removed in 0.8.0 (deny-only shell — allow/ask policy
    /// lives in the approval-gate). A seed or stored value still carrying it,
    /// even the inert `allowlist: []` the old seed wrote, must fail closed
    /// with a migration hint, through BOTH funnels.
    #[test]
    fn from_yaml_rejects_removed_allowlist_with_hint() {
        let err = ShellConfig::from_yaml("allowlist: []\n").expect_err("removed key rejects");
        assert!(err.contains("`allowlist`"), "{err}");
        assert!(err.contains("removed in 0.8.0"), "{err}");
        assert!(err.contains("approval-gate"), "{err}");
    }

    #[test]
    fn from_json_rejects_removed_allowlist_with_hint() {
        let err = ShellConfig::from_json(&serde_json::json!({ "allowlist": ["ls"] }))
            .expect_err("removed key rejects via the stored-value funnel");
        assert!(err.contains("`allowlist`"), "{err}");
        assert!(err.contains("removed in 0.8.0"), "{err}");
    }

    /// Both a top-level removed env key AND the nested `fs.host_root` present
    /// at once must name BOTH in one error — the unified `check_removed_keys`
    /// walks the top-level, `fs`, and `env` objects together, not as two
    /// independent checks that could each report only their own hit.
    #[test]
    fn removed_keys_error_names_both_env_and_fs_hits() {
        let v = serde_json::json!({
            "inherit_env": true,
            "fs": {"host_root": "/tmp"},
        });
        let err = ShellConfig::from_json(&v).expect_err("removed keys reject");
        assert!(err.contains("`inherit_env` -> `env.inherit`"), "{err}");
        assert!(err.contains("fs.host_roots"), "{err}");
    }

    /// Half-migration: nesting the OLD field names under the NEW `env:`
    /// block (e.g. an operator who read "nest it under env:" too literally)
    /// must get the SAME friendly migration hint as every other removed-key
    /// case, not `EnvConfig`'s generic `deny_unknown_fields` serde error —
    /// found during pre-landing review as a DX regression the unified
    /// checker introduced.
    #[test]
    fn from_json_rejects_half_migrated_env_block_with_hint() {
        let v = serde_json::json!({
            "env": {"inherit_env": true},
            "fs": {"allow_unjailed": true},
        });
        let err = ShellConfig::from_json(&v).expect_err("half-migrated env block rejects");
        assert!(err.contains("removed in 0.7.0"), "{err}");
        assert!(err.contains("`env.inherit_env` -> `env.inherit`"), "{err}");
        assert!(err.contains("configuration::set"), "{err}");
    }
}
