//! Operator-facing runtime + deployment configuration.
//!
//! The authoritative value comes from the `configuration` worker at boot
//! (see [`crate::configuration`]); a `--config` YAML file, when passed,
//! only SEEDS the initial registration. Every field has a serde default,
//! so an empty object yields a fully-populated config. Unknown keys are
//! rejected so a typo'd field fails loudly instead of silently running
//! the default.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::permissions::{
    PatternList, Permissions, RuleSpec, default_rule_specs, parse_rules_from_config,
};
use crate::types::PermissionMode;

/// The shipped permission rules as a JSON array of shorthand strings — the
/// serde default for [`WorkerConfig::rules`] and the value seeded into the
/// configuration entry on first boot. Sourced from
/// [`crate::permissions::default_rule_specs`] so the in-memory defaults and
/// the console-editable list never drift.
pub fn default_rules_value() -> Vec<Value> {
    default_rule_specs()
        .into_iter()
        .filter_map(|r| match r {
            RuleSpec::Shorthand(s) => Some(Value::String(s)),
            _ => None,
        })
        .collect()
}

fn default_rules() -> Vec<Value> {
    default_rules_value()
}

/// Default cap on `approval::filesystem-access-watch` re-asks per held call
/// (spec-pr3-approval-gate.md § New function `approval::filesystem-access-watch`,
/// step 7) — chosen to give a user a few genuine retries (a hint that
/// keeps landing on a different directory) without letting a
/// misbehaving/looping caller re-prompt forever.
pub fn default_grant_reask_limit() -> usize {
    3
}

/// Default budget for one call to the configured policy function. It stays
/// well inside the gate hook's own 5000 ms budget (see
/// [`crate::policy::POLICY_TIMEOUT_LIMIT_MS`]).
pub fn default_policy_timeout_ms() -> u64 {
    crate::policy::DEFAULT_POLICY_TIMEOUT_MS
}

/// The policy function the gate asks about a call no inline rule matched.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PolicyConfig {
    /// Function id the gate calls (in its own namespace) with
    /// `{ function_id, namespace?, session_id, args }`.
    pub function_id: String,
    /// Budget for one policy call; a call that takes longer is denied
    /// (`gate_unavailable`). Default 2000; at least 1, below 4000.
    #[serde(default = "default_policy_timeout_ms")]
    pub timeout_ms: u64,
}

/// JSON Schema for `policy`, inline (no `$ref`) like `rules`, so the
/// console form reads it directly.
fn policy_schema(_gen: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
    serde_json::from_value(json!({
        "type": ["object", "null"],
        "description": "Optional policy function the gate asks about a call no inline rule matched (the spec's policy step). Inline `rules` are the operator's explicit lines and still win; the policy decides the rest.\n\nThe gate calls `function_id` with { function_id, namespace?, session_id, args } (args whole, credential-keyed values replaced) and expects { decision: \"allow\" | \"deny\" | \"needs_approval\", reason?, rule_id?, matched_constraint? }. A reply without a valid `decision` holds the call; a failed or timed-out call denies it (gate_unavailable). Absent or null: no match holds, as before.",
        "additionalProperties": false,
        "required": ["function_id"],
        "properties": {
            "function_id": {
                "type": "string",
                "minLength": 1,
                "description": "Function id of the policy, called in the gate's own namespace (e.g. `policy::check_permissions`). Not an `approval::*` function."
            },
            "timeout_ms": {
                "type": "integer",
                "minimum": 1,
                "maximum": crate::policy::POLICY_TIMEOUT_LIMIT_MS - 1,
                "default": default_policy_timeout_ms(),
                "description": "Budget for one policy call in milliseconds; a slower answer denies the call. Below 4000: the gate hook itself has 5000 ms, and a hold still needs time to write its record."
            }
        },
        "default": null,
    }))
    .expect("policy JSON Schema is valid")
}

/// Floor patterns the gate refuses, as a regular expression the
/// configuration worker can check before a value is stored: a `!`, a leading
/// `/`, a glob in the namespace qualifier (`*/shell::exec`), a doubled slash,
/// an empty id after a qualifier, and the old mesh prefixes (`hub::`,
/// `peer::`). [`WorkerConfig::validated`] stays the authority; this only
/// turns the common mistakes into a SCHEMA_INVALID at the form.
pub const FLOOR_PATTERN_REFUSED: &str =
    r"^(!|/|[^/:]*[*?\[{][^/:]*/|[^/:]+//|[^/:]+/$|([^/:]+/)?(hub|peer)::)";

