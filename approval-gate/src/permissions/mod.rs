//! Inline permission rule evaluation — ported from harness policy engine.
//! Rules live in the `approval-gate` configuration entry (`GateDefaults::rules`).

mod compile;
mod default_rules;
mod types;

pub use compile::{
    CompiledRule, ConstraintMatch, compile_rule, match_constraints, match_function_id,
};
pub use types::{Action, ConstraintSpec, Decision, RuleSpec};

use compile::CompileError;
use iii_renamed_functions::{goes_by, other_name};
use serde_json::Value;
use tracing::warn;

use crate::types::PermissionMode;

pub fn rule_applies_in_mode(rule: &compile::CompiledRule, mode: PermissionMode) -> bool {
    match &rule.modes {
        None => true,
        Some(modes) => modes.contains(&mode),
    }
}

/// Globs from allow rules explicitly scoped to auto mode that have no `args`:
/// they seed per-session `always_allow`. When `limited`, those with `args`
/// instead, which are checked on every call; one without `modes` applies in
/// auto mode as well, so it is among them.
pub fn auto_allow_patterns(specs: &[RuleSpec], limited: bool) -> Vec<String> {
    specs
        .iter()
        .filter_map(|spec| match spec {
            RuleSpec::Structured {
                function,
                action: Action::Allow,
                modes,
                args,
                ..
            } if args.is_empty() != limited
                && modes
                    .as_ref()
                    .map_or(limited, |modes| modes.contains(&PermissionMode::Auto)) =>
            {
                Some(function.clone())
            }
            _ => None,
        })
        .collect()
}

/// How a call to `function_id` in `namespace` was written before machines were
/// namespaces, under each name that the function has.
fn old_mesh_spellings(namespace: &str, function_id: &str) -> Vec<String> {
    let other = other_name(function_id);
    let names = [Some(function_id), other.as_deref()].into_iter().flatten();
    names.map(|name| format!("{namespace}::{name}")).collect()
}

/// Splits a rule pattern into its engine namespace and id parts:
/// `laptop/shell::*` → `(Some("laptop"), "shell::*")`. Only a non-empty prefix
/// without `:` counts, so an id that holds a `/` (`openai-codex::codex/gpt`)
/// stays whole.
pub fn split_namespace_pattern(pattern: &str) -> (Option<&str>, &str) {
    match pattern.split_once('/') {
        Some((namespace, id)) if !namespace.is_empty() && !namespace.contains(':') => {
            (Some(namespace), id)
        }
        _ => (None, pattern),
    }
}

#[derive(Debug, Clone)]
pub struct Permissions {
    rules: Vec<CompiledRule>,
}

impl Permissions {
    pub fn empty() -> Self {
        Self { rules: Vec::new() }
    }

    pub fn rule_count(&self) -> usize {
        self.rules.len()
    }

    pub fn compile(specs: &[RuleSpec]) -> Result<Self, CompileError> {
        let mut rules = Vec::with_capacity(specs.len());
        let mut seen = std::collections::HashSet::new();
        for (idx, spec) in specs.iter().enumerate() {
            let rule = compile_rule(spec, idx)?;
            if !seen.insert(rule.rule_id.clone()) {
                // By place: a shorthand's id is its pattern, which is not logged.
                warn!(rule = idx, "duplicate rule_id in approval-gate rules");
            }
            rules.push(rule);
        }
        Ok(Self { rules })
    }

    pub fn check(&self, function_id: &str, args: &Value, mode: PermissionMode) -> Decision {
        self.check_in(None, function_id, args, mode)
    }

    /// Like [`Self::check`] for a call in `namespace`. A bare rule matches
    /// every namespace; a `<namespace>/` rule matches only its own. A function
    /// with two names is refused under either if the rules refuse one of them;
    /// an allow holds only for the name it says.
    pub fn check_in(
        &self,
        namespace: Option<&str>,
        function_id: &str,
        args: &Value,
        mode: PermissionMode,
    ) -> Decision {
        self.first(namespace, function_id, Some(args), mode)
    }

