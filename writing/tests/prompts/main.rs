//! The production prompts on fixed cases, written by a real model.
//!
//! Live, so ignored: `III_URL=ws://127.0.0.1:<port> III_NAMESPACE=<ns>
//! WRITING_MODEL=<provider::model> cargo test --test prompts -- --ignored
//! --nocapture`. Needs an engine with `llm-router` and a provider, and not
//! this worker. Every case is written [`RUNS`] times, and the run fails when
//! fewer than [`PASS_PERCENT`] of the texts pass all checks of their case.
//!
//! `WRITING_WITHOUT_RULES=1` leaves the editorial rules out of the prompts.
//! That run has to fail: if it passes, the cases don't notice the rules.
//!
//! The verdicts of `writing::check` have cases and a test of their own. There
//! a wrong yes always fails the run: the agent would stop too early.
mod cases;
mod verdicts;

use cases::{Case, Write};
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};
use writing::WritingConfig;
use writing::check;
use writing::check_prompt::check_prompt;
use writing::config::Rules;
use writing::draft::{self, Change};
use writing::draft_prompt::DraftPrompt;
use writing::error::WritingError;
use writing::kinds::{CHAT, Registry};
use writing::router::{COMPLETE_ID, FUNCTIONS_ID, Router};
use writing::title;
use writing::title_prompt::{MAX_TITLE_CHARS, title_prompt};

/// A model answers differently each time.
const RUNS: usize = 3;
/// Below 100, because one odd answer says little about a prompt.
const PASS_PERCENT: usize = 90;
/// The date of every message; no case depends on it.
const NOW_MS: i64 = 1_792_000_000_000;

/// The real router for the answers. The lists are fixed, so that only the
/// model under test writes and no other worker has to run.
struct Live {
    iii: IIIClient,
    without_rules: bool,
}

impl Router for Live {
    async fn call(&self, id: &str, mut payload: Value, timeout_ms: u64) -> Result<Value, Error> {
        match id {
            COMPLETE_ID => {
                if self.without_rules {
                    let prompt = payload["system_prompt"].as_str().expect("a system prompt");
                    let bare = without_rules(prompt);
                    payload["system_prompt"] = json!(bare);
                }
                Router::call(&self.iii, id, payload, timeout_ms).await
            }
            FUNCTIONS_ID => Ok(json!({ "functions": [cases::commit_kind()] })),
            _ => Ok(json!({ "providers": [], "models": [] })),
        }
    }
}

/// The prompt without what makes a text good. What stays is the task, the
/// form of the answer, and what the person or another worker says.
fn without_rules(prompt: &str) -> String {
    let is_rules = |part: &&str| {
        ["Before answering,", "Determine the title", "Rules:"]
            .iter()
            .any(|start| part.starts_with(start))
    };
    let kept: Vec<&str> = prompt.split("\n\n").filter(|p| !is_rules(p)).collect();
    kept.join("\n\n")
}

async fn write(router: &Live, model: &str, case: &Case) -> Result<String, WritingError> {
    let mut config = WritingConfig::from_json(&case.settings).expect("valid settings");
    config.model = Some(model.into());
    let call = case.call.clone();
    match case.write {
        Write::Title => {
            let written = title::write(router, &config, &title::parse(call)?, NOW_MS).await?;
            Ok(written.title)
        }
        Write::Draft => {
            let kinds = Registry::default();
            let request = draft::parse(call)?;
            let written = draft::write(router, &kinds, &config, &request, NOW_MS).await?;
            Ok(written.text)
        }
    }
}

