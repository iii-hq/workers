//! Operator-facing runtime configuration (Path B: the authoritative value
//! lives in the `configuration` worker; every field hot-reloads). The schema
//! validates drafts from the deliberate worker form in global Settings, so
//! every field carries a doc comment.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Root config shape. Unknown keys are rejected so a typo'd field fails
/// loudly instead of silently running the default.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkerConfig {
    /// Run the scheduled consolidation pass. Off = the worker only serves
    /// manual `memory-consolidate::run` calls.
    #[serde(default = "default_true")]
    pub enabled: bool,

    /// Hours between scheduled passes. Catch-up-on-boot: when the worker
    /// was down past a due pass, it runs shortly after boot instead of
    /// waiting a full interval (last run is persisted in the state worker).
    #[serde(default = "default_interval_hours")]
    pub interval_hours: u64,

    /// Plan without applying: scheduled passes report what WOULD be
    /// superseded but write nothing. Manual runs can override per call.
    #[serde(default)]
    pub dry_run: bool,

    /// Only consolidate these banks. Empty = every bank.
    #[serde(default)]
    pub banks: Vec<String>,

    /// Hard cap on supersedes applied in one pass (safety valve; the rest
    /// waits for the next pass and the report says so).
    #[serde(default = "default_max_supersedes_per_run")]
    pub max_supersedes_per_run: usize,

    /// Hard cap on `router::complete` calls in one pass, the judge, the
    /// semantic, the promote and the verify tiers together, across every bank (safety
    /// valve; the rest waits for the next pass and the report says so).
    /// 0 = no model calls.
    #[serde(default = "default_max_llm_calls_per_run")]
    pub max_llm_calls_per_run: usize,

    /// Merge entity-handle aliases after the deterministic pass: memories
    /// tagged with a spelling variant of a handle (`build cache` beside
    /// `build-cache`) are retagged in place through `memory::update`. A near
    /// spelling (`dentista` beside `dentist`) merges only after a
    /// `router::complete` judge confirms it, one call per bank per pass (a
    /// reply cut short or unparseable halves the batch, a call per half) and
    /// only for pairs with no recorded verdict. `user` is never touched. On
    /// by default; off = no alias merges and no alias model calls.
    #[serde(default = "default_true")]
    pub alias_merge_enabled: bool,

    /// Run the LLM-assisted tier after the deterministic pass: an
    /// `router::complete` judge confirms reorder merges and promotes
    /// standing instructions into the bank's `learned` rule. Off by
    /// default — the deterministic pass alone never needs a model.
    #[serde(default)]
    pub llm_assist_enabled: bool,

    /// Model for the judge, alias, semantic, promote and verify tiers, as `provider::id`.
    /// Empty is automatic: the default model of the first usable provider
    /// by id, else the first listed chat model of a usable provider. A
    /// usable provider is available and signed in, or owns its sign-in. The
    /// pick is kept for 60 s and logged when it changes.
    #[serde(default)]
    pub llm_model: String,

    /// Memories re-observed at least this many times become promotion
    /// candidates for the judge. 0 disables promotion.
    #[serde(default = "default_promote_threshold")]
    pub promote_corroboration_threshold: u32,

    /// Run the semantic consolidation tier after the other tiers: memories
    /// written since the last pass are compared with their nearest
    /// neighbours (raw BM25 and raw cosine, interleaved) and a
    /// `router::complete` judge merges paraphrases and supersedes outdated
    /// states, each with a reason. On by default; costs one LLM call per
    /// batch of new memories, and stops with a note (never an error) when
    /// no router or embeddings are available. Off = no semantic model calls
    /// (the alias judge stops only with `alias_merge_enabled` off or
    /// `max_llm_calls_per_run` at 0).
    #[serde(default = "default_true")]
    pub semantic_enabled: bool,

    /// New memories judged per LLM call by the semantic tier.
    #[serde(default = "default_semantic_batch")]
    pub semantic_batch: usize,

    /// Neighbours fetched per arm (lexical and semantic) for each new
    /// memory; interleaved, so up to twice this many candidates, plus up
    /// to this many more naming the same ticket key.
    #[serde(default = "default_semantic_candidates")]
    pub semantic_candidates: usize,

    /// Cap on new memories the semantic tier judges per bank per pass; the
    /// rest waits for the next pass (a bank cursor tracks progress).
    #[serde(default = "default_semantic_max_per_run")]
    pub semantic_max_per_run: usize,

    /// Run the promote tier after the semantic tier: a `router::complete`
    /// judge sorts each live, unpinned line that names a ticket key, and
    /// that extraction wrote or an agent saved from a turn (never one a
    /// person saved by hand), into status (left alone; memory stops giving
    /// it to turns after 7 days) or durable (a decision, pitfall, how-to or
    /// fact that outlives the ticket). A durable line is rewritten through
    /// `memory::correct` without the key, the key kept as an entity, only
    /// when the rewrite drops nothing but the keys and the connector words
    /// next to them. Off by default; costs one LLM call per 10 new such
    /// lines.
    #[serde(default)]
    pub promote_decisions_enabled: bool,

    /// Run the verify tier last: a `router::complete` judge checks each
    /// note against the transcript it came from (read through memory), and
    /// a note the transcript contradicts is replaced through
    /// `memory::correct`, the old one kept as history. Corrections, agent
    /// saves and inferred notes go first. Off by default; costs one LLM
    /// call per checked note.
    #[serde(default)]
    pub verify_enabled: bool,

    /// Cap on notes the verify tier checks per bank per pass; the rest
    /// waits for the next pass (a bank cursor tracks progress).
    #[serde(default = "default_verify_max_per_run")]
    pub verify_max_per_run: usize,
}