    /// The first rule about the call. Without `args` nobody knows them, and the
    /// first rule that turns on them leaves the call undecided.
    fn first(
        &self,
        namespace: Option<&str>,
        function_id: &str,
        args: Option<&Value>,
        mode: PermissionMode,
    ) -> Decision {
        let mut other = other_name(function_id);
        for rule in &self.rules {
            if !rule_applies_in_mode(rule, mode) {
                continue;
            }
            let in_namespace = match (rule.namespace.as_deref(), namespace) {
                (None, _) => true,
                (Some(rule_ns), Some(ns)) => rule_ns == ns,
                // Fails closed for a call without namespace: a qualified deny matches, a qualified allow does not.
                (Some(_), None) => rule.action == Action::Deny,
            };
            let by_its_name = match_function_id(rule, function_id);
            let names_it = by_its_name
                || other
                    .as_deref()
                    .is_some_and(|id| match_function_id(rule, id));
            if !in_namespace || !names_it {
                continue;
            }
            let args = match args {
                Some(args) => args,
                None if rule.constraints.is_empty() => &Value::Null,
                None => return Decision::NeedsApproval,
            };
            let (outcome, matched) = match_constraints(args, &rule.constraints);
            if matches!(outcome, ConstraintMatch::Mismatch) {
                continue;
            }
            if !by_its_name && rule.action == Action::Allow {
                // These rules don't refuse the other name: no later deny of it counts.
                other = None;
                continue;
            }
            return match rule.action {
                Action::Allow => Decision::Allow {
                    rule_id: rule.rule_id.clone(),
                },
                Action::Deny => Decision::Deny {
                    rule_id: rule.rule_id.clone(),
                    matched_constraint: matched,
                },
            };
        }
        Decision::NeedsApproval
    }

    /// Whether a rule that could apply to a call of `function_id` in `mode`
    /// constrains its arguments: then what the rules decide depends on the
    /// arguments, and a probe's arguments cannot stand for the call's.
    /// The function's other name and the old mesh spelling of a call in another
    /// namespace count too, as [`Self::check_call`] counts them.
    pub fn turns_on_arguments(
        &self,
        namespace: Option<&str>,
        implicit: Option<&str>,
        function_id: &str,
        mode: PermissionMode,
    ) -> bool {
        let other = self.goes_by(namespace, implicit, function_id, mode);
        let about = about(namespace, implicit, other.unwrap_or(function_id), mode);
        let mut rules = self.rules.iter();
        rules.any(|rule| !rule.constraints.is_empty() && about(rule))
    }

    /// The function whose rules a call of `function_id` goes by
    /// ([`iii_renamed_functions::goes_by`]), unless one that applies in `mode`
    /// is about `function_id` alone.
    pub fn goes_by(
        &self,
        namespace: Option<&str>,
        implicit: Option<&str>,
        function_id: &str,
        mode: PermissionMode,
    ) -> Option<&'static str> {
        let other = goes_by(function_id)?;
        let about_it = about(namespace, implicit, function_id, mode);
        let about_other = about(namespace, implicit, other, mode);
        let mut rules = self.rules.iter();
        let alone = rules.any(|rule| about_it(rule) && !about_other(rule));
        (!alone).then_some(other)
    }

    /// [`Self::check_in`] for a call whose implicit namespace is `implicit`,
    /// plus the old mesh spelling of a call in another namespace. One that
    /// [`Self::goes_by`] another function gets what these rules say of that one,
    /// whose arguments nobody knows here.
    pub fn check_call(
        &self,
        namespace: Option<&str>,
        implicit: Option<&str>,
        function_id: &str,
        args: &Value,
        mode: PermissionMode,
    ) -> Decision {
        let other = self.goes_by(namespace, implicit, function_id, mode);
        let args = other.is_none().then_some(args);
        let function_id = other.unwrap_or(function_id);
        // Before machines were namespaces the hub saw this call as `<namespace>::<id>`, and only
        // a rule written for that spelling matched it. Such a deny wins over every allow, as it
        // did when it was the only rule in play.
        // shortcut: reads any other namespace as a possible old prefix, so a namespace named like
        // the head of an id is over-denied (`!shell::*` denies every call in a namespace called
        // `shell`); delete with the prefix strips, one release after the mesh release (follow-up ticket).
        if let Some(ns) = namespace.filter(|ns| Some(*ns) != implicit) {
            let old_spellings = old_mesh_spellings(ns, function_id);
            for rule in &self.rules {
                if rule.action != Action::Deny
                    || rule.namespace.is_some()
                    || !rule_applies_in_mode(rule, mode)
                    || !old_spellings.iter().any(|old| match_function_id(rule, old))
                {
                    continue;
                }
                let args = match args {
                    Some(args) => args,
                    None if rule.constraints.is_empty() => &Value::Null,
                    None => return Decision::NeedsApproval,
                };
                let (outcome, matched) = match_constraints(args, &rule.constraints);
                if outcome != ConstraintMatch::Mismatch {
                    return Decision::Deny {
                        rule_id: rule.rule_id.clone(),
                        matched_constraint: matched,
                    };
                }
            }
        }
        self.first(namespace, function_id, args, mode)
    }
}