/// JSON Schema for a floor list (`never`, `always_ask`): function patterns in
/// the rule grammar, with no action.
fn floor_schema(description: &str) -> schemars::schema::Schema {
    serde_json::from_value(json!({
        "type": "array",
        "description": description,
        "items": {
            "type": "string",
            "minLength": 1,
            "not": { "pattern": FLOOR_PATTERN_REFUSED },
            "description": "Function id or glob, as in `rules` but without `!`. Prefix `<namespace>/` to match one engine namespace (`laptop/shell::*`); a bare pattern matches every namespace. Not allowed: `!`, a glob in the namespace (`*/x`), a leading or doubled `/`, and the old `hub::` / `peer::` prefixes."
        },
        "default": [],
    }))
    .expect("floor list JSON Schema is valid")
}

fn never_schema(_gen: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
    floor_schema(
        "Functions an agent may never call on this deployment: denied in every mode (manual, auto and full), and no grant lifts it. Checked right after the human-only defense, before mode, grants, `rules` and `policy`. Wins over `always_ask`. While this list or `always_ask` is non-empty, configuration writes (`configuration::set`, `ensure`, `register`, `migrate`) are denied to agents in every mode too, so no agent can rewrite this entry.\n\nA list with an invalid pattern is refused as a whole: the worker does not boot with it, and a hot reload keeps the last good configuration.",
    )
}

fn always_ask_schema(_gen: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
    floor_schema(
        "Functions a person must approve every time: held in every mode (manual, auto and full), even when a rule or the auto-mode trust list allows them. Only an `approved_always` grant for that exact function in the session lets a call through, whenever it was made (`approval::approve-always`, which a console calls when a person picks \"approve always\" on a prompt).\n\nA list with an invalid pattern is refused as a whole: the worker does not boot with it, and a hot reload keeps the last good configuration.",
    )
}

/// JSON Schema for the `rules` array. It intentionally mirrors both forms
/// accepted by [`parse_rules_from_config`]: compact string shorthands and
/// structured rules with mode and argument constraints.
fn rules_schema(_gen: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
    serde_json::from_value(json!({
        "type": "array",
        "description": "Permission rules for the gate hook (first match wins). Each entry is a string or object.\n\nString shorthands: bare id/glob → allow; prefix ! → deny; no match → hold.\n\nPrefix `<namespace>/` to match one engine namespace (`laptop/shell::*`); a bare pattern matches every namespace.\n\nStructured objects: { \"function\": \"shell::*\", \"action\": \"allow\" | \"deny\", \"modes\": [\"auto\"] } — optional modes scope the rule to manual, auto, or full (omit for all modes). Use modes: [\"auto\"] on allow rules to seed the auto-mode trust list.\n\nExamples:\n• \"state::get\" — allow reads\n• \"shell::*\" — allow any shell worker call\n• \"!approval::*\" — deny the approval decision plane (shipped default)\n• { \"function\": \"web::fetch\", \"action\": \"allow\", \"modes\": [\"auto\"] } — auto-mode trust",
        "items": {
            "oneOf": [
                {
                    "type": "string",
                    "description": "Function id or glob. Allow: \"web::fetch\", \"coder::*\". Deny: \"!configuration::*\", \"!router::chat\". Prefix `<namespace>/` to match one engine namespace (`laptop/shell::*`); a bare pattern matches every namespace."
                },
                {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["function", "action"],
                    "properties": {
                        "function": {
                            "type": "string",
                            "description": "Function id or glob to match. Prefix `<namespace>/` to match one engine namespace (`laptop/shell::*`); a bare pattern matches every namespace."
                        },
                        "action": {
                            "type": "string",
                            "enum": ["allow", "deny"]
                        },
                        "rule_id": {
                            "type": "string",
                            "description": "Optional stable identifier included in decisions."
                        },
                        "modes": {
                            "type": "array",
                            "uniqueItems": true,
                            "items": {
                                "type": "string",
                                "enum": ["manual", "auto", "full"]
                            }
                        },
                        "args": {
                            "type": "object",
                            "description": "Argument constraints keyed by payload field.",
                            "additionalProperties": {
                                "oneOf": [
                                    {
                                        "type": "object",
                                        "additionalProperties": false,
                                        "required": ["equals"],
                                        "properties": { "equals": {} }
                                    },
                                    {
                                        "type": "object",
                                        "additionalProperties": false,
                                        "required": ["matches"],
                                        "properties": {
                                            "matches": { "type": "string" }
                                        }
                                    }
                                ]
                            }
                        }
                    }
                }
            ]
        },
        "default": default_rules_value(),
    }))
    .expect("rules JSON Schema is valid")
}

