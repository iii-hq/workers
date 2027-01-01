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
    PatternList, Permissions, RuleSpec, auto_allow_patterns, default_rule_specs, parse_rule_spec,
    parse_rules_from_config,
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
    /// `{ function_id, namespace?, session_id, args, judged? }`.
    pub function_id: String,
    /// Budget for everything the policy is asked about one call; without an
    /// answer in time the call is denied (`gate_unavailable`), or held when
    /// that was the question `always_judge` has asked. Default 2000; at least
    /// 1, below 4000.
    #[serde(default = "default_policy_timeout_ms")]
    pub timeout_ms: u64,
    /// Ask this policy only about the functions `always_judge` lists. Every
    /// other call is decided as with no policy. Default false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub judged_only: bool,
}

impl PolicyConfig {
    /// The same policy with what is left of its budget after `spent`: one
    /// call's questions share one budget. With nothing left it gives no answer.
    pub fn after(&self, spent: std::time::Duration) -> Self {
        let spent = u64::try_from(spent.as_millis()).unwrap_or(u64::MAX);
        Self {
            timeout_ms: self.timeout_ms.saturating_sub(spent).max(1),
            ..self.clone()
        }
    }
}

/// JSON Schema for `policy`, inline (no `$ref`) like `rules`, so the
/// console form reads it directly.
fn policy_schema(_gen: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
    serde_json::from_value(json!({
        "type": ["object", "null"],
        "description": "Optional policy function the gate asks about a call no inline rule matched (the spec's policy step). Inline `rules` are the operator's explicit lines and still win; the policy decides the rest.\n\nThe gate calls `function_id` with { function_id, namespace?, session_id, args, judged? } (args whole, credentials replaced: values under credential-named keys and properties the called function's schema marks writeOnly; every value, with args_withheld: true, when that schema cannot be read or walked through, and an allow then holds the call) and expects { decision: \"allow\" | \"deny\" | \"needs_approval\", reason?, rule_id?, matched_constraint? }. A reply without a valid `decision` holds the call; a failed or timed-out call denies it (gate_unavailable). A function `always_judge` lists is asked about in every mode, with judged: true; there `allow` lets the gate go on as if it were not listed, and no answer to that question holds the call. Absent or null: no match holds, as before.",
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
                "description": "Budget in milliseconds for everything the policy is asked about one call: a call `always_judge` lists may take two questions, and both have to fit. No answer in time denies the call, or holds it on the judged question. Below 4000: the gate hook itself has 5000 ms, and a hold still needs time to write its record."
            },
            "judged_only": {
                "type": "boolean",
                "default": false,
                "description": "Ask the policy only about the functions `always_judge` lists; every other call is decided as with no policy."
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

/// JSON Schema for a floor list (`never`, `always_ask`, `always_judge`, `needs_no_human`): function patterns in
/// the rule grammar, with no action.
fn floor_schema(description: &str) -> schemars::schema::Schema {
    serde_json::from_value(json!({
        "type": "array",
        "description": description,
        "items": {
            "type": "string",
            "minLength": 1,
            // No whitespace anywhere (`shell::exec ` would match nothing):
            // exactly the set the gate refuses (Unicode White_Space and the
            // BOM), listed outright, since validators read `\s` differently.
            "pattern": r"^[^\u0009-\u000D\u0020\u0085\u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000\uFEFF]+$",
            "not": { "pattern": FLOOR_PATTERN_REFUSED },
            "description": "Function id or glob, as in `rules` but without `!`. Prefix `<namespace>/` to match one engine namespace (`laptop/shell::*`); a bare pattern matches every namespace. Not allowed: `!`, a glob in the namespace (`*/x`), a leading or doubled `/`, the old `hub::` / `peer::` prefixes, and whitespace anywhere."
        },
        "default": [],
    }))
    .expect("floor list JSON Schema is valid")
}

fn never_schema(_gen: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
    floor_schema(
        "Functions an agent may never call on this deployment: denied in every mode (manual, auto and full), and no grant lifts it. Checked right after the human-only defense, before mode, grants, `rules` and `policy`. Wins over `always_ask`. While this list, `always_ask`, `always_judge` or `needs_no_human` is non-empty, configuration writes (`configuration::set`, `ensure`, `register`, `migrate`) are denied to agents in every mode too, so no agent rewrites this entry through them; keep anything else that can change the stored entry (its files, a shell) away from agents.\n\nA list with an invalid pattern is refused as a whole: the worker does not boot with it, and a hot reload keeps the last good configuration.",
    )
}

fn always_ask_schema(_gen: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
    floor_schema(
        "Functions a person must approve every time, besides those whose own worker says so (`metadata.needs_human`, which holds in manual and auto): held in every mode (manual, auto and full), even when a rule or the auto-mode trust list allows them. Only an `approved_always` grant for that exact function in the session lets a call through, whenever it was made (`approval::approve-always`, which a console calls when a person picks \"approve always\" on a prompt).\n\nA list with an invalid pattern is refused as a whole: the worker does not boot with it, and a hot reload keeps the last good configuration.",
    )
}

fn always_judge_schema(_gen: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
    floor_schema(
        "Functions whose arguments the `policy` judges in every mode (manual, auto and full), for a call that needs a person only sometimes: a document strangers can read, an address the model made up. `needs_approval` holds the call and `deny` denies it; no mode, trust list, allow rule or `approved_always` grant skips the question or lifts the answer. `allow` lets the gate go on as if the function were not listed, so this list never lets a call run that would not have run anyway. With no `policy`, or one that fails, answers late or answers nothing readable when it judges, the call holds.\n\nA list with an invalid pattern is refused as a whole: the worker does not boot with it, and a hot reload keeps the last good configuration.",
    )
}

/// JSON Schema for the `rules` array. It intentionally mirrors both forms
/// accepted by [`parse_rules_from_config`]: compact string shorthands and
/// structured rules with mode and argument constraints.
fn rules_schema(_gen: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
    serde_json::from_value(json!({
        "type": "array",
        "description": "Permission rules for the gate hook (first match wins). Each entry is a string or object.\n\nString shorthands: bare id/glob → allow; prefix ! → deny; no match → hold.\n\nPrefix `<namespace>/` to match one engine namespace (`laptop/shell::*`); a bare pattern matches every namespace.\n\nStructured objects: { \"function\": \"shell::*\", \"action\": \"allow\" | \"deny\", \"modes\": [\"auto\"] } — optional modes scope the rule to manual, auto, or full (omit for all modes). An allow rule with modes: [\"auto\"] and no args seeds the auto-mode trust list; one with args stays a rule, checked on every call.\n\nExamples:\n• \"state::get\" — allow reads\n• \"shell::*\" — allow any shell worker call\n• \"!approval::*\" — deny the approval decision plane (shipped default)\n• { \"function\": \"web::fetch\", \"action\": \"allow\", \"modes\": [\"auto\"] } — auto-mode trust",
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

fn needs_no_human_schema(_gen: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
    floor_schema(
        "Functions whose worker says a person must allow each call (`metadata.needs_human`), but for which you decide otherwise. The mark is ignored for them: mode, grants, `rules` and `policy` decide, as for any other function. It allows nothing by itself, and `never` and `always_ask` still win.\n\nA list with an invalid pattern is refused as a whole: the worker does not boot with it, and a hot reload keeps the last good configuration.",
    )
}

/// JSON Schema for `ask_first`, inline (no `$ref`) like `policy`.
fn ask_first_schema(_gen: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
    serde_json::from_value(json!({
        "type": "array",
        "maxItems": crate::ask_first::MOST,
        "description": "Functions the gate asks right before it would ask a person, all at the same time, so a rule of your own can answer first. Each may refuse the call; one with `may_allow` may also let it run. The strictest answer counts: deny, then needs_approval, then allow. No answer in time, or one the gate cannot read, leaves it to the person.\n\nThe gate calls each with the policy's request plus `mode` and `why` ({ function_id, namespace?, session_id, args, mode, why }, args whole, credentials replaced) and expects { decision: \"deny\" | \"needs_approval\" | \"allow\", reason?, rule_id? }, or null when it has nothing to say. An allow only answers for a call that no rule matched: it lifts neither `always_ask`, a worker's own mark, a sub-agent in another harness nor a write to this entry. It also doesn't count when a credential was replaced in what the function saw, or while any entry of this list can't be read.",
        "items": {
            "type": "object",
            "additionalProperties": false,
            "required": ["function_id"],
            "properties": {
                "function_id": {
                    "type": "string",
                    "minLength": 1,
                    "description": "Function id, called in the gate's own namespace. Not an `approval::*` function."
                },
                "may_allow": {
                    "type": "boolean",
                    "default": false,
                    "description": "Whether its allow lets a call run without you: only one of `functions`, which must then list exact function ids. It speaks for you: name only a function you trust with that."
                },
                "functions": {
                    "type": "array",
                    "items": { "type": "string", "minLength": 1 },
                    "default": [],
                    "description": "The called functions it is asked about, patterns as in `always_ask`. Empty: every call the gate would ask about."
                },
                "timeout_ms": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": crate::policy::POLICY_TIMEOUT_LIMIT_MS - 1,
                    "default": crate::policy::DEFAULT_POLICY_TIMEOUT_MS,
                    "description": "How long the gate waits for it, in milliseconds."
                }
            }
        },
        "default": [],
    }))
    .expect("ask_first JSON Schema is valid")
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
    /// per-session auto-mode trust list; one that also has `args` seeds
    /// nothing and is checked on every call.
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
    /// Function patterns whose own mark (`metadata.needs_human`) this
    /// deployment ignores: the person's word over the worker's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(schema_with = "needs_no_human_schema")]
    pub needs_no_human: Vec<String>,
    /// In mode full, heed `metadata.needs_human` as the other modes do, and
    /// also ask about a function whose worker does not say whether a person
    /// must allow its calls (missing or `false`), unless `rules` allow it,
    /// `needs_no_human` lists it, or an `approved_always` grant covers it.
    /// Default false: mode full runs all of them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ask_unmarked_in_full: bool,
    /// Function patterns the `policy` judges in every mode: its `allow` lets
    /// the ladder go on, and anything short of an answer holds the call.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(schema_with = "always_judge_schema")]
    pub always_judge: Vec<String>,
    /// Functions the gate asks right before it would ask a person
    /// ([`crate::ask_first::AskFirst`]). Each may refuse the call; one with
    /// `may_allow` may let it run. While an entry cannot be read, no allow counts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(schema_with = "ask_first_schema")]
    pub ask_first: Vec<Value>,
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
    /// The floor lists fail closed by refusal: running a bad `never` list the
    /// way a bad `rules` list runs (its deny lines only) would lift the
    /// floor, so a list with one bad pattern is refused as a whole instead.
    fn validated(self) -> Result<Self, String> {
        self.never_patterns().map_err(|e| format!("never: {e}"))?;
        self.always_ask_patterns()
            .map_err(|e| format!("always_ask: {e}"))?;
        self.needs_no_human_patterns()
            .map_err(|e| format!("needs_no_human: {e}"))?;
        self.always_judge_patterns()
            .map_err(|e| format!("always_judge: {e}"))?;
        if let Some(policy) = &self.policy {
            crate::policy::check_target(&policy.function_id, policy.timeout_ms)
                .map_err(|why| format!("policy.{why}"))?;
        }
        Ok(self)
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("WorkerConfig serializes")
    }

    /// Compile the configured `rules` into the inline permission matcher.
    /// A list that is not valid as a whole ([`Self::rules_if_valid`]: an
    /// entry the parser drops, or a list that does not compile) yields only
    /// its readable deny lines ([`Self::denies_only`]), so it allows nothing
    /// (fail-closed, never fail-open) while a typo never loosens a deny.
    pub fn permissions(&self) -> Permissions {
        self.rules_check().unwrap_or_else(|why| {
            tracing::warn!(error = %why, "approval-gate rules are not valid as a whole: only their readable deny lines run, and the list allows nothing until they are fixed");
            self.denies_only()
        })
    }

    /// What still runs of a list that is not valid as a whole: its readable
    /// `deny` lines, each that compiles, so a typo elsewhere never loosens a
    /// deny that works. Nothing allows.
    pub fn denies_only(&self) -> Permissions {
        let denies: Vec<RuleSpec> = self
            .rules
            .iter()
            .filter_map(crate::permissions::parse_rule_spec)
            .filter(|spec| match spec {
                RuleSpec::Shorthand(pattern) => pattern.starts_with('!'),
                RuleSpec::Structured { action, .. } => *action == crate::permissions::Action::Deny,
            })
            .filter(|spec| Permissions::compile(std::slice::from_ref(spec)).is_ok())
            .collect();
        Permissions::compile(&denies).unwrap_or_else(|_| Permissions::empty())
    }

    /// The compiled `rules`, or `None` when they are not valid as a whole
    /// ([`Self::rules_check`] says why) and only their deny lines run.
    pub fn rules_if_valid(&self) -> Option<Permissions> {
        self.rules_check().ok()
    }

    /// The compiled `rules`, or why they are not valid as a whole: an entry
    /// the parser drops (anything in it it cannot read: an unknown `action`,
    /// mode, key or constraint), or a list that does not compile. What a
    /// dropped line was meant to deny must not be left to the lines around it
    /// or to the policy.
    pub fn rules_check(&self) -> Result<Permissions, String> {
        let mut specs = Vec::with_capacity(self.rules.len());
        for (index, entry) in self.rules.iter().enumerate() {
            specs.push(
                // The entry itself is not quoted: it may hold an expanded secret.
                crate::permissions::parse_rule_spec(entry).ok_or_else(|| {
                    format!("rule {index} cannot be read (neither a pattern string nor an object of `function`, `action`, `rule_id`, `modes` and `args` the gate knows)")
                })?,
            );
        }
        // A compile error quotes the pattern, which may hold an expanded
        // secret: name the first rule that does not compile by its place.
        Permissions::compile(&specs).map_err(|_| {
            let index = specs
                .iter()
                .position(|spec| Permissions::compile(std::slice::from_ref(spec)).is_err())
                .map_or_else(|| "the list".to_string(), |index| format!("rule {index}"));
            format!("{index} does not compile")
        })
    }

    /// The compiled `never` list.
    pub fn never_patterns(&self) -> Result<PatternList, String> {
        PatternList::compile(&self.never)
    }

    /// The compiled `always_ask` list.
    pub fn always_ask_patterns(&self) -> Result<PatternList, String> {
        PatternList::compile(&self.always_ask)
    }

    /// The compiled `needs_no_human` list.
    pub fn needs_no_human_patterns(&self) -> Result<PatternList, String> {
        PatternList::compile_lifting(&self.needs_no_human)
    }

    /// The compiled `always_judge` list.
    pub fn always_judge_patterns(&self) -> Result<PatternList, String> {
        PatternList::compile(&self.always_judge)
    }

    /// The policy to ask about calls `always_judge` does not list, if any.
    pub fn policy_for_the_rest(&self) -> Option<&PolicyConfig> {
        self.policy.as_ref().filter(|policy| !policy.judged_only)
    }

    /// Whether the deployment decides anything an agent must not rewrite:
    /// while it does, no agent may write the configuration that holds it.
    pub fn has_floor(&self) -> bool {
        !(self.never.is_empty()
            && self.always_ask.is_empty()
            && self.always_judge.is_empty()
            && self.needs_no_human.is_empty())
    }

    /// Rule specs parsed from the configured `rules` array.
    pub fn rule_specs(&self) -> Vec<RuleSpec> {
        parse_rules_from_config(&Value::Array(self.rules.clone()))
    }

    /// Auto-mode trust globs derived from allow rules scoped to `auto` that
    /// have no `args`. None from a list that is not valid as a whole, which
    /// allows nothing.
    pub fn auto_allow_seed(&self) -> Vec<String> {
        if self.rules_check().is_err() {
            return Vec::new();
        }
        auto_allow_patterns(&self.rule_specs(), false)
    }

    /// Globs with an allow rule that has `args` and applies in auto mode, and
    /// none scoped to `auto` without: a session's stored seed for one does not
    /// count. An entry that cannot be read may be a rule with `args`, so it is
    /// taken for one.
    pub fn auto_allow_limited(&self) -> Vec<String> {
        let specs = self.rule_specs();
        let any_args = auto_allow_patterns(&specs, false);
        let unreadable = self
            .rules
            .iter()
            .filter(|entry| parse_rule_spec(entry).is_none())
            .filter_map(|entry| Some(entry.get("function")?.as_str()?.to_string()));
        auto_allow_patterns(&specs, true)
            .into_iter()
            .chain(unreadable)
            .filter(|pattern| !any_args.contains(pattern))
            .collect()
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
            needs_no_human: Vec::new(),
            ask_unmarked_in_full: false,
            always_judge: Vec::new(),
            ask_first: Vec::new(),
        }
    }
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

    /// Why a list is not valid names the rule by its place, never its
    /// content: a pattern may hold an expanded secret.
    #[test]
    fn why_a_list_is_not_valid_names_a_place_not_content() {
        let cfg = WorkerConfig {
            rules: vec![
                json!("!secrets::*"),
                json!({ "function": "net::get", "action": "allow",
                        "args": { "host": { "matches": "^sk_live_marker(" } } }),
            ],
            ..WorkerConfig::default()
        };
        let Err(why) = cfg.rules_check() else {
            panic!("the list does not compile");
        };
        assert_eq!(why, "rule 1 does not compile");
        let unreadable = WorkerConfig {
            rules: vec![json!({ "function": "x", "action": "allow", "token": "sk_live_marker" })],
            ..WorkerConfig::default()
        };
        let Err(why) = unreadable.rules_check() else {
            panic!("the entry cannot be read");
        };
        assert!(!why.contains("sk_live_marker"), "{why}");
    }

    /// An auto-mode allow with `args` holds for those arguments only, so it
    /// stays a rule. `args` null or empty is no limit.
    #[test]
    fn only_an_auto_allow_without_args_seeds_trust() {
        let limit = json!({ "cmd": { "matches": "^ls" } });
        let cfg = WorkerConfig {
            rules: vec![
                json!({ "function": "a::limited", "action": "allow", "modes": ["auto"], "args": limit }),
                json!({ "function": "b::limited", "action": "allow", "modes": ["auto", "full"], "args": limit }),
                json!({ "function": "c::any", "action": "allow", "modes": ["auto"] }),
                json!({ "function": "d::any", "action": "allow", "modes": ["auto"], "args": null }),
                json!({ "function": "e::any", "action": "allow", "modes": ["auto"], "args": {} }),
            ],
            ..WorkerConfig::default()
        };
        assert_eq!(cfg.auto_allow_seed(), ["c::any", "d::any", "e::any"]);
    }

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
            "needs_no_human",
            "ask_unmarked_in_full",
            "always_judge",
            "ask_first",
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
                judged_only: false,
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
        assert!(stored.get("needs_no_human").is_none(), "{stored}");
        assert!(stored.get("ask_unmarked_in_full").is_none(), "{stored}");
        assert!(stored.get("always_judge").is_none(), "{stored}");
        let floored = WorkerConfig {
            never: vec!["secrets::*".into()],
            always_ask: vec!["shell::*".into()],
            always_judge: vec!["web::fetch".into()],
            ..WorkerConfig::default()
        };
        let stored = floored.to_json();
        assert_eq!(stored["never"], json!(["secrets::*"]));
        assert_eq!(stored["always_ask"], json!(["shell::*"]));
        assert_eq!(stored["always_judge"], json!(["web::fetch"]));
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
            ("needs_no_human", json!(["!mail::send"])),
            ("always_judge", json!(["!web::fetch"])),
        ] {
            let err = WorkerConfig::from_json(&json!({ field: bad })).unwrap_err();
            assert!(err.starts_with(&format!("{field}: ")), "{err}");
        }
        assert!(WorkerConfig::from_json(&json!({ "never": "secrets::*" })).is_err());
        assert!(WorkerConfig::from_json(&json!({ "never": [7] })).is_err());
    }

    #[test]
    fn a_bad_rules_list_is_still_tolerated() {
        // `rules` keeps its tolerant reading: a list that is not valid runs
        // only its deny lines (none here), which is already closed.
        let cfg = WorkerConfig::from_json(&json!({ "rules": ["*/shell::exec"] })).unwrap();
        assert_eq!(cfg.permissions().rule_count(), 0);
    }

    #[test]
    fn floor_schemas_are_string_arrays() {
        let schema = WorkerConfig::json_schema();
        for field in ["never", "always_ask", "needs_no_human", "always_judge"] {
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

    /// Whitespace anywhere in a floor pattern is refused by the schema and
    /// by the gate alike, Unicode whitespace included.
    #[test]
    fn the_floor_schema_refuses_padded_patterns_as_the_gate_does() {
        let schema = WorkerConfig::json_schema();
        let unpadded = regex::Regex::new(
            schema["properties"]["never"]["items"]["pattern"]
                .as_str()
                .expect("a whitespace pattern"),
        )
        .unwrap();
        for padded in [
            "shell::exec ",
            " shell::exec",
            "shell::exec\t",
            "shell::\nexec",
            "shell::exec\u{85}",
            "\u{feff}shell::exec",
            "shell::\u{2003}exec",
            "shell::exec\u{202F}",
            "shell::exec\u{3000}",
            "shell::exec\u{1680}",
            "shell::\u{2028}exec",
        ] {
            assert!(!unpadded.is_match(padded), "{padded:?}");
            assert!(
                PatternList::compile(&[padded.to_string()]).is_err(),
                "{padded:?}"
            );
        }
        for good in ["x", "shell::exec", "laptop/shell::*"] {
            assert!(unpadded.is_match(good), "{good:?}");
        }
        // The listed set is exactly what the gate refuses, character for
        // character, so no validator's reading of `\s` can let one through.
        for c in (0..=0x10_FFFFu32).filter_map(char::from_u32) {
            let refused_by_gate = c.is_whitespace() || c == '\u{feff}';
            assert_eq!(
                !unpadded.is_match(&c.to_string()),
                refused_by_gate,
                "{:?}",
                c
            );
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
