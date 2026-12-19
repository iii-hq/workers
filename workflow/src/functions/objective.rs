//! `workflow::objective::raise`: raise the limits of an objective's budget, the
//! ledger every run that names the objective shares (MOT-6192).

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::budget::{BudgetStatus, RunBudget};
use crate::functions::Deps;

pub const RAISE_ID: &str = "workflow::objective::raise";
pub const RAISE_DESC: &str = "Raise a limit a person set: the max_total_tokens and/or \
     max_cost_usd of an objective's budget (the `objective` of workflow::start, shared by every \
     run that names it), each at least the current limit and only on a limit the objective has; \
     or its max_parallel, up or down. Returns its budget: limits, used, reserved, remaining. \
     Call it only with their word, when \
     the person asked for more; where the approval worker runs, it holds your call for their \
     approval.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RaiseRequest {
    /// The `objective` its runs named in `workflow::start`.
    pub objective: String,
    /// The new token limit, at least the current one.
    #[serde(default)]
    pub max_total_tokens: Option<u64>,
    /// The new US dollar limit, at least the current one.
    #[serde(default)]
    pub max_cost_usd: Option<f64>,
    /// The new limit of model calls in flight at once, up or down, at least 1;
    /// also on an objective created without one.
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub max_parallel: Option<u32>,
}

/// The harness checks each value against the stored limit, under the ledger's
/// lock; its refusal is relayed with the objective's name.
pub async fn handle(deps: &Deps, req: RaiseRequest) -> Result<BudgetStatus, Error> {
    let refuse = |why: String| Error::Handler(format!("{RAISE_ID}: {why}"));
    crate::budget::check_objective(&req.objective).map_err(refuse)?;
    let objective = req.objective;
    if req.max_total_tokens.is_none() && req.max_cost_usd.is_none() && req.max_parallel.is_none() {
        return Err(refuse(
            "give max_total_tokens, max_cost_usd or max_parallel".into(),
        ));
    }
    let ledger = crate::budget::raise(
        deps,
        &objective,
        req.max_total_tokens,
        req.max_cost_usd,
        req.max_parallel,
    )
    .await;
    match ledger {
        Ok(Some(ledger)) => Ok(crate::budget::status(
            &RunBudget {
                objective: Some(objective),
                ..RunBudget::default()
            },
            Some(ledger),
        )),
        Ok(None) => Err(refuse(format!(
            "no objective `{objective}`: the first workflow::start that names it with a limit \
             creates it"
        ))),
        Err(e) => Err(refuse(format!("objective `{objective}`: {e}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The approval gate decides an agent's call by the first rule that matches
    /// it, and holds it for a person when none does (`no match →
    /// needs_approval`); its rules can only allow or deny. So the entry is a
    /// comment, and no rule, nor a glob, may match the raise.
    #[test]
    fn the_raise_waits_for_a_person_under_the_repository_rules() {
        let file = include_str!("../../../iii-permissions.yaml");
        assert!(
            file.lines()
                .any(|l| l.trim_start().starts_with("# `workflow::objective::raise`")),
            "the entry that names the raise is gone"
        );
        let deciding = rules_matching(file, RAISE_ID);
        assert!(
            deciding.is_empty(),
            "{deciding:?} decide the raise: an agent's call would not wait for a person"
        );
    }

    /// The rule lines of `file` whose function pattern matches `id`: a
    /// shorthand, or a `function:` key wherever it sits in its rule.
    /// shortcut: flow-style rules (`- {function: …}`) are not read; the file has
    /// none, read it with a YAML parser if one appears.
    fn rules_matching<'a>(file: &'a str, id: &str) -> Vec<&'a str> {
        let (_, rules) = file.split_once("\nrules:\n").expect("a rules list");
        rules
            .lines()
            .filter(|line| {
                let rule = line.strip_prefix("  - ");
                let late_key = line.trim_start().strip_prefix("function: ");
                let Some(pattern) = rule
                    .map(|r| r.strip_prefix("function: ").unwrap_or(r))
                    .or(late_key)
                else {
                    return false;
                };
                let pattern = pattern.trim();
                let pattern = pattern.trim_matches('\'').trim_start_matches('!');
                let pattern = pattern.split_once('/').map_or(pattern, |(_, id)| id);
                let glob = globset::Glob::new(pattern).expect("a glob");
                glob.compile_matcher().is_match(id)
            })
            .collect()
    }

    #[test]
    fn the_pin_sees_a_rule_whatever_the_order_of_its_keys() {
        let file = [
            "version: 1",
            "rules:",
            "  - '!harness::send'",
            "  - rule_id: late-function",
            "    action: allow",
            "    function: workflow::*",
            "  - '!*/workflow::objective::*'",
            "  - function: '*'",
            "    action: deny",
            "  # - workflow::objective::raise",
            "  - shell::exec",
        ]
        .join("\n");
        assert_eq!(
            rules_matching(&file, RAISE_ID),
            [
                "    function: workflow::*",
                "  - '!*/workflow::objective::*'",
                "  - function: '*'",
            ]
        );
    }

    #[test]
    fn the_readme_says_a_resume_must_name_the_objective_and_what_lets_a_raise_through() {
        let readme = include_str!("../../README.md");
        let (_, section) = readme
            .split_once("### Objective budgets")
            .expect("the section");
        let (section, _) = section.split_once("\n## ").expect("its end");
        let section = section.split_whitespace().collect::<Vec<_>>().join(" ");
        for part in [
            "a resume (`from_run`) that omits `objective` gets a budget of its own",
            "an `approved_always` grant",
            "`always_allow` in `auto` mode",
            "a configured `policy`",
        ] {
            assert!(section.contains(part), "{part}");
        }
    }

    #[test]
    fn the_description_says_a_person_set_the_limit_and_must_agree() {
        for part in [
            "Raise a limit a person set",
            "their word",
            "approval",
            "workflow::start",
        ] {
            assert!(RAISE_DESC.contains(part), "{part}: {RAISE_DESC}");
        }
    }
}