/// The worker's single configuration entry — deployment approval defaults.
/// Every field hot-reloads via [`crate::configuration`]; handlers read the
/// live snapshot per call through [`Deps::config`](crate::functions::Deps::config).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkerConfig {
    /// Effective permission mode for sessions with no stored approval
    /// settings record.
    #[serde(default)]
    pub default_mode: PermissionMode,
    /// Agent permission rules evaluated inline by the gate (first match
    /// wins; no match → the call is held for human approval). String
    /// shorthands: bare id/glob → allow, `!`-prefixed → deny. Structured
    /// objects may set `"modes": ["auto"]` on allow rules to seed the
    /// per-session auto-mode trust list.
    #[serde(default = "default_rules")]
    #[schemars(schema_with = "rules_schema")]
    pub rules: Vec<Value>,
    /// Cap on how many times `approval::filesystem-access-watch` will re-ask (hold a
    /// call again) for jail-scope `filesystem_access_request` rejections on the SAME
    /// function call before standing down and letting the error reach the
    /// model. Default 3.
    #[serde(default = "default_grant_reask_limit")]
    pub grant_reask_limit: usize,
    /// Optional policy function asked about a call no inline rule matched.
    /// Absent: no match holds the call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "policy_schema")]
    pub policy: Option<PolicyConfig>,
    /// Function patterns an agent may never call: denied in every mode, and
    /// no grant lifts it. Wins over `always_ask`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(schema_with = "never_schema")]
    pub never: Vec<String>,
    /// Function patterns a person must approve every time: held in every
    /// mode; only an `approved_always` grant for the exact function lifts it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(schema_with = "always_ask_schema")]
    pub always_ask: Vec<String>,
}

impl WorkerConfig {
    /// Parse a seed config from YAML, expanding `${NAME}` against the
    /// process env FIRST (the seed file is the only path that needs
    /// expansion — values fetched from `configuration::get` are already
    /// env-expanded by the configuration worker), then deserializing.
    pub fn from_yaml(yaml: &str) -> Result<Self, String> {
        let expanded = expand_env(yaml);
        let cfg: Self =
            serde_yaml_ng::from_str(&expanded).map_err(|e| format!("yaml parse: {e}"))?;
        cfg.validated()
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
        let cfg: Self =
            serde_json::from_value(value.clone()).map_err(|e| format!("json parse: {e}"))?;
        cfg.validated()
    }

    /// Checks serde cannot express. A refused value fails boot, and on hot
    /// reload keeps the last good snapshot (see [`crate::configuration`]).
    ///
    /// The floor lists fail closed by refusal: dropping a bad `never` list the
    /// way a bad `rules` list is dropped (to an empty matcher) would lift the
    /// floor, so a list with one bad pattern is refused as a whole instead.
    fn validated(self) -> Result<Self, String> {
        self.never_patterns().map_err(|e| format!("never: {e}"))?;
        self.always_ask_patterns()
            .map_err(|e| format!("always_ask: {e}"))?;
        if let Some(policy) = &self.policy {
            if policy.function_id.trim().is_empty() {
                return Err("policy.function_id must be a non-empty function id".into());
            }
            // The id is called as written: one with surrounding whitespace
            // would name no function, and every call would be denied.
            if policy.function_id.trim() != policy.function_id {
                return Err(format!(
                    "policy.function_id must not start or end with whitespace, got {:?}",
                    policy.function_id
                ));
            }
            // Asking the gate's own surface would recurse (`approval::evaluate`
            // runs the ladder that asks the policy) or reach a human-only RPC.
            if crate::decision::is_human_only(&policy.function_id) {
                return Err(format!(
                    "policy.function_id must not be an approval::* function, got {:?}",
                    policy.function_id
                ));
            }
            if policy.timeout_ms == 0 {
                return Err("policy.timeout_ms must be at least 1".into());
            }
            if policy.timeout_ms >= crate::policy::POLICY_TIMEOUT_LIMIT_MS {
                return Err(format!(
                    "policy.timeout_ms must be below {}: the gate hook itself has 5000 ms, and a hold needs time to write its record",
                    crate::policy::POLICY_TIMEOUT_LIMIT_MS
                ));
            }
        }
        Ok(self)
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("WorkerConfig serializes")
    }

    /// Compile the configured `rules` into the inline permission matcher.
    /// Tolerant: invalid entries are skipped and an empty list yields a
    /// matcher that holds every call (fail-closed, never fail-open).
    pub fn permissions(&self) -> Permissions {
        let specs = parse_rules_from_config(&Value::Array(self.rules.clone()));
        Permissions::compile_tolerant(&specs)
    }

