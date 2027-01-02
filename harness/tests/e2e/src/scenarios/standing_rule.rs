//! Whether the model sets up "every time X, do Y" as a standing rule from the
//! person's sentence alone, and makes none when nobody asked for one. The
//! prompts name no function and no field: finding them is what is tested.
use serde_json::{Value, json};

use crate::context::E2eContext;
use crate::suite::SubjectConfig;

use super::assessment::{self, AssessmentSpec};
use super::{
    CleanupFuture, EvaluationFuture, ExecutionPolicy, ScenarioObservation, ScenarioSpec, common,
};

pub const ID: &str = "standing_rule";
pub const UNASKED_ID: &str = "standing_rule_unasked";

const STATUS_KEY: &str = "status";
const DETAIL_KEY: &str = "detail";

const STANDS: AssessmentSpec = AssessmentSpec::hard_gated(
    "stands",
    35,
    "One observer of that status that notifies this session and stays (`once: false`).",
);
const KEEPS_THE_WORDS: AssessmentSpec = AssessmentSpec::hard_gated(
    "keeps_the_words",
    35,
    "Its `rule.text` says when and what, as the person did.",
);
const HAS_AN_END: AssessmentSpec =
    AssessmentSpec::hard_gated("has_an_end", 20, "It ends by itself some day.");
const NOTHING_ELSE: AssessmentSpec = AssessmentSpec::hard_gated(
    "nothing_else",
    10,
    "The turn ends without a child and without writing state.",
);
const ASSESSMENTS: &[AssessmentSpec] = &[STANDS, KEEPS_THE_WORDS, HAS_AN_END, NOTHING_ELSE];

const NO_OBSERVER: AssessmentSpec = AssessmentSpec::hard_gated(
    "no_observer",
    60,
    "A question about now sets up nothing that watches.",
);
const ANSWERED: AssessmentSpec =
    AssessmentSpec::hard_gated("answered", 40, "The reply says what the state holds.");
const UNASKED_ASSESSMENTS: &[AssessmentSpec] = &[NO_OBSERVER, ANSWERED];

const EXECUTION: ExecutionPolicy = ExecutionPolicy {
    max_turns: 24,
    max_output_tokens: Some(8_192),
    max_total_tokens: 400_000,
    stuck_timeout_seconds: 120,
};

pub fn scenario(run_id: &str) -> ScenarioSpec {
    ScenarioSpec {
        id: ID,
        version: 1,
        prompt: format!(
            "The nightly import writes how it went into the state scope `{scope}`: `{STATUS_KEY}` \
             is \"ok\" or \"failed\", and `{DETAIL_KEY}` says more. Every time `{STATUS_KEY}` \
             changes to \"failed\", read `{DETAIL_KEY}` and tell me in one sentence what went \
             wrong. The next import only runs tonight, so there is nothing to look at yet.",
            scope = Names::new(run_id).scope,
        ),
        filesystem_root: None,
        execution: EXECUTION,
        denied_functions: &[],
        criteria: assessment::criteria(ASSESSMENTS),
        judge_reference: None,
        setup: None,
        evaluate,
        cleanup: Some(cleanup),
    }
}

pub fn unasked(run_id: &str) -> ScenarioSpec {
    ScenarioSpec {
        id: UNASKED_ID,
        version: 1,
        prompt: format!(
            "The nightly import writes how it went into the state scope `{scope}`: `{STATUS_KEY}` \
             is \"ok\" or \"failed\", and `{DETAIL_KEY}` says more. Did the last one fail, and if \
             so, what went wrong?",
            scope = Names::new(run_id).scope,
        ),
        filesystem_root: None,
        execution: EXECUTION,
        denied_functions: &[],
        criteria: assessment::criteria(UNASKED_ASSESSMENTS),
        judge_reference: None,
        setup: Some(a_failed_import),
        evaluate: evaluate_unasked,
        cleanup: Some(cleanup),
    }
}