/// Whether a rule could apply in `mode` to a call of `function_id`, whatever its
/// arguments: under the function's other name and, for a deny, the old mesh
/// spelling of a call in another namespace too.
fn about(
    namespace: Option<&str>,
    implicit: Option<&str>,
    function_id: &str,
    mode: PermissionMode,
) -> impl Fn(&CompiledRule) -> bool {
    let names = [Some(function_id.to_string()), other_name(function_id)];
    let old_spellings = namespace
        .filter(|ns| Some(*ns) != implicit)
        .map_or_else(Vec::new, |ns| old_mesh_spellings(ns, function_id));
    let fits = |rule: &CompiledRule, id: &String| match_function_id(rule, id);
    move |rule| {
        rule_applies_in_mode(rule, mode)
            && (match (rule.namespace.as_deref(), namespace) {
                (None, _) | (Some(_), None) => true,
                (Some(rule_ns), Some(ns)) => rule_ns == ns,
            } && names.iter().flatten().any(|id| fits(rule, id))
                || rule.action == Action::Deny
                    && rule.namespace.is_none()
                    && old_spellings.iter().any(|old| fits(rule, old)))
    }
}

/// Function patterns with no action, in the rule grammar (`*` globs, the
/// `<namespace>/` qualifier, the same compile errors): the `never` and
/// `always_ask` lists. Each pattern compiles as a deny rule, so a qualified
/// pattern also matches a call that names no namespace (fail closed), and a
/// bare pattern catches the old mesh spelling as a deny does.
#[derive(Debug, Clone)]
pub struct PatternList {
    rules: Permissions,
}

impl PatternList {
    /// Compile every pattern; the first bad one fails the whole list.
    pub fn compile(patterns: &[String]) -> Result<Self, String> {
        let mut rules = Vec::with_capacity(patterns.len());
        for (index, pattern) in patterns.iter().enumerate() {
            // By place, never content: a pattern may hold an expanded secret.
            // A pattern with whitespace in it would match nothing, so the
            // floor would quietly not apply. The BOM counts, as the schema
            // counts it.
            if pattern
                .chars()
                .any(|c| c.is_whitespace() || c == '\u{feff}')
            {
                return Err(format!(
                    "pattern {index} holds whitespace; write the function id alone"
                ));
            }
            if pattern.starts_with('!') {
                return Err(format!(
                    "pattern {index} takes no `!`; list the function the pattern covers"
                ));
            }
            let spec = RuleSpec::Structured {
                rule_id: None,
                function: pattern.clone(),
                action: Action::Deny,
                modes: None,
                args: Vec::new(),
            };
            rules.push(compile_rule(&spec, index).map_err(|_| {
                format!(
                    "pattern {index} is not a function id or glob, optionally after `<namespace>/`"
                )
            })?);
        }
        Ok(Self {
            rules: Permissions { rules },
        })
    }

    /// [`Self::matching`], for a list of what is asked about: where that is the
    /// function a call goes by ([`Permissions::goes_by`]), nobody is asked about
    /// the call too.
    pub fn asking(
        &self,
        namespace: Option<&str>,
        implicit: Option<&str>,
        function_id: &str,
    ) -> Option<String> {
        let mode = PermissionMode::Manual;
        let other = self.rules.goes_by(namespace, implicit, function_id, mode);
        let pattern = || self.matching(namespace, implicit, function_id);
        other.is_none().then(pattern).flatten()
    }

    /// The first pattern that covers this call, if any.
    pub fn matching(
        &self,
        namespace: Option<&str>,
        implicit: Option<&str>,
        function_id: &str,
    ) -> Option<String> {
        match self.rules.check_call(
            namespace,
            implicit,
            function_id,
            &Value::Null,
            PermissionMode::Manual,
        ) {
            Decision::Deny { rule_id, .. } => Some(rule_id),
            _ => None,
        }
    }
}