    /// The compiled `never` list.
    pub fn never_patterns(&self) -> Result<PatternList, String> {
        PatternList::compile(&self.never)
    }

    /// The compiled `always_ask` list.
    pub fn always_ask_patterns(&self) -> Result<PatternList, String> {
        PatternList::compile(&self.always_ask)
    }

    /// Rule specs parsed from the configured `rules` array.
    pub fn rule_specs(&self) -> Vec<RuleSpec> {
        parse_rules_from_config(&Value::Array(self.rules.clone()))
    }

    /// Auto-mode trust globs derived from allow rules scoped to `auto`.
    pub fn auto_allow_seed(&self) -> Vec<String> {
        crate::permissions::auto_allow_seed_from_specs(&self.rule_specs())
    }

    /// The JSON Schema registered with the `configuration` worker.
    /// doc-comments become property descriptions; the shipped defaults
    /// are attached as a top-level `example`.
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

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            default_mode: PermissionMode::default(),
            rules: default_rules(),
            grant_reask_limit: default_grant_reask_limit(),
            policy: None,
            never: Vec::new(),
            always_ask: Vec::new(),
        }
    }
}

/// The top-level keys that make a bad `--config` seed abort boot instead of
/// being skipped with a warning, in the form [`strict_seed_key`] compares:
/// dropping a seed that sets them would boot a gate without the floor or the
/// policy the file asks for.
const STRICT_SEED_KEYS: [&str; 3] = ["never", "alwaysask", "policy"];

/// Whether `key` names `never`, `always_ask` or `policy` once trimmed,
/// lowercased and stripped of `-` and `_`, so `always-ask`, `alwaysAsk` and
/// `Never` count too. Only these spellings do: `nevr` is just an unknown key.
fn strict_seed_key(key: &str) -> bool {
    let normalised: String = key
        .trim()
        .chars()
        .filter(|c| *c != '-' && *c != '_')
        .flat_map(char::to_lowercase)
        .collect();
    STRICT_SEED_KEYS.contains(&normalised.as_str())
}

/// Whether a raw `--config` seed names `never`, `always_ask` or `policy`
/// ([`strict_seed_key`]). A seed that reads as a YAML mapping names one when
/// one of its top-level keys is such a key, so a seed that only fails to
/// deserialise is still recognised. Any other seed (JSON with a comment or a
/// missing comma, an unclosed `{`, a bad indent, a document that is not a
/// mapping) cannot be read for its keys, so it names one when any word in it
/// is one, a word being a run of letters, digits, `-` and `_`. That errs
/// toward refusing a file that is broken anyway: such a file that only
/// mentions the word (in a comment, a nested argument, `policy::check`) stops
/// boot too, and fixing the file is what it needed. A tagged top-level
/// mapping is read as the mapping, merge keys (`<<`) are counted both as
/// written and merged, and a seed with `${NAME}` is read both as written and
/// as [`WorkerConfig::from_yaml`] expands it. A leading BOM is ignored.
pub fn seed_names_floor_or_policy(raw: &str) -> bool {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    names_floor_or_policy(raw) || (raw.contains("${") && names_floor_or_policy(&expand_env(raw)))
}

fn names_floor_or_policy(raw: &str) -> bool {
    use serde_yaml_ng::Value;
    let any_key = |value: &Value| {
        value
            .as_mapping()
            .is_some_and(|map| map.keys().filter_map(Value::as_str).any(strict_seed_key))
    };
    let parsed = serde_yaml_ng::from_str::<Value>(raw).map(|value| match value {
        Value::Tagged(tagged) => tagged.value,
        value => value,
    });
    let words = || {
        raw.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
            .any(strict_seed_key)
    };
    if let Ok(value @ Value::Mapping(_)) = parsed {
        let mut merged = value.clone();
        // A merge that stops part way may not have reached the floor's keys:
        // read the words then, as for a file that does not parse.
        return any_key(&value)
            || match merged.apply_merge() {
                Ok(()) => any_key(&merged),
                Err(_) => words(),
            };
    }
    words()
}

