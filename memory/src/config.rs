//! Operator-facing runtime configuration.
//!
//! The authoritative value comes from the `configuration` worker at boot
//! (see [`crate::configuration`]); a `--config` YAML file, when passed,
//! only SEEDS the initial registration. Every field has a serde default so
//! an empty object yields a fully-populated config. The schema validates drafts
//! from the deliberate worker form in global Settings, so every field carries
//! a doc comment.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Root config shape. Unknown keys are rejected so a typo'd field fails
/// loudly instead of silently running the default.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkerConfig {
    /// Directory holding one folder per memory bank (`rules/*.md` +
    /// `memories.jsonl`). Relative paths resolve against `III_COMPOSE_DIR`
    /// when available. An unwritable directory is boot-fatal — memory must
    /// never silently run in RAM.
    #[serde(default = "default_data_dir")]
    pub data_dir: String,

    /// Bank used when nothing selects one. Turn metadata `memory_bank`
    /// wins, then session metadata, then a sub-agent's parent session,
    /// then the bank of the turn's repository or directory, then this — for injection, extraction, and agent calls alike.
    #[serde(default = "default_bank")]
    pub default_bank: String,

    /// Keep every model call memory makes on this machine: extraction,
    /// recall queries, vector backfill and the doctor probe only reach a
    /// provider llm-router reports as `local`, never one that is remote or
    /// does not say. Without a local chat model nothing is captured (finished
    /// turns are stepped past, as with extraction off); without a local
    /// embedding provider recall is lexical-only. A new install starts with
    /// this on; an entry stored without it reads as off.
    #[serde(default)]
    pub local_only: bool,

    /// Inject the bank's markdown rules into the system prompt
    /// (`harness::hook::on-pre-generate`). The section is rendered on a
    /// session's first step and sent verbatim after that; a later change
    /// (this flag included) reaches running sessions as one appended update
    /// message, never as a system-prompt edit.
    #[serde(default = "default_true")]
    pub inject_rules: bool,

    /// Recall memories against the latest user message and append them as
    /// one bounded message on each turn's first step (the persisted copy
    /// rides its later steps). Appending (rather than mutating the system
    /// prompt) keeps the provider prompt cache warm.
    #[serde(default = "default_true")]
    pub inject_memories: bool,

    /// Also give the bank's rules and its pinned and recalled memories to the
    /// agents of other harnesses (Claude Code, Codex, any ACP agent), beside
    /// the person's message (`harness::hook::on-pre-prompt`). They go to the
    /// model of that agent, which can be another company's than the one you
    /// chat with in iii. Off unless set, and held off while `local_only` is
    /// on: this worker cannot tell where such an agent's model runs.
    /// `inject_rules` and `inject_memories` still count.
    #[serde(default)]
    pub other_agents: bool,

    /// Recall memories for sessions of kind `automation` too (workflow nodes,
    /// kanban dispatches, sentinel investigations and the like, and their
    /// sub-agents).
    /// Off, their turns get the rules and the pinned memories only, and each
    /// opening step is annotated `memory_recall: skipped` with
    /// `memory_recall_skip_reason: automation`.
    #[serde(default)]
    pub recall_in_automation: bool,

    /// Also ask the user's own captured session to save, with `memory::save`,
    /// a verified finding that a later session needs and that its messages
    /// do not state (extraction reads messages, not function results). Off, the
    /// header does not ask for agent notes; a save stays allowed either way.
    #[serde(default)]
    pub agent_notes_in_captured: bool,

    /// Days after which an expired work-item line (no turn is told it any
    /// more, see `Memory::expired`) is retired: tombstoned as `memory::delete`
    /// does, out of recall and list, still on disk and readable with
    /// `include_superseded`. Never one tagged `transient` or holding a change
    /// word (see `crate::retire`). `0` keeps them forever.
    #[serde(default = "default_retire_expired_after_days")]
    pub retire_expired_after_days: u64,

    /// Memories injected per turn on rank alone. A list question goes past
    /// it only for "what do you remember about me?" (every user fact) or for
    /// siblings: lines on the same two or more question words, each leading
    /// with its own subject ("which services use Postgres 16?"); each sibling
    /// comes, among the best 4 x `recall_limit` candidates, until
    /// `recall_budget_tokens`. A newer note on a told line's subject joins
    /// right after it, even with no word of the message. Also
    /// `memory::recall`'s default limit.
    #[serde(default = "default_recall_limit")]
    pub recall_limit: usize,

    /// Token budget (estimated at 4 chars/token) for the injected memories.
    #[serde(default = "default_recall_budget_tokens")]
    pub recall_budget_tokens: u64,

    /// Pinned memories shown on each turn's first step, a turn with no
    /// message to recall for included: first in the memory message, outside
    /// `recall_limit`, read under the same banks recall reads. Past it the
    /// most recently updated go in, and the rest are reported skipped
    /// (`memory_pinned_skipped`).
    #[serde(default = "default_pinned_limit")]
    pub pinned_limit: usize,

    /// Characters the pinned lines may take, each counted as rendered
    /// (`- text (date)`), outside `recall_budget_tokens`. A line too long for
    /// what is left is skipped; an older, shorter one still fits.
    #[serde(default = "default_pinned_max_chars")]
    pub pinned_max_chars: usize,

    /// Extract new memories after each completed turn (a pass reads up to 4
    /// runs of 24,000 bytes of new messages, off the hot path; a longer user
    /// message is read in up to 4 pieces of its own, and a call whose memories
    /// reach `max_memories_per_turn` is followed by up to 2 more). Disable to
    /// run memory as a purely manual store: turns that finish while it is off
    /// are stepped past, never read once it is back on. Off, each finished
    /// turn still steps the extraction cursor past itself (no model call; it
    /// pages the session's messages as a pass does), so turning it back on
    /// never reads what was said meanwhile.
    #[serde(default = "default_true")]
    pub extraction_enabled: bool,

    /// Model for the extraction call, as `provider::id`. Empty is automatic:
    /// the default model of the first usable provider by id, else the first
    /// listed chat model of a usable provider. A usable provider is
    /// available and signed in, or owns its sign-in. The pick is logged when
    /// it changes; `memory::doctor` names it.
    #[serde(default)]
    pub extraction_model: String,

    /// How many recent non-empty user/assistant messages a session's first
    /// extraction pass reads (no cursor yet), plus the turn's user message
    /// when they leave it out. Later passes read every message after the
    /// cursor.
    #[serde(default = "default_extraction_window")]
    pub extraction_window: usize,

    /// Outer budget for one extraction call through `router::complete` (ms).
    #[serde(default = "default_extraction_timeout_ms")]
    pub extraction_timeout_ms: u64,

    /// Cap on memories accepted from a single extraction call (a long span
    /// is read in several, and a call that reaches the cap is followed by up
    /// to 2 more for what it left out, so one piece may write up to three
    /// times the cap), and on the new notes one turn may save.
    #[serde(default = "default_max_memories_per_turn")]
    pub max_memories_per_turn: usize,

    /// Let extraction promote standing instructions (style directives,
    /// workflow corrections) into the bank's auto-managed `learned` rule,
    /// so correcting the agent in chat updates the system prompt for every
    /// later turn. Hand-authored rules are never touched; the learned rule
    /// gains appended lines, and a line the user corrects is rewritten.
    #[serde(default = "default_true")]
    pub rule_learning_enabled: bool,

    /// Hard character budget for the injected rules section. Rules are
    /// injected into the system prompt on EVERY turn, so an unbounded rule
    /// taxes every call forever; over-budget content is truncated with a
    /// visible marker.
    #[serde(default = "default_max_rule_chars")]
    pub max_rule_chars: usize,

    /// Size the bank's `learned` rule may reach, in characters as injected.
    /// A write that takes it past this moves its oldest lines back to memories
    /// tagged `demoted-rule` (saved before the rule is rewritten), so one
    /// bank's `learned` rule cannot grow without bound. A turn on a repository
    /// bank also reads `default_bank`'s, and an agent's bank's if any, so
    /// their learned rules together can still fill `max_rule_chars`. `0`
    /// turns the cap off.
    #[serde(default = "default_learned_max_chars")]
    pub learned_max_chars: usize,

    /// Recency half-life in days for recall ranking: the age at which a
    /// memory's recency is neutral. Recency is a mild factor — a fresh memory
    /// gains up to 20% rank weight, a very old one loses up to 20% — so
    /// durable preferences stay recallable; the data is never lost.
    #[serde(default = "default_decay_half_life_days")]
    pub decay_half_life_days: u64,

    /// Add a semantic signal to recall via `router::embed` (memory vectors
    /// in a per-bank sidecar, query embedded per recall). Degrades to
    /// BM25 + entities when no embed-capable provider is configured;
    /// recall responses name the mode that actually ran.
    #[serde(default = "default_true")]
    pub embeddings_enabled: bool,

    /// Provider `router::embed` is asked for, by id (`openai`, `minilm`).
    /// Empty lets the router pick: `openai` first, then the other registered
    /// providers by id, then embed-only workers. A provider that cannot embed
    /// leaves recall lexical-only; `memory::providers` says why.
    #[serde(default)]
    pub embedding_provider: String,

    /// Embedding model id passed to `router::embed`. Empty uses the
    /// provider's default. Vectors are tagged with the model the provider
    /// reports, so changing this (or the provider's default changing)
    /// re-embeds them instead of mixing spaces.
    #[serde(default)]
    pub embedding_model: String,
}