/// Parse one rule from a JSON config value.
pub fn parse_rule_spec(value: &Value) -> Option<RuleSpec> {
    if let Some(s) = value.as_str() {
        return Some(RuleSpec::Shorthand(s.to_string()));
    }
    let obj = value.as_object()?;
    // A key it does not know drops the entry, as a misspelled `args` would
    // otherwise leave an unconstrained rule.
    const KEYS: [&str; 5] = ["function", "action", "rule_id", "modes", "args"];
    if obj.keys().any(|key| !KEYS.contains(&key.as_str())) {
        return None;
    }
    let function = obj.get("function")?.as_str()?.to_string();
    let action = match obj.get("action")?.as_str()? {
        "allow" => Action::Allow,
        "deny" => Action::Deny,
        _ => return None,
    };
    let rule_id = match obj.get("rule_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => Some(id.clone()),
        Some(_) => return None,
    };
    // Strict: a part that does not read (an unknown mode, `modes` that is
    // not a list, a constraint of an unknown kind) drops the whole entry,
    // which makes the list invalid, rather than changing what it means.
    let modes = match obj.get("modes") {
        None | Some(Value::Null) => None,
        Some(Value::Array(items)) => Some(
            items
                .iter()
                .map(|item| match item.as_str()? {
                    "manual" => Some(PermissionMode::Manual),
                    "auto" => Some(PermissionMode::Auto),
                    "full" => Some(PermissionMode::Full),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?,
        ),
        Some(_) => return None,
    };
    let args = match obj.get("args") {
        None | Some(Value::Null) => Default::default(),
        Some(Value::Object(map)) => map
            .iter()
            .map(|(field, c)| parse_constraint(c).map(|spec| (field.clone(), spec)))
            .collect::<Option<_>>()?,
        Some(_) => return None,
    };
    Some(RuleSpec::Structured {
        rule_id,
        function,
        action,
        modes,
        args,
    })
}

fn parse_constraint(value: &Value) -> Option<ConstraintSpec> {
    // Exactly one kind, and nothing else beside it.
    let obj = value.as_object()?;
    if obj.len() != 1 {
        return None;
    }
    if let Some(v) = obj.get("equals") {
        return Some(ConstraintSpec::Equals(v.clone()));
    }
    if let Some(s) = obj.get("matches").and_then(Value::as_str) {
        return Some(ConstraintSpec::Matches(s.to_string()));
    }
    None
}

pub fn parse_rules_from_config(value: &Value) -> Vec<RuleSpec> {
    let Some(arr) = value.as_array() else {
        return Vec::new();
    };
    arr.iter().filter_map(parse_rule_spec).collect()
}

pub fn default_rule_specs() -> Vec<RuleSpec> {
    default_rules::default_rule_strings()
        .into_iter()
        .map(|s| RuleSpec::Shorthand(s.to_string()))
        .collect()
}

pub fn default_permissions() -> Permissions {
    Permissions::compile(&default_rule_specs()).expect("built-in rules compile")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn kind(rules: &[&str], fid: &str, args: Value) -> Decision {
        let specs: Vec<RuleSpec> = rules
            .iter()
            .map(|s| RuleSpec::Shorthand((*s).to_string()))
            .collect();
        Permissions::compile(&specs)
            .unwrap()
            .check(fid, &args, PermissionMode::Manual)
    }

    #[test]
    fn empty_permissions_gates_every_call() {
        assert!(matches!(
            Permissions::empty().check("shell::exec", &json!({}), PermissionMode::Manual),
            Decision::NeedsApproval
        ));
    }

    #[test]
    fn bare_string_allow() {
        let d = kind(&["shell::fs::ls"], "shell::fs::ls", json!({}));
        assert_eq!(
            d,
            Decision::Allow {
                rule_id: "shell::fs::ls".into()
            }
        );
    }

    #[test]
    fn deny_shorthand() {
        assert!(matches!(
            kind(&["!state::set"], "state::set", json!({})),
            Decision::Deny { .. }
        ));
    }

    #[test]
    fn catch_all_star_allows() {
        let d = kind(&["*"], "shell::exec", json!({ "command": "rm -rf /" }));
        assert_eq!(
            d,
            Decision::Allow {
                rule_id: "*".into()
            }
        );
    }

    #[test]
    fn catch_all_after_deny_still_denies() {
        assert!(matches!(
            kind(&["!state::set", "*"], "state::set", json!({})),
            Decision::Deny { .. }
        ));
        assert!(matches!(
            kind(&["!state::set", "*"], "shell::exec", json!({})),
            Decision::Allow { .. }
        ));
    }

    #[test]
    fn glob_provider_needs_approval_by_default() {
        assert!(matches!(
            default_permissions().check(
                "provider::anthropic::chat",
                &json!({}),
                PermissionMode::Manual
            ),
            Decision::NeedsApproval
        ));
    }

    #[test]
    fn web_fetch_needs_approval_by_default() {
        assert!(matches!(
            default_permissions().check("web::fetch", &json!({}), PermissionMode::Manual),
            Decision::NeedsApproval
        ));
    }

    #[test]
    fn unknown_function_needs_approval() {
        assert!(matches!(
            default_permissions().check("shell::run", &json!({}), PermissionMode::Manual),
            Decision::NeedsApproval
        ));
    }

    #[test]
    fn structured_equals_constraint() {
        let specs = vec![RuleSpec::Structured {
            rule_id: None,
            function: "f".into(),
            action: Action::Allow,
            modes: None,
            args: vec![("n".into(), ConstraintSpec::Equals(json!(0)))],
        }];
        let p = Permissions::compile(&specs).unwrap();
        assert!(matches!(
            p.check("f", &json!({ "n": 0 }), PermissionMode::Manual),
            Decision::Allow { .. }
        ));
        assert!(matches!(
            p.check("f", &json!({ "n": "0" }), PermissionMode::Manual),
            Decision::NeedsApproval
        ));
    }

    #[test]
    fn an_empty_bare_allow_compiles_as_before_and_an_empty_qualified_id_is_an_error() {
        assert!(compile_rule(&RuleSpec::Shorthand(String::new()), 0).is_ok());
        for raw in ["laptop/", "!laptop/", "!"] {
            assert!(
                compile_rule(&RuleSpec::Shorthand(raw.into()), 0).is_err(),
                "{raw}"
            );
        }
        let structured = |function: &str| RuleSpec::Structured {
            rule_id: None,
            function: function.into(),
            action: Action::Allow,
            modes: None,
            args: Default::default(),
        };
        assert!(compile_rule(&structured("laptop/"), 0).is_err());
    }

    #[test]
    fn a_glob_in_the_namespace_qualifier_is_an_error() {
        let structured = RuleSpec::Structured {
            rule_id: None,
            function: "lap*/shell::*".into(),
            action: Action::Allow,
            modes: None,
            args: Default::default(),
        };
        for spec in [
            RuleSpec::Shorthand("!*/shell::exec".into()),
            RuleSpec::Shorthand("*/state::get".into()),
            structured,
        ] {
            let err = compile_rule(&spec, 0).unwrap_err().to_string();
            assert!(
                err.contains("namespace qualifier must be a plain namespace")
                    && err.contains("; a bare pattern already matches every namespace"),
                "{err}"
            );
        }
    }

    #[test]
    fn an_empty_namespace_qualifier_is_an_error() {
        let structured = RuleSpec::Structured {
            rule_id: None,
            function: "/shell::exec".into(),
            action: Action::Deny,
            modes: None,
            args: Default::default(),
        };
        for spec in [
            RuleSpec::Shorthand("!/shell::exec".into()),
            RuleSpec::Shorthand("/shell::exec".into()),
            structured,
        ] {
            let err = compile_rule(&spec, 0).unwrap_err().to_string();
            assert!(
                err.contains(
                    "namespace qualifier must be a plain namespace, got \"\"; drop the leading `/`"
                ),
                "{err}"
            );
        }
        assert!(compile_rule(&RuleSpec::Shorthand(String::new()), 0).is_ok());
        assert!(compile_rule(&RuleSpec::Shorthand("openai-codex::codex/gpt".into()), 0).is_ok());
    }

    #[test]
    fn a_doubled_slash_after_a_namespace_qualifier_is_an_error() {
        let structured = RuleSpec::Structured {
            rule_id: None,
            function: "laptop//shell::exec".into(),
            action: Action::Deny,
            modes: None,
            args: Default::default(),
        };
        for spec in [
            RuleSpec::Shorthand("!laptop//shell::exec".into()),
            RuleSpec::Shorthand("laptop//shell::exec".into()),
            structured,
        ] {
            let err = compile_rule(&spec, 0).unwrap_err().to_string();
            assert!(
                err.contains(
                    "got \"laptop//\"; put a single `/` between the namespace and the function id"
                ),
                "{err}"
            );
        }
        assert!(
            compile_rule(
                &RuleSpec::Shorthand("laptop/openai-codex::codex/gpt".into()),
                0
            )
            .is_ok()
        );
    }

    #[test]
    fn split_namespace_pattern_takes_a_plain_prefix_before_the_first_slash() {
        assert_eq!(
            split_namespace_pattern("laptop/shell::*"),
            (Some("laptop"), "shell::*")
        );
        assert_eq!(split_namespace_pattern("shell::*"), (None, "shell::*"));
        assert_eq!(
            split_namespace_pattern("openai-codex::codex/gpt"),
            (None, "openai-codex::codex/gpt")
        );
        assert_eq!(
            split_namespace_pattern("/shell::exec"),
            (None, "/shell::exec")
        );
    }

    #[test]
    fn bare_rule_matches_every_namespace_and_qualified_rule_only_its_own() {
        let p = Permissions::compile(&[
            RuleSpec::Shorthand("laptop/shell::*".into()),
            RuleSpec::Shorthand("state::get".into()),
        ])
        .unwrap();
        let m = PermissionMode::Manual;
        for ns in [None, Some("default"), Some("laptop")] {
            assert!(matches!(
                p.check_in(ns, "state::get", &json!({}), m),
                Decision::Allow { .. }
            ));
        }
        assert_eq!(
            p.check_in(Some("laptop"), "shell::exec", &json!({}), m),
            Decision::Allow {
                rule_id: "laptop/shell::*".into()
            }
        );
        assert_eq!(
            p.check_in(Some("desktop"), "shell::exec", &json!({}), m),
            Decision::NeedsApproval
        );
    }

    #[test]
    fn qualified_rules_fail_closed_for_a_call_without_namespace() {
        // old harness
        let p = Permissions::compile(&[
            RuleSpec::Shorthand("!laptop/shell::exec".into()),
            RuleSpec::Shorthand("laptop/state::get".into()),
        ])
        .unwrap();
        assert!(matches!(
            p.check_in(None, "shell::exec", &json!({}), PermissionMode::Manual),
            Decision::Deny { .. }
        ));
        assert_eq!(
            p.check_in(None, "state::get", &json!({}), PermissionMode::Manual),
            Decision::NeedsApproval
        );
    }

    #[test]
    fn a_qualifier_without_an_id_does_not_compile() {
        for (spec, message) in [
            (
                RuleSpec::Shorthand("!laptop/".into()),
                "deny shorthand must be !<function_id>",
            ),
            (
                RuleSpec::Shorthand("laptop/".into()),
                "allow shorthand must be <function_id>",
            ),
            (
                RuleSpec::Structured {
                    rule_id: None,
                    function: "laptop/".into(),
                    action: Action::Allow,
                    modes: None,
                    args: Vec::new(),
                },
                "function is required",
            ),
        ] {
            let err = Permissions::compile(&[spec]).unwrap_err().to_string();
            assert!(err.contains(message), "{err}");
        }
    }

    #[test]
    fn a_rule_in_an_old_mesh_form_is_an_error_that_names_the_new_form() {
        for rule in [
            "!peer::laptop::shell::exec",
            "hub::shell::exec",
            "!peer::*",
            "!hub::*",
            "desk/peer::laptop::x",
        ] {
            let err = Permissions::compile(&[RuleSpec::Shorthand(rule.into())])
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("<namespace>/<function id>") && err.contains("laptop/shell::exec"),
                "{rule}: {err}"
            );
        }
        let structured: Vec<RuleSpec> = parse_rules_from_config(
            &json!([{ "function": "peer::laptop::coder::*", "action": "deny" }]),
        );
        assert!(Permissions::compile(&structured).is_err());
        // Ids that only contain the words compile.
        Permissions::compile(&[
            RuleSpec::Shorthand("github::peer::list".into()),
            RuleSpec::Shorthand("hubspot::sync".into()),
        ])
        .unwrap();
    }

    #[test]
    fn a_deny_in_the_old_mesh_spelling_still_denies_in_another_namespace() {
        let rules = |rules: &[&str]| {
            Permissions::compile(
                &rules
                    .iter()
                    .map(|r| RuleSpec::Shorthand((*r).into()))
                    .collect::<Vec<_>>(),
            )
            .unwrap()
        };
        // The bare allow is listed first: before namespaces it never matched `laptop::shell::exec`.
        let p = rules(&[
            "shell::*",
            "!laptop::shell::exec",
            "!desk::*",
            "!*::shell::pty::*",
        ]);
        let gate = |ns: &str, id: &str| {
            p.check_call(
                Some(ns),
                Some("proj"),
                id,
                &json!({}),
                PermissionMode::Manual,
            )
        };
        for (ns, id) in [
            ("laptop", "shell::exec"),
            ("desk", "shell::exec"),
            ("laptop", "shell::pty::open"),
        ] {
            assert!(matches!(gate(ns, id), Decision::Deny { .. }), "{ns} {id}");
        }
        // The implicit namespace reads the rules as written.
        assert!(matches!(
            gate("proj", "shell::exec"),
            Decision::Allow { .. }
        ));
        assert!(matches!(
            gate("proj", "shell::pty::open"),
            Decision::Allow { .. }
        ));
        // A harness that names no namespace: as written too.
        assert!(matches!(
            p.check_call(
                None,
                None,
                "shell::exec",
                &json!({}),
                PermissionMode::Manual
            ),
            Decision::Allow { .. }
        ));
        // An allow in the old spelling grants nothing.
        let allow = rules(&["laptop::coder::read-file"]);
        assert!(matches!(
            allow.check_call(
                Some("laptop"),
                Some("proj"),
                "coder::read-file",
                &json!({}),
                PermissionMode::Manual
            ),
            Decision::NeedsApproval
        ));
    }

    /// `home::apply` is `cockpit::dashboard::apply` now, and answers under both.
    #[test]
    fn a_deny_holds_under_both_names_of_a_function_and_an_allow_under_its_own() {
        let decided = |list: Value, id: &str, args: Value| {
            let rules = Permissions::compile(&parse_rules_from_config(&list)).unwrap();
            rules.check_call(None, None, id, &args, PermissionMode::Manual)
        };
        let denied =
            |list: Value, id: &str| matches!(decided(list, id, json!({})), Decision::Deny { .. });
        let (now, before) = ("cockpit::dashboard::apply", "home::apply");
        for id in [now, before] {
            for rule in [
                "!home::apply",
                "!home::*",
                "!cockpit::dashboard::*",
                "!cockpit::*",
            ] {
                assert!(denied(json!([rule]), id), "{rule} {id}");
            }
            // The first rule that speaks of the call decides, as for any other.
            assert!(denied(json!(["!home::apply", "cockpit::*", "home::*"]), id));
        }
        assert!(!denied(json!(["cockpit::*", "!home::apply"]), now));
        for (rule, id) in [(before, now), (now, before), ("home::*", now)] {
            let held = decided(json!([rule]), id, json!({}));
            assert_eq!(held, Decision::NeedsApproval, "{rule} {id}");
        }
        // A deny that an allow shadows refuses nothing, under either name.
        let shadowed = json!(["home::apply", "!home::*"]);
        assert_eq!(
            decided(shadowed.clone(), now, json!({})),
            Decision::NeedsApproval
        );
        assert!(denied(shadowed, "cockpit::dashboard::undo"));
        // With its conditions.
        let some = json!([{ "function": before, "action": "deny", "args": { "view": { "equals": "Today" } } }]);
        let today = decided(some.clone(), now, json!({ "view": "Today" }));
        assert!(matches!(today, Decision::Deny { .. }));
        let other = decided(some.clone(), now, json!({ "view": "Sale" }));
        assert_eq!(other, Decision::NeedsApproval);
        let some = Permissions::compile(&parse_rules_from_config(&some)).unwrap();
        assert!(some.turns_on_arguments(None, None, now, PermissionMode::Manual));
        // In another namespace, in either spelling.
        for rule in ["!laptop/home::apply", "!laptop::home::apply"] {
            let rules = Permissions::compile(&[RuleSpec::Shorthand(rule.into())]).unwrap();
            let there = |ns| {
                rules.check_call(
                    Some(ns),
                    Some("proj"),
                    now,
                    &json!({}),
                    PermissionMode::Manual,
                )
            };
            assert!(matches!(there("laptop"), Decision::Deny { .. }), "{rule}");
            assert_eq!(there("desk"), Decision::NeedsApproval, "{rule}");
        }
    }

    #[test]
    fn never_and_always_ask_hold_under_both_names_of_a_function() {
        let list = patterns(&["home::apply", "home::context::*"]).unwrap();
        let hit = |id: &str| list.matching(None, None, id);
        assert_eq!(hit("cockpit::dashboard::apply"), Some("home::apply".into()));
        assert_eq!(
            hit("cockpit::context::set"),
            Some("home::context::*".into())
        );
        assert_eq!(hit("cockpit::dashboard::look"), None);
    }

    fn patterns(list: &[&str]) -> Result<PatternList, String> {
        PatternList::compile(&list.iter().map(|p| (*p).to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_pattern_list_matches_like_a_deny_rule() {
        let list = patterns(&["secrets::*", "laptop/shell::*", "state::set"]).unwrap();
        let m = |ns: Option<&str>, id: &str| list.matching(ns, ns, id);
        assert_eq!(
            m(Some("default"), "secrets::get"),
            Some("secrets::*".into())
        );
        assert_eq!(m(None, "state::set"), Some("state::set".into()));
        assert_eq!(m(Some("default"), "state::get"), None);
        // A qualified pattern covers its own namespace only…
        assert_eq!(
            m(Some("laptop"), "shell::exec"),
            Some("laptop/shell::*".into())
        );
        assert_eq!(m(Some("desktop"), "shell::exec"), None);
        // …and, failing closed, a call that names no namespace.
        assert_eq!(m(None, "shell::exec"), Some("laptop/shell::*".into()));
    }

    /// What the rules decide turns on the arguments when a constrained line
    /// could apply, in the call's own spelling or, for a deny, the old mesh
    /// spelling of a call in another namespace; not when only lines on the
    /// function alone apply.
    #[test]
    fn rules_turn_on_arguments_in_either_spelling() {
        let rules = |list: serde_json::Value| {
            Permissions::compile(&parse_rules_from_config(&list)).unwrap()
        };
        let mode = PermissionMode::Manual;
        let constrained = rules(json!([
            { "function": "compose::add", "action": "deny", "args": { "w": { "equals": "x" } } }
        ]));
        assert!(constrained.turns_on_arguments(None, None, "compose::add", mode));
        let old_spelling = rules(json!([
            { "function": "laptop::compose::add", "action": "deny", "args": { "w": { "equals": "x" } } }
        ]));
        assert!(old_spelling.turns_on_arguments(
            Some("laptop"),
            Some("default"),
            "compose::add",
            mode
        ));
        assert!(!old_spelling.turns_on_arguments(None, None, "compose::add", mode));
        let plain = rules(json!(["compose::add", "!compose::remove"]));
        assert!(!plain.turns_on_arguments(None, None, "compose::add", mode));
    }

    #[test]
    fn a_pattern_list_refuses_what_a_rule_list_refuses_and_a_bang() {
        // Named by place with a fixed explanation, never quoted: a pattern
        // may hold an expanded secret.
        for (bad, message) in [
            ("*/shell::exec", "is not a function id or glob"),
            ("/shell::exec", "is not a function id or glob"),
            ("laptop//shell::exec", "is not a function id or glob"),
            ("peer::laptop::shell::exec", "is not a function id or glob"),
            ("", "is not a function id or glob"),
            ("laptop/", "is not a function id or glob"),
            ("!shell::*", "takes no `!`"),
            ("shell::exec ", "holds whitespace"),
            (" shell::exec", "holds whitespace"),
        ] {
            let err = patterns(&["state::get", bad]).unwrap_err();
            assert!(err.starts_with("pattern 1 "), "{bad:?}: {err}");
            assert!(err.contains(message), "{bad:?}: {err}");
            assert!(bad.is_empty() || !err.contains(bad), "{bad:?}: {err}");
        }
        assert_eq!(patterns(&[]).unwrap().matching(None, None, "x::y"), None);
    }

    #[test]
    fn structured_rule_splits_function_and_keeps_the_qualifier_in_rule_id() {
        let p = Permissions::compile(&[RuleSpec::Structured {
            rule_id: None,
            function: "laptop/web::*".into(),
            action: Action::Deny,
            modes: None,
            args: Vec::new(),
        }])
        .unwrap();
        assert!(matches!(
            p.check_in(Some("laptop"), "web::fetch", &json!({}), PermissionMode::Manual),
            Decision::Deny { rule_id, .. } if rule_id == "laptop/web::*"
        ));
        assert_eq!(
            p.check_in(
                Some("desktop"),
                "web::fetch",
                &json!({}),
                PermissionMode::Manual
            ),
            Decision::NeedsApproval
        );
    }
}