/// Expand `${NAME}` occurrences against the process environment. Unknown
/// variables expand to the empty string and emit a tracing warning. Only
/// the `--config` seed path uses this — values from `configuration::get`
/// are already expanded by the worker. An unterminated `${` is a literal.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_spec_wiring() {
        let cfg = WorkerConfig::default();
        assert_eq!(cfg.default_mode, PermissionMode::Manual);
        assert!(!cfg.rules.is_empty());
        assert!(cfg.auto_allow_seed().is_empty());
        assert_eq!(cfg.grant_reask_limit, 3);
    }

    #[test]
    fn partial_yaml_fills_grant_reask_limit_default() {
        let cfg: WorkerConfig = serde_yaml_ng::from_str("default_mode: auto\n").unwrap();
        assert_eq!(cfg.grant_reask_limit, 3);
    }

    #[test]
    fn grant_reask_limit_is_configurable() {
        let cfg: WorkerConfig = serde_yaml_ng::from_str("grant_reask_limit: 5\n").unwrap();
        assert_eq!(cfg.grant_reask_limit, 5);
    }

    #[test]
    fn defaults_from_empty_object() {
        let from_yaml: WorkerConfig = serde_yaml_ng::from_str("{}").unwrap();
        assert_eq!(from_yaml, WorkerConfig::default());
    }

    #[test]
    fn partial_yaml_fills_defaults() {
        let cfg: WorkerConfig = serde_yaml_ng::from_str("default_mode: auto\n").unwrap();
        assert_eq!(cfg.default_mode, PermissionMode::Auto);
    }

    #[test]
    fn unknown_root_key_is_rejected() {
        let res: Result<WorkerConfig, _> = serde_yaml_ng::from_str("sweep_scheduel: \"x\"\n");
        assert!(res.is_err());
    }

    #[test]
    fn json_schema_has_every_property_with_descriptions_and_example() {
        let schema = WorkerConfig::json_schema();
        let props = schema
            .get("properties")
            .and_then(|p| p.as_object())
            .expect("schema has a properties object");
        for field in [
            "default_mode",
            "rules",
            "grant_reask_limit",
            "policy",
            "never",
            "always_ask",
        ] {
            assert!(
                props.get(field).is_some(),
                "missing schema property {field}"
            );
        }
        // The shipped defaults are attached as a top-level example.
        assert_eq!(
            schema.get("example"),
            Some(&WorkerConfig::default().to_json())
        );
    }

    #[test]
    fn rules_schema_describes_shorthand_and_structured_rules() {
        let schema = WorkerConfig::json_schema();
        let variants = schema["properties"]["rules"]["items"]["oneOf"]
            .as_array()
            .expect("rules items expose both supported representations");
        assert_eq!(variants[0]["type"], "string");
        assert_eq!(variants[1]["type"], "object");
        assert_eq!(variants[1]["required"], json!(["action", "function"]));
        assert_eq!(
            variants[1]["properties"]["modes"]["items"]["enum"],
            json!(["manual", "auto", "full"])
        );
        assert!(
            variants[1]["properties"]["args"]["additionalProperties"]["oneOf"]
                .as_array()
                .is_some_and(|constraints| constraints.len() == 2)
        );
    }

    #[test]
    fn from_json_round_trips_from_default() {
        let cfg = WorkerConfig::default();
        let back = WorkerConfig::from_json(&cfg.to_json()).unwrap();
        assert_eq!(back, cfg);
    }

    #[test]
    fn from_json_tolerates_empty_object() {
        let back = WorkerConfig::from_json(&serde_json::json!({})).unwrap();
        assert_eq!(back, WorkerConfig::default());
    }

    #[test]
    fn from_json_rejects_removed_fields() {
        let err = WorkerConfig::from_json(&serde_json::json!({
            "hook": { "functions": ["*"] }
        }))
        .unwrap_err();
        assert!(err.contains("json parse"), "got: {err}");
    }

    #[test]
    fn empty_rules_hold_every_call() {
        let cfg = WorkerConfig {
            rules: Vec::new(),
            ..WorkerConfig::default()
        };
        assert_eq!(cfg.permissions().rule_count(), 0);
    }

    #[test]
    fn default_rules_compile_into_a_matcher() {
        let cfg = WorkerConfig::default();
        assert!(cfg.permissions().rule_count() > 0);
    }

    #[test]
    fn from_json_rejects_garbage() {
        let err = WorkerConfig::from_json(&serde_json::json!({ "default_mode": 42 })).unwrap_err();
        assert!(err.contains("json parse"), "got: {err}");
        let err = WorkerConfig::from_json(&serde_json::json!("garbage")).unwrap_err();
        assert!(err.contains("json parse"), "got: {err}");
    }

    #[test]
    fn a_missing_policy_keeps_todays_behaviour() {
        let cfg = WorkerConfig::from_json(&json!({})).unwrap();
        assert_eq!(cfg.policy, None);
        let cfg = WorkerConfig::from_json(&json!({ "policy": null })).unwrap();
        assert_eq!(cfg.policy, None);
        // Not written back either: a stored entry stays as it was.
        assert!(WorkerConfig::default().to_json().get("policy").is_none());
    }

    #[test]
    fn policy_parses_with_a_default_timeout() {
        let cfg = WorkerConfig::from_json(&json!({
            "policy": { "function_id": "policy::check_permissions" }
        }))
        .unwrap();
        assert_eq!(
            cfg.policy,
            Some(PolicyConfig {
                function_id: "policy::check_permissions".into(),
                timeout_ms: 2_000,
            })
        );
        let cfg = WorkerConfig::from_yaml(
            "policy:\n  function_id: policy::check_permissions\n  timeout_ms: 1500\n",
        )
        .unwrap();
        assert_eq!(cfg.policy.unwrap().timeout_ms, 1_500);
    }

    #[test]
    fn policy_rejects_unknown_fields_and_blank_values() {
        for bad in [
            json!({ "policy": { "function_id": "p::check", "timeout": 5 } }),
            json!({ "policy": { "timeout_ms": 5 } }),
            json!({ "policy": { "function_id": "  " } }),
            json!({ "policy": { "function_id": "p::check", "timeout_ms": 0 } }),
            json!({ "policy": { "function_id": "p::check", "timeout_ms": 4_000 } }),
            json!({ "policy": { "function_id": "p::check", "timeout_ms": 60_000 } }),
            json!({ "policy": { "function_id": "approval::evaluate" } }),
            json!({ "policy": { "function_id": " approval::gate" } }),
            json!({ "policy": "p::check" }),
        ] {
            assert!(WorkerConfig::from_json(&bad).is_err(), "{bad}");
        }
        let edge = json!({ "policy": { "function_id": "p::check", "timeout_ms": 3_999 } });
        assert_eq!(
            WorkerConfig::from_json(&edge)
                .unwrap()
                .policy
                .unwrap()
                .timeout_ms,
            3_999
        );
    }

    /// The id is called as written, so surrounding whitespace is refused
    /// rather than trimmed away by the check and kept by the call.
    #[test]
    fn policy_function_id_with_surrounding_whitespace_is_refused() {
        for id in [" p::check", "p::check ", "\tp::check\n"] {
            let err =
                WorkerConfig::from_json(&json!({ "policy": { "function_id": id } })).unwrap_err();
            assert!(
                err.contains("must not start or end with whitespace"),
                "{err}"
            );
        }
    }

    #[test]
    fn policy_schema_is_inline_and_closed() {
        let schema = WorkerConfig::json_schema();
        let policy = &schema["properties"]["policy"];
        assert_eq!(policy["type"], json!(["object", "null"]));
        assert_eq!(policy["additionalProperties"], json!(false));
        assert_eq!(policy["required"], json!(["function_id"]));
        let timeout = &policy["properties"]["timeout_ms"];
        assert_eq!(timeout["default"], json!(2_000));
        assert_eq!(timeout["minimum"].as_f64(), Some(1.0));
        assert_eq!(timeout["maximum"].as_f64(), Some(3_999.0));
    }

    /// Empty floor lists are not written back, so a stored entry without
    /// them stays one that an approval-gate without the floor can read.
    #[test]
    fn empty_floor_lists_are_not_written_back() {
        let stored = WorkerConfig::default().to_json();
        assert!(stored.get("never").is_none(), "{stored}");
        assert!(stored.get("always_ask").is_none(), "{stored}");
        let floored = WorkerConfig {
            never: vec!["secrets::*".into()],
            always_ask: vec!["shell::*".into()],
            ..WorkerConfig::default()
        };
        let stored = floored.to_json();
        assert_eq!(stored["never"], json!(["secrets::*"]));
        assert_eq!(stored["always_ask"], json!(["shell::*"]));
        assert_eq!(WorkerConfig::from_json(&stored).unwrap(), floored);
    }

    #[test]
    fn the_floor_lists_default_to_empty_and_parse() {
        let cfg = WorkerConfig::from_json(&json!({})).unwrap();
        assert!(cfg.never.is_empty() && cfg.always_ask.is_empty());
        let cfg = WorkerConfig::from_yaml(
            "never:\n  - secrets::*\n  - laptop/configuration::*\nalways_ask:\n  - shell::*\n",
        )
        .unwrap();
        assert_eq!(cfg.never, vec!["secrets::*", "laptop/configuration::*"]);
        assert_eq!(cfg.always_ask, vec!["shell::*"]);
        assert!(cfg.never_patterns().is_ok());
    }

    /// Dropping a bad floor list would lift the floor, so it is refused:
    /// boot fails, and a reload keeps the last good configuration.
    #[test]
    fn a_floor_list_with_a_bad_pattern_is_refused_whole() {
        for (field, bad) in [
            ("never", json!(["secrets::*", "*/shell::exec"])),
            ("never", json!(["!shell::*"])),
            ("always_ask", json!(["shell::*", ""])),
            ("always_ask", json!(["peer::laptop::shell::exec"])),
        ] {
            let err = WorkerConfig::from_json(&json!({ field: bad })).unwrap_err();
            assert!(err.starts_with(&format!("{field}: ")), "{err}");
        }
        assert!(WorkerConfig::from_json(&json!({ "never": "secrets::*" })).is_err());
        assert!(WorkerConfig::from_json(&json!({ "never": [7] })).is_err());
    }

    #[test]
    fn a_bad_rules_list_is_still_tolerated() {
        // `rules` keeps its tolerant reading: an empty matcher holds every
        // call, which is already closed.
        let cfg = WorkerConfig::from_json(&json!({ "rules": ["*/shell::exec"] })).unwrap();
        assert_eq!(cfg.permissions().rule_count(), 0);
    }

    #[test]
    fn floor_schemas_are_string_arrays() {
        let schema = WorkerConfig::json_schema();
        for field in ["never", "always_ask"] {
            let list = &schema["properties"][field];
            assert_eq!(list["type"], json!("array"), "{field}");
            assert_eq!(list["items"]["type"], json!("string"), "{field}");
            assert_eq!(
                list["items"]["not"]["pattern"],
                json!(FLOOR_PATTERN_REFUSED),
                "{field}"
            );
            assert_eq!(list["default"], json!([]), "{field}");
        }
    }

    /// The schema refuses the common bad patterns, and never one the gate
    /// would take: `validated` stays the authority.
    #[test]
    fn the_floor_schema_refuses_only_what_the_gate_refuses() {
        let refused = regex::Regex::new(FLOOR_PATTERN_REFUSED).unwrap();
        for bad in [
            "!shell::*",
            "*/x",
            "*/shell::exec",
            "la*p/shell::exec",
            "/shell::exec",
            "laptop//shell::exec",
            "laptop/",
            "peer::laptop::shell::exec",
            "hub::shell::exec",
            "desk/peer::laptop::x",
        ] {
            assert!(refused.is_match(bad), "the schema should refuse {bad:?}");
            assert!(
                PatternList::compile(&[bad.to_string()]).is_err(),
                "the gate should refuse {bad:?}"
            );
        }
        for good in [
            "shell::*",
            "secrets::get",
            "laptop/shell::*",
            "laptop/*",
            "*",
            "openai-codex::codex/gpt",
            "github::peer::list",
            "configuration::*",
        ] {
            assert!(!refused.is_match(good), "the schema should take {good:?}");
            assert!(
                PatternList::compile(&[good.to_string()]).is_ok(),
                "the gate should take {good:?}"
            );
        }
    }

    #[test]
    fn a_seed_names_a_floor_or_policy_only_at_the_top_level() {
        for raw in [
            "never:\n  - \"*/shell::exec\"\n",
            "always_ask: []\n",
            "policy:\n  function_id: approval::evaluate\n",
            "\"never\": [x]\n",
            "default_mode: auto\nnever:\n  - secrets::*\n",
            // Not YAML at all, but it still asks for a floor.
            "never:\n  - a\n bad: [\n",
            "policy : { function_id: p::check\n",
        ] {
            assert!(seed_names_floor_or_policy(raw), "{raw:?}");
        }
        for raw in [
            "",
            "default_mode: auto\n",
            "nevr:\n  - shell::*\n",
            "rules:\n  - never::x\n",
            "rules:\n  - function: shell::*\n    action: allow\n    policy: x\n",
            "default_mode: [\n",
            "never_mind: 1\n",
        ] {
            assert!(!seed_names_floor_or_policy(raw), "{raw:?}");
        }
    }

    /// A seed that is not a YAML mapping is read for the words, so the
    /// README's JSONC block and other broken documents still count.
    #[test]
    fn a_broken_seed_names_a_floor_or_policy_anywhere() {
        for raw in [
            // JSONC, as in the README's configuration block.
            "{\n  \"never\": [\"*/shell::exec\"], // never, in any mode\n  \"default_mode\": \"manual\"\n}\n",
            // JSON with a missing comma.
            "{\n  \"default_mode\": \"auto\"\n  \"always_ask\": [\"mail::send\"]\n}\n",
            // An unclosed flow mapping.
            "{never: [shell::*], default_mode: [\n",
            // Indented by two spaces, and broken.
            "  default_mode: auto\n  policy:\n    function_id: p::check\n bad: [\n",
            // A leading BOM in front of valid and of broken YAML.
            "\u{feff}never:\n  - shell::*\n",
            "\u{feff}never:\n  - a\n bad: [\n",
            // A broken file with another spelling of the key.
            "{ \"alwaysAsk\": [x] // c\n}\n",
            // A key with an empty value right before it.
            "rules:\nnever:\n  - shell::*\nbad: [\n",
            "default_mode: manual\nrules:\npolicy:\n  function_id: p::check\nbad: [\n",
            // A document that is not a mapping.
            "- never\n",
            // A broken file that only mentions a word stops boot too: it
            // cannot be read for its keys, and it needed fixing anyway.
            "rules: [never::x, policy::y\n",
            "# policy: decide later\ndefault_mode: [\n",
        ] {
            assert!(seed_names_floor_or_policy(raw), "{raw:?}");
        }
        for raw in [
            "{ \"default_mode\": \"auto\" // c\n}\n",
            "\u{feff}default_mode: [\n",
            // Other words that contain one, or are near one.
            "rules: [s3::put-bucket-policy, nevermore\n",
            "rules: [never_mind, nevr, policies\n",
        ] {
            assert!(!seed_names_floor_or_policy(raw), "{raw:?}");
        }
    }

    /// A floor reached through a merge key, a tag or `${NAME}` counts too.
    #[test]
    fn a_seed_names_a_floor_or_policy_through_merges_tags_and_variables() {
        for raw in [
            "defaults: &d {never: [shell::*]}\n<<: *d\n",
            "<<: {policy: {function_id: p::check}}\n",
            // A merge that stops at `7`, before it reaches `never`.
            "<<: [{broken: 1}, 7, {never: [shell::*]}]\n",
            "!config\nalways_ask: [mail::send]\n",
        ] {
            assert!(seed_names_floor_or_policy(raw), "{raw:?}");
        }
        // A tagged mapping is read for its keys, not its words.
        assert!(!seed_names_floor_or_policy(
            "!config\nrules: [policy::check]\nbad_key: 1\n"
        ));
    }

    /// `${NAME}` is read as `from_yaml` would expand it. In its own process,
    /// like `from_yaml_expands_env_var_in_rules`, so no other test sees it.
    #[test]
    fn a_seed_names_a_floor_or_policy_through_a_variable() {
        const CHILD: &str = "III_EDITION_2024_ENV_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let module = module_path!().split_once("::").unwrap().1;
            let test_name = format!("{module}::a_seed_names_a_floor_or_policy_through_a_variable");
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &test_name, "--nocapture"])
                .env(CHILD, "1")
                .env("APPROVAL_GATE_TEST_SEED_KEY", "never")
                .output()
                .expect("start isolated test process");
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "isolated test did not pass: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        assert!(seed_names_floor_or_policy(
            "${APPROVAL_GATE_TEST_SEED_KEY}: [a]\nbad: [\n"
        ));
    }

    /// Another spelling of a floor or policy key counts: the seed was
    /// invalid anyway, and skipping it would drop the floor.
    #[test]
    fn a_seed_names_a_floor_or_policy_in_any_spelling() {
        for raw in [
            "always-ask:\n  - mail::send\n",
            "alwaysAsk: [mail::send]\n",
            "AlwaysAsk: []\n",
            "Never:\n  - shell::*\n",
            "POLICY:\n  function_id: p::check\n",
        ] {
            assert!(seed_names_floor_or_policy(raw), "{raw:?}");
        }
        for raw in ["nevr: [x]\n", "always: [x]\n", "policies: [x]\n"] {
            assert!(!seed_names_floor_or_policy(raw), "{raw:?}");
        }
    }

    #[test]
    fn from_yaml_expands_env_var_in_rules() {
        const CHILD: &str = "III_EDITION_2024_ENV_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let module = module_path!().split_once("::").unwrap().1;
            let test_name = format!("{module}::from_yaml_expands_env_var_in_rules");
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &test_name, "--nocapture"])
                .env(CHILD, "1")
                .env("APPROVAL_GATE_TEST_RULE", "state::get")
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
        let cfg = WorkerConfig::from_yaml("rules:\n  - \"${APPROVAL_GATE_TEST_RULE}\"\n").unwrap();
        assert_eq!(cfg.rules, vec![json!("state::get")]);
    }
}