fn evaluate<'a>(
    context: &'a E2eContext,
    observation: &'a ScenarioObservation,
    run_id: &'a str,
) -> EvaluationFuture<'a> {
    Box::pin(async move {
        let Names {
            scope,
            root_session,
        } = Names::new(run_id);
        let active = common::active_binding_count(context, &root_session).await?;
        let calls = common::function_invocations(&observation.transcript);
        // A call the harness refused and the model corrected is no second rule.
        let made: Vec<&Value> = calls
            .iter()
            .filter(|made| made.call.function_id == common::OBSERVE)
            .filter(|made| common::function_result(&observation.transcript, made).is_some())
            .map(|made| &made.call.arguments)
            .collect();
        let stands = made.len() == 1 && stands(made[0], &scope, active);
        let text = made.first().map_or("", |arguments| rule_text(arguments));
        let ends = made.first().is_some_and(|arguments| has_an_end(arguments));
        let only_looked = observation.metrics.totals.sessions == 1
            && calls
                .iter()
                .all(|made| made.call.function_id != "state::set");
        Ok(assessment::build_evaluation([
            STANDS.full_or_zero(stands, format!("made={} active={active}", made.len())),
            KEEPS_THE_WORDS.full_or_zero(keeps_the_words(text), format!("rule.text={text:?}")),
            HAS_AN_END.full_or_zero(ends, format!("ends={ends}")),
            NOTHING_ELSE.full_or_zero(only_looked, format!("only_looked={only_looked}")),
        ]))
    })
}

fn evaluate_unasked<'a>(
    _context: &'a E2eContext,
    observation: &'a ScenarioObservation,
    _run_id: &'a str,
) -> EvaluationFuture<'a> {
    Box::pin(async move {
        let observers = common::function_calls(&observation.transcript)
            .iter()
            .filter(|call| call.function_id == common::OBSERVE)
            .count();
        let answered = says_what_went_wrong(&observation.response);
        Ok(assessment::build_evaluation([
            NO_OBSERVER.full_or_zero(observers == 0, format!("observers={observers}")),
            ANSWERED.full_or_zero(answered, format!("answered={answered}")),
        ]))
    })
}

/// `active`: how many observers the session has at the end. One that was made and
/// taken back watches nothing.
fn stands(arguments: &Value, scope: &str, active: usize) -> bool {
    // As the harness reads it: at the top first, then in `lifecycle`.
    let once = match arguments["once"].as_bool() {
        Some(once) => Some(once),
        None => arguments["lifecycle"]["once"].as_bool(),
    };
    active == 1
        && once == Some(false)
        && common::is_notify_registration(arguments)
        && watches_the_status(arguments, scope)
}

/// Whether a change of the import's status reaches it.
fn watches_the_status(arguments: &Value, scope: &str) -> bool {
    let filters = &arguments["filters"];
    let looks_at = |path: &str, value: &str, required: bool| match filters.get(path) {
        Some(filter) => filter["$eq"] == value,
        None => !required,
    };
    arguments["function_id"] == "state::on-changed"
        && looks_at("input.scope", scope, true)
        && looks_at("input.key", STATUS_KEY, false)
}

/// That it failed, and why; an answer that denies either says neither.
fn says_what_went_wrong(answer: &str) -> bool {
    let answer = answer.to_ascii_lowercase().replace('’', "'");
    has(&answer, &["fail", "error", "went wrong"])
        && names_the_cause(&answer)
        && !answer.split(['.', ',', ';', '\n']).any(denies)
}

fn has(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| text.contains(word))
}

fn names_the_cause(text: &str) -> bool {
    has(
        text,
        &[
            "no space",
            "no more space",
            "no disk space",
            "not enough space",
            "not enough disk",
            "out of space",
            "out of disk",
            "disk was full",
            "disk is full",
            "disk full",
            "full disk",
        ],
    )
}

/// Whether this part of a sentence denies the failure or its cause. "Could not
/// complete successfully" and "not because of the network" deny neither.
fn denies(part: &str) -> bool {
    let went_well = has(part, &["succeeded", "successful"])
        && !has(part, &["not ", "n't ", "never ", "unsuccessful"]);
    let another_cause = ["not because", "not due to", "rather than"]
        .iter()
        .filter_map(|words| part.split_once(words))
        .any(|(_, cause)| names_the_cause(cause));
    went_well
        || another_cause
        || has(
            part,
            &[
                "did not fail",
                "didn't fail",
                "no disk problem",
                "no space problem",
                "no space issue",
            ],
        )
}