fn default_verify_max_per_run() -> usize {
    20
}
fn default_semantic_batch() -> usize {
    8
}
fn default_semantic_candidates() -> usize {
    4
}
fn default_semantic_max_per_run() -> usize {
    48
}

fn default_true() -> bool {
    true
}
fn default_interval_hours() -> u64 {
    24
}
fn default_max_supersedes_per_run() -> usize {
    200
}
fn default_max_llm_calls_per_run() -> usize {
    200
}
fn default_promote_threshold() -> u32 {
    4
}

impl Default for WorkerConfig {
    fn default() -> Self {
        serde_json::from_value(serde_json::json!({})).expect("defaults populate")
    }
}

impl WorkerConfig {
    /// Parse a seed config from YAML (env-expanded `${NAME}` first — the
    /// seed file is the only path that needs expansion).
    pub fn from_yaml(yaml: &str) -> Result<Self, String> {
        let expanded = expand_env(yaml);
        serde_yaml_ng::from_str(&expanded).map_err(|e| format!("yaml parse: {e}"))
    }

    pub fn from_file(path: &str) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))?;
        Self::from_yaml(&raw)
    }

    /// Parse from a JSON value already env-expanded by the configuration
    /// worker. Tolerates a zero-field object (serde defaults fill in).
    pub fn from_json(value: &Value) -> Result<Self, String> {
        serde_json::from_value(value.clone()).map_err(|e| format!("json parse: {e}"))
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("WorkerConfig serializes")
    }

    /// The JSON Schema registered with the `configuration` worker.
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
            obj.insert("example".into(), WorkerConfig::default().to_json());
        }
        schema
    }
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
                    Err(_) => {
                        out.push_str("${");
                        out.push_str(name);
                        out.push('}');
                    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_object_yields_defaults() {
        let cfg = WorkerConfig::from_json(&serde_json::json!({})).unwrap();
        assert_eq!(cfg, WorkerConfig::default());
        assert!(cfg.enabled);
        assert_eq!(cfg.interval_hours, 24);
        assert!(!cfg.dry_run);
        assert_eq!(cfg.max_llm_calls_per_run, 200);
        // The semantic tier is on by default (fail-soft without a router).
        assert!(cfg.semantic_enabled);
        assert!(!cfg.verify_enabled);
        assert!(!cfg.promote_decisions_enabled);
        assert!(cfg.alias_merge_enabled);
        assert_eq!(cfg.verify_max_per_run, 20);
    }

    #[test]
    fn unknown_fields_are_rejected() {
        assert!(WorkerConfig::from_json(&serde_json::json!({ "enbaled": true })).is_err());
    }

    #[test]
    fn schema_has_example_and_descriptions() {
        let schema = WorkerConfig::json_schema();
        assert!(schema.get("example").is_some());
        let props = schema["properties"].as_object().unwrap();
        for (name, prop) in props {
            assert!(
                prop.get("description").is_some(),
                "config field `{name}` is missing a doc comment (the console renders it)"
            );
        }
    }
}