fn default_data_dir() -> String {
    iii_worker_paths::default_path("data/memory")
}
fn default_bank() -> String {
    "main".to_string()
}
fn default_true() -> bool {
    true
}
fn default_retire_expired_after_days() -> u64 {
    30
}
fn default_recall_limit() -> usize {
    6
}
fn default_recall_budget_tokens() -> u64 {
    1_200
}
fn default_pinned_limit() -> usize {
    5
}
fn default_pinned_max_chars() -> usize {
    1_000
}
fn default_extraction_window() -> usize {
    12
}
fn default_extraction_timeout_ms() -> u64 {
    60_000
}
fn default_max_memories_per_turn() -> usize {
    8
}
fn default_max_rule_chars() -> usize {
    6_000
}
fn default_learned_max_chars() -> usize {
    3_000
}
fn default_decay_half_life_days() -> u64 {
    60
}

impl Default for WorkerConfig {
    fn default() -> Self {
        serde_json::from_value(serde_json::json!({})).expect("defaults populate")
    }
}

/// What memory asks `router::embed` for. Vectors are compared only within one
/// target's reported model (`embed_client::current_model`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct EmbedTarget {
    pub provider: String,
    pub model: String,
    pub local_only: bool,
}

impl WorkerConfig {
    /// What a new install starts with: nothing leaves the machine until the
    /// operator has seen where it would go (Settings, Memory).
    pub fn first_run() -> Self {
        Self {
            local_only: true,
            ..Self::default()
        }
    }