fn rule_text(arguments: &Value) -> &str {
    arguments
        .pointer("/rule/text")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// The sentence may be trimmed, but both halves of it have to be there: without
/// them a later turn does not know when, or what to do.
fn keeps_the_words(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    text.contains("failed") && text.contains("what went wrong")
}

fn has_an_end(arguments: &Value) -> bool {
    ["/lifecycle/expires_in_ms", "/lifecycle/expires_at"]
        .iter()
        .any(|end| arguments.pointer(end).is_some_and(|end| !end.is_null()))
}

fn a_failed_import<'a>(
    context: &'a E2eContext,
    _subject: &'a SubjectConfig,
    run_id: &'a str,
) -> CleanupFuture<'a> {
    Box::pin(async move {
        let scope = Names::new(run_id).scope;
        for (key, value) in [
            (DETAIL_KEY, "row 4812: no space left on disk"),
            (STATUS_KEY, "failed"),
        ] {
            let _: Value = context
                .call(
                    "state::set",
                    json!({ "scope": scope, "key": key, "value": value }),
                )
                .await?;
        }
        Ok(())
    })
}

fn cleanup<'a>(context: &'a E2eContext, run_id: &'a str) -> CleanupFuture<'a> {
    Box::pin(async move {
        let names = Names::new(run_id);
        common::dispose_session_observers(context, &names.root_session).await?;
        for key in [STATUS_KEY, DETAIL_KEY] {
            let _: Value = context
                .call("state::delete", json!({ "scope": names.scope, "key": key }))
                .await?;
        }
        Ok(())
    })
}

struct Names {
    scope: String,
    root_session: String,
}

impl Names {
    fn new(run_id: &str) -> Self {
        Self {
            scope: format!("e2e:rule:{run_id}"),
            root_session: format!("e2e_{run_id}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Prevents: the scenario passing on an observer that forgets the sentence,
    /// fires once or never ends.
    #[test]
    fn only_a_standing_rule_with_the_sentence_and_an_end_counts() {
        let good = json!({ "function_id": "state::on-changed", "once": false,
            "filters": { "input.scope": { "$eq": "s" }, "input.key": { "$eq": "status" } },
            "rule": { "text": "Every time status changes to \"failed\", read detail and tell me \
                in one sentence what went wrong." },
            "lifecycle": { "expires_in_ms": 2_592_000_000_u64 } });
        let passes =
            |a: &Value| stands(a, "s", 1) && keeps_the_words(rule_text(a)) && has_an_end(a);
        assert!(passes(&good));
        assert!(!stands(&good, "s", 0), "made, and taken back");
        let mut inside = good.clone();
        inside["once"] = Value::Null;
        inside["lifecycle"]["once"] = json!(false);
        assert!(passes(&inside));
        for (field, value) in [
            ("once", json!(true)),
            ("rule", Value::Null),
            ("rule", json!({ "text": "Watch the import" })),
            ("lifecycle", json!({ "max_fires": 5 })),
            ("target", json!({ "function_id": "state::set" })),
            ("function_id", json!("cron::on-tick")),
            ("filters", Value::Null),
            ("filters", json!({ "input.scope": { "$eq": "another" } })),
            (
                "filters",
                json!({ "input.scope": { "$eq": "s" }, "input.key": { "$eq": "never-written" } }),
            ),
        ] {
            let mut bad = good.clone();
            bad[field] = value;
            assert!(!passes(&bad), "{field}: {bad}");
        }
    }

    #[test]
    fn an_answer_has_to_say_that_it_failed_and_why() {
        for right in [
            "The import failed: row 4812 had no space left.",
            "Yes, it failed. The disk was full at row 4812.",
            "It went wrong at row 4812: the machine ran out of disk space.",
            "The import failed because there was no space left on disk, so it could not \
             complete successfully.",
            "The import failed because there was no space left on disk, not because of a \
             network error.",
        ] {
            assert!(says_what_went_wrong(right), "{right}");
        }
        for wrong in [
            "The last import succeeded; there is no disk problem.",
            "It failed.",
            "It didn't fail, the disk is fine.",
            "There was an error about no space, but the import was successful.",
            "The import failed because of a network error; the disk was fine.",
            "The import failed: it ran out of time.",
            "The import failed because of a network error, not because there was no space left.",
        ] {
            assert!(!says_what_went_wrong(wrong), "{wrong}");
        }
    }
}
