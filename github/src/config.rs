//! Runtime config managed by the `configuration` worker. `config.yaml` is the
//! seed installed as `initial_value` on first registration; the live value from
//! the configuration worker is authoritative thereafter and hot-reloads.
//!
//! `engine_url` is intentionally NOT here — it is bootstrap (you need it to
//! reach the configuration worker), so it stays on the `--url` CLI flag.
//!
//! The GitHub token is best a `secret://NAME` reference, resolved through the
//! `secrets` worker and re-read when it changes (see [`crate::token`]). The seed's
//! `${GH_TOKEN}` is expanded by [`Config::load`] from this worker's
//! environment, and the expanded value is what the configuration entry holds.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Config {
    /// Persistent PR webhook monitoring. Disabled by default; activation requires restart.
    pub webhooks: crate::webhooks::WebhookConfig,
    /// Where the pictures and videos of pull requests are kept once read.
    pub media: MediaConfig,
    /// Path to the `gh` binary. Empty = resolve `gh` on PATH.
    pub gh_executable: String,
    /// GitHub token set as GH_TOKEN on every child gh process: a
    /// `secret://NAME` or `env://NAME` reference resolved through the secrets
    /// worker and re-read when it changes (this worker must be among its consumers), or
    /// the token itself. Empty = the child inherits the worker's environment
    /// (ambient `gh auth login` state or an already-exported GH_TOKEN).
    pub token: String,
    /// `token` is the one gh has for the host a call goes to, an enterprise
    /// host too. Never configured: see `reads::who::Account::alone`.
    #[serde(skip)]
    pub pinned: bool,
    /// Other hosts that a call may name, as in `ghe.example.com/owner/name`:
    /// each as gh takes it, with its port when it has one. Empty = a call
    /// names `owner/name` only, on the host gh itself uses (github.com, or
    /// `GH_HOST` of the worker's environment). gh sends its enterprise token
    /// (`GH_ENTERPRISE_TOKEN`) to every host listed here.
    pub allowed_hosts: Vec<String>,
    /// Where `github::pr::create` leaves the decision to a person. Only in
    /// force when the worker was started with `--repository-rules`.
    pub repository_rules: RepositoryRules,
    /// Timeout applied when a call does not pass `timeout_ms`, in ms.
    pub default_timeout_ms: u64,
    /// Upper clamp for any per-call `timeout_ms`, in ms.
    pub max_timeout_ms: u64,
    /// Per-stream (stdout/stderr) capture cap in bytes; output beyond it is
    /// dropped and flagged `stdout_truncated` / `stderr_truncated`.
    pub max_output_bytes: usize,
}

/// Repositories as `owner/name`, or `owner/*` for all of an owner's. While one
/// of the lists is missing, or an entry of `ask` is not known at GitHub, a person
/// is asked everywhere; while one of `refuse` is not, nothing is opened. An empty
/// list is `[]`, and no default sets one. Read anew for every pull request.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct RepositoryRules {
    /// Where a person is asked before a pull request is opened:
    /// `github::pr::create` refuses, `github::pr::create-any` opens it.
    pub ask: Option<Vec<String>>,
    /// Where none is opened at all, such as projects that take no work by AI.
    pub refuse: Option<Vec<String>>,
}

/// The disk cache of `github::pr::artifact-media`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct MediaConfig {
    /// A folder of its own: the worker keeps it readable by its user alone and
    /// deletes files in it.
    pub path: String,
    /// The most it holds, in MB (200 at most). The files read longest ago
    /// leave first.
    pub max_mb: u64,
}

impl Default for MediaConfig {
    fn default() -> Self {
        Self {
            path: "./data/github-media".into(),
            max_mb: crate::reads::media::KEPT_MB,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            webhooks: Default::default(),
            media: Default::default(),
            gh_executable: String::new(),
            token: String::new(),
            pinned: false,
            allowed_hosts: Vec::new(),
            repository_rules: RepositoryRules::default(),
            default_timeout_ms: 30_000,
            max_timeout_ms: 120_000,
            max_output_bytes: 1_048_576,
        }
    }
}

impl Config {
    /// Load the seed from a YAML file, expanding `${NAME}` against the process
    /// environment first (an unset var expands to empty). Missing file yields
    /// defaults; a parse error propagates so a typo fails the worker fast.
    pub fn load(path: &str) -> anyhow::Result<Config> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(serde_yaml_ng::from_str(&expand_env(&text))?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// Resolve the gh binary: the configured path, or `gh` on PATH.
    pub fn gh_bin(&self) -> String {
        if self.gh_executable.is_empty() {
            "gh".to_string()
        } else {
            self.gh_executable.clone()
        }
    }

    /// Per-call timeout: the requested value (or the default), clamped to
    /// `max_timeout_ms`.
    pub fn resolve_timeout(&self, requested: Option<u64>) -> u64 {
        requested
            .unwrap_or(self.default_timeout_ms)
            .min(self.max_timeout_ms)
    }

    pub fn json_schema() -> Value {
        let root = schemars::r#gen::SchemaGenerator::default().into_root_schema_for::<Config>();
        serde_json::to_value(root).expect("config schema serializes")
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("config serializes")
    }

    /// Parse a value fetched from the configuration worker (already env-expanded
    /// by the worker; this does not re-expand).
    pub fn from_json(value: &Value) -> anyhow::Result<Config> {
        let config: Self = serde_json::from_value(value.clone())?;
        config.webhooks.notifications.validate()?;
        if !crate::webhooks::valid_watch_days(config.webhooks.max_watch_days) {
            anyhow::bail!(
                "webhooks.max_watch_days must be 1..=30 (tunnel leases last at most 30 days)"
            );
        }
        if config.webhooks.orphan_grace_minutes > crate::webhooks::MAX_ORPHAN_GRACE_MINUTES {
            anyhow::bail!("webhooks.orphan_grace_minutes must be 0..=1440");
        }
        Ok(config)
    }
}

/// Expand `${NAME}` occurrences against the process environment. An unset
/// variable expands to empty (with a warning); a `${` without a closing `}`
/// is left verbatim.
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