    pub fn embed_target(&self) -> EmbedTarget {
        EmbedTarget {
            provider: self.embedding_provider.trim().to_string(),
            model: self.embedding_model.trim().to_string(),
            local_only: self.local_only,
        }
    }

    /// The data directory resolved against the Compose project directory.
    pub fn resolved_data_dir(&self) -> PathBuf {
        iii_worker_paths::resolve_path(&self.data_dir)
    }

    /// Structural fields whose change requires a store rebuild (mirrors
    /// context-manager's lease-store reload).
    pub fn boot_signature(&self) -> String {
        self.data_dir.clone()
    }

    /// Parse a seed config from YAML, expanding `${NAME}` against the
    /// process env FIRST (the seed file is the only path that needs
    /// expansion — values fetched from `configuration::get` are already
    /// env-expanded by the configuration worker), then deserializing.
    pub fn from_yaml(yaml: &str) -> Result<Self, String> {
        let expanded = expand_env(yaml);
        serde_yaml_ng::from_str(&expanded).map_err(|e| format!("yaml parse: {e}"))
    }

    /// Read and parse a YAML seed file (env-expanded — see [`Self::from_yaml`]).
    pub fn from_file(path: &str) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))?;
        Self::from_yaml(&raw)
    }

    /// Parse a config from a JSON value already env-expanded by the
    /// configuration worker. Does NOT run `expand_env` (double expansion
    /// would be a bug) and tolerates a zero-field object (serde defaults
    /// fill in).
    pub fn from_json(value: &Value) -> Result<Self, String> {
        serde_json::from_value(value.clone()).map_err(|e| format!("json parse: {e}"))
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
        assert_eq!(cfg.default_bank, "main");
        assert!(cfg.extraction_enabled);
        assert!(!cfg.agent_notes_in_captured);
        assert!(
            !cfg.other_agents,
            "an upgrade sends nothing to another model"
        );
    }

    #[test]
    fn an_entry_stored_before_local_only_keeps_its_choices() {
        let stored = serde_json::json!({
            "extraction_model": "anthropic::claude-fixture",
            "embedding_model": "text-embedding-3-large",
        });
        let cfg = WorkerConfig::from_json(&stored).unwrap();
        assert!(!cfg.local_only, "an upgrade changes nothing by itself");
        assert_eq!(cfg.extraction_model, "anthropic::claude-fixture");
        assert_eq!(
            cfg.embed_target(),
            EmbedTarget {
                model: "text-embedding-3-large".into(),
                ..EmbedTarget::default()
            }
        );
    }

    #[test]
    fn a_new_install_starts_local_only_and_changes_nothing_else() {
        let first = WorkerConfig::first_run();
        assert!(first.local_only);
        assert_eq!(
            WorkerConfig {
                local_only: false,
                ..first
            },
            WorkerConfig::default()
        );
    }

    #[test]
    fn unknown_fields_are_rejected() {
        assert!(WorkerConfig::from_json(&serde_json::json!({ "default_bnak": "x" })).is_err());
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

    #[test]
    fn schema_names_the_observed_hook_function() {
        let schema = WorkerConfig::json_schema().to_string();
        assert!(schema.contains("`harness::hook::on-pre-generate`"));
        for removed in [
            "harness::hook::pre-generate",
            "harness::turn-completed",
            "session::deleted",
        ] {
            assert!(
                !schema.contains(removed),
                "the config schema names the removed id {removed}"
            );
        }
    }

    #[test]
    fn env_expansion_applies_to_seed_yaml_only() {
        const CHILD: &str = "III_EDITION_2024_ENV_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let module = module_path!().split_once("::").unwrap().1;
            let test_name = format!("{module}::env_expansion_applies_to_seed_yaml_only");
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &test_name, "--nocapture"])
                .env(CHILD, "1")
                .env("MEMORY_TEST_DIR", "/tmp/mem-test")
                .output()
                .expect("start isolated environment test");
            assert!(
                output.status.success(),
                "isolated environment test failed: {}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "isolated test did not execute"
            );
            return;
        }
        let cfg = WorkerConfig::from_yaml("data_dir: ${MEMORY_TEST_DIR}").unwrap();
        assert_eq!(cfg.data_dir, "/tmp/mem-test");
    }
}
