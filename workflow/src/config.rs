use std::num::NonZeroU32;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkerConfig {
    /// Default wait guard for a parked pending call before the sweep resolves
    /// it with an error. Milliseconds.
    #[serde(default = "default_pending_timeout_ms")]
    pub default_pending_timeout_ms: u64,

    /// Cron expression (6-field) for the pending-call expiry sweep. The one
    /// structural field: a change replaces the `cron::on-tick` observer live.
    #[serde(default = "default_sweep_expression")]
    pub sweep_expression: String,

    /// RPC timeout for `engine::*` and generic `iii.call` dispatch.
    /// Milliseconds.
    #[serde(default = "default_dispatch_timeout_ms")]
    pub dispatch_timeout_ms: u64,

    /// Maximum number of retry attempts per node before the sweep marks it
    /// failed. Hot-applies via config-cell swap (not structural).
    #[serde(default = "default_max_node_retries")]
    pub max_node_retries: u32,

    /// Append the workflow orchestration guidance to every agent system
    /// prompt except node sessions and the kit's workflow profile, via the
    /// harness `pre-generate` hook. On by default; turn it
    /// off to shrink prompts (the harness's `# Granted functions` catalog
    /// still advertises the `workflow::*` ids). Hot-applies — the worker
    /// binds or unbinds the hook on change.
    #[serde(default = "default_inject_guidance")]
    pub inject_guidance: bool,

    /// Live node sessions a run may hold at once when its `workflow::start`
    /// omits `max_concurrency`; start writes it into the run's definition, so
    /// a change reaches new runs only. At least 1. Unset means the available
    /// parallelism of the host running the worker minus 2, between 1 and 16.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_max_concurrency: Option<NonZeroU32>,

    /// Who may start a run with a node in another harness (`harness` on a node:
    /// Claude Code, Codex, …), whose agent works with your own permissions
    /// there. Empty: nobody. The name the engine gives the calling worker, `cron`
    /// for your schedules; a `*` at the end stands for any ending, `browser:*`
    /// for the browser. A worker says its name itself: it is no proof of who it
    /// is. A call marked as an agent's is refused whatever is listed.
    #[serde(default)]
    pub harness_callers: Vec<String>,
}

fn default_pending_timeout_ms() -> u64 {
    1_800_000
}
fn default_sweep_expression() -> String {
    "0 * * * * *".to_string()
}
fn default_dispatch_timeout_ms() -> u64 {
    30_000
}
fn default_max_node_retries() -> u32 {
    1
}
fn default_inject_guidance() -> bool {
    true
}
fn host_max_concurrency() -> NonZeroU32 {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    NonZeroU32::new(cores.saturating_sub(2).clamp(1, 16) as u32).expect("clamped to at least 1")
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            default_pending_timeout_ms: default_pending_timeout_ms(),
            sweep_expression: default_sweep_expression(),
            dispatch_timeout_ms: default_dispatch_timeout_ms(),
            max_node_retries: default_max_node_retries(),
            inject_guidance: default_inject_guidance(),
            // Left unset so the manifest, the seeded entry and the schema example
            // never freeze the parallelism of the host that produced them.
            default_max_concurrency: None,
            harness_callers: Vec::new(),
        }
    }
}

impl WorkerConfig {
    /// Parse a config from a JSON value already env-expanded by the
    /// configuration worker (does NOT re-expand) and tolerant of a zero-field
    /// object (serde defaults fill in).
    pub fn from_json(value: &Value) -> Result<Self, String> {
        serde_json::from_value(value.clone()).map_err(|e| format!("json parse: {e}"))
    }

    /// The cap a run without `max_concurrency` gets: the configured key, or
    /// the host's parallelism minus 2 (1 to 16) when it is unset.
    pub fn default_max_concurrency(&self) -> NonZeroU32 {
        self.default_max_concurrency
            .unwrap_or_else(host_max_concurrency)
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("WorkerConfig serializes")
    }

    /// The JSON Schema registered with the `configuration` worker. Field
    /// doc-comments become property descriptions; the shipped defaults are
    /// attached as a top-level `example`.
    pub fn json_schema() -> Value {
        let root = schemars::schema_for!(WorkerConfig);
        let mut schema =
            serde_json::to_value(&root.schema).expect("WorkerConfig JSON Schema serializes");
        if let Some(obj) = schema.as_object_mut() {
            obj.insert("example".into(), WorkerConfig::default().to_json());
        }
        schema
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_from_empty_object() {
        let cfg = WorkerConfig::from_json(&json!({})).expect("parse ok");
        assert_eq!(cfg, WorkerConfig::default());
        assert_eq!(cfg.default_pending_timeout_ms, 1_800_000);
        assert_eq!(cfg.sweep_expression, "0 * * * * *");
        assert_eq!(cfg.dispatch_timeout_ms, 30_000);
        assert!(cfg.harness_callers.is_empty());
        assert!((1..=16).contains(&cfg.default_max_concurrency().get()));
    }

    #[test]
    fn default_max_concurrency_is_set_and_never_zero() {
        let cfg = WorkerConfig::from_json(&json!({ "default_max_concurrency": 3 })).unwrap();
        assert_eq!(cfg.default_max_concurrency().get(), 3);
        let unset = WorkerConfig::from_json(&json!({ "default_max_concurrency": null })).unwrap();
        assert_eq!(unset.default_max_concurrency(), host_max_concurrency());
        // Nothing serialized carries a host-computed number.
        assert!(
            WorkerConfig::default()
                .to_json()
                .get("default_max_concurrency")
                .is_none()
        );
        let err = WorkerConfig::from_json(&json!({ "default_max_concurrency": 0 })).unwrap_err();
        assert!(err.contains("nonzero"), "{err}");
        let schema = WorkerConfig::json_schema();
        assert_eq!(
            schema["properties"]["default_max_concurrency"]["minimum"],
            1.0
        );
    }
}