/// The engine and the model the environment names.
fn live() -> (Live, String) {
    // No default: the usual port is somebody's own engine.
    let url = std::env::var("III_URL").expect("III_URL names the engine");
    let model = std::env::var("WRITING_MODEL").expect("WRITING_MODEL names the model");
    let router = Live {
        iii: register_worker(&url, InitOptions::default()),
        without_rules: std::env::var("WRITING_WITHOUT_RULES").is_ok_and(|v| v == "1"),
    };
    (router, model)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a live engine with router::complete and a model"]
async fn real_models_judge_the_cases() {
    let (router, model) = live();
    let config = WritingConfig {
        model: Some(model.clone()),
        ..WritingConfig::default()
    };
    let cases = verdicts::all();
    let (mut right, mut wrong_yes, mut not_written) = (0, 0, 0);
    for case in &cases {
        let request = check::parse(case.call.clone()).expect(case.id);
        for _ in 0..RUNS {
            let answer = match check::run(&router, &config, &request, NOW_MS).await {
                Ok(answer) => answer,
                Err(error @ WritingError::BadAnswer(_)) => {
                    println!("FAILED {}: {error:?}", case.id);
                    continue;
                }
                // The model never answered, which says nothing about a prompt.
                Err(error) => {
                    not_written += 1;
                    println!("NOT WRITTEN {}: {error:?}", case.id);
                    continue;
                }
            };
            let reason = answer.reason.to_lowercase();
            if !case.right.contains(&answer.met) {
                wrong_yes += usize::from(answer.met == Some(true));
                println!("FAILED {}: met is {:?}", case.id, answer.met);
            } else if case.asks.is_some_and(|asks| asks != answer.asks) {
                println!("FAILED {}: asks is {}", case.id, answer.asks);
            } else if !case.reason.is_empty() && !case.reason.iter().any(|w| reason.contains(w)) {
                println!(
                    "FAILED {}: the reason has none of {:?}",
                    case.id, case.reason
                );
            } else {
                right += 1;
            }
        }
    }
    router.iii.shutdown_async().await;

    let total = cases.len() * RUNS;
    let rules = if router.without_rules {
        "without"
    } else {
        "with"
    };
    assert_eq!(
        not_written, 0,
        "{rules} the rules, {not_written} of {total} verdicts were not written"
    );
    println!(
        "{model}, {rules} the rules: {wrong_yes} wrong yes, {right} of {total} verdicts right"
    );
    assert_eq!(wrong_yes, 0, "a goal that isn't met was called met");
    assert!(
        right * 100 >= total * PASS_PERCENT,
        "{right} of {total} verdicts right, {PASS_PERCENT} % are needed"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a live engine with router::complete and a model"]
async fn real_models_pass_the_cases() {
    let (router, model) = live();
    let cases = cases::all();
    let (mut passed, mut not_written) = (0, 0);
    for case in &cases {
        for _ in 0..RUNS {
            // Only what failed, never the text: it can be long.
            match write(&router, &model, case).await {
                Ok(text) => match case.checks.iter().find(|check| !check.holds(&text)) {
                    None => passed += 1,
                    Some(check) => println!("FAILED {}: {check:?}", case.id),
                },
                Err(error @ WritingError::BadAnswer(_)) => {
                    println!("FAILED {}: {error:?}", case.id);
                }
                // The model never answered, which says nothing about a prompt.
                Err(error) => {
                    not_written += 1;
                    println!("NOT WRITTEN {}: {error:?}", case.id);
                }
            }
        }
    }
    router.iii.shutdown_async().await;

    let total = cases.len() * RUNS;
    let rules = if router.without_rules {
        "without"
    } else {
        "with"
    };
    assert_eq!(
        not_written, 0,
        "{rules} the rules, {not_written} of {total} texts were not written"
    );
    println!("{model}, {rules} the rules: {passed} of {total} texts passed");
    assert!(
        passed * 100 >= total * PASS_PERCENT,
        "{passed} of {total} texts passed, {PASS_PERCENT} % are needed"
    );
}

#[test]
fn the_worker_takes_every_case() {
    for case in cases::all() {
        WritingConfig::from_json(&case.settings).expect(case.id);
        let taken = match case.write {
            Write::Title => title::parse(case.call).map(drop),
            Write::Draft => draft::parse(case.call).map(drop),
        };
        assert_eq!(taken, Ok(()), "{}", case.id);
    }
    for case in verdicts::all() {
        assert!(check::parse(case.call).is_ok(), "{}", case.id);
    }
}

#[test]
fn leaving_the_rules_out_keeps_the_rest() {
    let rules = Rules {
        instructions: Some("The person's own rule".into()),
        ..Rules::default()
    };
    let draft = DraftPrompt {
        label: "Commit message",
        kind: None,
        kind_template: None,
        rules: &rules,
        once: None,
        has_previous: true,
        change: Some(Change::Shorter),
    };
    for (prompt, form) in [
        (title_prompt(CHAT, &rules, MAX_TITLE_CHARS, None), "JSON"),
        (
            title_prompt(CHAT, &rules, MAX_TITLE_CHARS, Some("Old")),
            "JSON",
        ),
        (draft.system(), "<draft>"),
    ] {
        let bare = without_rules(&prompt);
        assert!(bare.contains(form), "{bare}");
        assert!(bare.ends_with("The person's own rule"), "{bare}");
        // Every editorial rule is an item of a list.
        assert!(!bare.contains("\n- ") && !bare.contains("\n1. "), "{bare}");
    }
    // A check keeps the form of the answer, and loses what makes it strict.
    let bare = without_rules(&check_prompt());
    assert!(bare.contains("JSON") && bare.contains("met is one of"));
    assert!(!bare.contains("A claim is not enough"), "{bare}");
}
