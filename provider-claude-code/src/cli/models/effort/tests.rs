use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;

use super::*;
use crate::cli::settings::tests::{read, worker};
use crate::cli::worker::tests_support::notices;

fn model(efforts: &[&str]) -> Listed {
    Listed {
        id: "m".into(),
        name: "Model M".into(),
        efforts: efforts.iter().map(|e| e.to_string()).collect(),
        ..Default::default()
    }
}

fn own(word: Value) -> Value {
    json!({ "thinking_level": "low", "model_options": [{ "id": "effort", "value": word }] })
}

#[test]
fn the_models_own_word_comes_before_the_shared_level() {
    let other = json!({ "thinking_level": "low", "model_options": [{ "id": "x", "value": true }] });
    for (payload, expected) in [
        (own(json!("max")), Some("max")),
        (own(json!(" XHigh ")), Some("xhigh")),
        (own(json!("off")), Some("low")),
        // At its default: named so, or only others were picked, or none.
        (own(json!("default")), Some(DEFAULT)),
        (own(Value::Null), Some(DEFAULT)),
        (other, Some(DEFAULT)),
        (
            json!({ "thinking_level": "low", "model_options": [] }),
            Some(DEFAULT),
        ),
        // An older client: the exact word, then the shared one.
        (
            json!({ "thinking_level": "low", "reasoning_effort": "max" }),
            Some("max"),
        ),
        (json!({ "reasoning_effort": "default" }), Some(DEFAULT)),
        (json!({ "thinking_level": "high" }), Some("high")),
        (json!({ "thinking_level": "off" }), Some("low")),
        (json!({ "thinking_level": "minimal" }), Some("low")),
        // It does not say: the conversation's goes on.
        (json!({ "model_options": null }), None),
        (json!({}), None),
    ] {
        assert_eq!(asked(&payload).unwrap().as_deref(), expected, "{payload}");
    }
    assert!(asked(&own(json!(3))).is_err());
}

// Prevents: Default picked after Max, and the conversation stays on Max.
#[test]
fn default_ends_the_effort_before_it_and_a_turn_that_does_not_say_keeps_it() {
    for (want, launched, fits) in [
        (None, Some("max"), true),
        (Some(DEFAULT), Some("max"), false),
        (Some(DEFAULT), None, true),
        (Some("max"), Some("max"), true),
        (Some("low"), Some("max"), false),
        (Some("low"), None, false),
    ] {
        assert_eq!(runs_at(want, launched), fits, "{want:?} {launched:?}");
    }
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let starts = |want, kept| w.start_effort(want, kept, None);
    assert_eq!(starts(Some(DEFAULT), Some("max")), None);
    assert_eq!(starts(None, Some("max")).as_deref(), Some("max"));
    assert_eq!(starts(Some("low"), Some("max")).as_deref(), Some("low"));
    assert_eq!(starts(None, None), None);
    // It is wanted, and nothing the model lacks.
    let payload = json!({ "session_id": "s", "model_options": [] });
    let fit = w.fitted("s", &payload, None).unwrap();
    assert_eq!((fit.effort.as_deref(), fit.told), (Some(DEFAULT), None));
}

#[test]
fn an_effort_the_model_does_not_have_is_lowered_or_refused_in_words() {
    let runs = |level: &str, model: Option<&Listed>| {
        let fit = fit(level, model).unwrap();
        (fit.effort, fit.told.unwrap_or_default())
    };
    let at = |effort: &str, told: &str| (Some(effort.to_string()), told.to_string());
    let four = model(&["low", "medium", "high", "max"]);
    assert_eq!(runs("max", Some(&four)), at("max", ""));
    assert_eq!(
        runs("xhigh", Some(&four)),
        at(
            "high",
            "Model M has no \"xhigh\" effort, so it runs at \"high\"."
        )
    );
    // Nothing below it: the lowest there is.
    assert_eq!(
        runs("low", Some(&model(&["max", "high"]))).0.as_deref(),
        Some("high")
    );
    let (effort, told) = runs("high", Some(&model(&[])));
    assert_eq!(effort, None);
    assert!(told.contains("no effort to choose"), "{told}");
    // Nobody described it: Claude Code decides.
    assert_eq!(runs("max", None), at("max", ""));
    // A word Claude Code never had works once a model lists it.
    assert_eq!(
        runs("ultra", Some(&model(&["low", "ultra"]))),
        at("ultra", "")
    );
    assert_eq!(
        fit("hihg", Some(&four)).unwrap_err(),
        "Claude Code has no effort \"hihg\"; choose one of: low, medium, high, max."
    );
    assert!(
        fit("hihg", None)
            .unwrap_err()
            .ends_with("low, medium, high, xhigh, max.")
    );
}

/// Runs a turn on `name` at `word`, and waits until its text is typed.
async fn turn(w: &Arc<Worker>, root: &Path, text: &str, name: &str, word: &str) {
    let payload = json!({
        "session_id": "s_ana", "turn_id": format!("t_{text}"), "harness": "claude-code",
        "cwd": root.join("acme-web").to_string_lossy(), "model": name, "provider": "claude-code",
        "message": { "role": "user", "content": [{ "type": "text", "text": text }] },
        "user_entry_id": format!("e_{text}"),
        "model_options": [{ "id": "effort", "value": word }],
    });
    assert_eq!(w.picks_refusal(&payload), None);
    assert_eq!(w.on_turn(payload).await, json!({ "accepted": true }));
    let deadline = Instant::now() + Duration::from_secs(15);
    while !read(root.join("out/typed")).contains(text) {
        let calls = read(root.join("out/calls"));
        assert!(Instant::now() < deadline, "{text} was not typed: {calls}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The `--model` and `--effort` of the last start.
fn started(root: &Path) -> (Option<String>, Option<String>) {
    let calls = read(root.join("out/calls"));
    let last = calls
        .lines()
        .rfind(|l| l.starts_with("--bg"))
        .unwrap_or_default();
    let after = |flag: &str| {
        let mut words = last.split(' ').skip_while(|w| *w != flag);
        words.nth(1).map(str::to_string)
    };
    (after("--model"), after("--effort"))
}

// Prevents: a person who picks Max and gets another effort without a word.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_chosen_effort_is_on_the_command_line() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let w = worker(&root);
    let row = |id: &str, efforts: &[&str]| {
        json!({ "value": id, "resolvedModel": id, "displayName": id,
            "supportsEffort": true, "supportedEffortLevels": efforts })
    };
    super::super::tests::answered(
        &w.config,
        &[
            row("claude-opus-5-6", &LEVELS),
            row("claude-small-9", &["low", "high"]),
            row("claude-next-9", &["low", "warp"]),
        ],
    );
    let flags = |model: &str, effort: &str| (Some(model.to_string()), Some(effort.to_string()));

    turn(&w, &root, "one", "claude-opus-5-6", "max").await;
    assert_eq!(started(&root), flags("claude-opus-5-6", "max"));
    let told = |w: &Worker| {
        let lines = notices(w);
        lines.iter().filter(|n| n.contains("so it runs at")).count()
    };
    assert_eq!(told(&w), 0);

    // Prevents: a conversation that cannot go on after it moved away from the
    // only model that has its level.
    let warp = json!({ "session_id": "s_new", "model": "claude-small-9",
        "model_options": [{ "id": "effort", "value": "warp" }] });
    let fit = w.fitted("s_new", &warp, Some("claude-small-9")).unwrap();
    assert_eq!(fit.effort.as_deref(), Some(DEFAULT));
    assert!(fit.told.unwrap().ends_with("so it runs at its default."));

    let refused = json!({ "session_id": "s_ana", "turn_id": "t_x", "model": "claude-opus-5-6",
        "model_options": [{ "id": "effort", "value": "hihg" }] });
    assert!(
        w.picks_refusal(&refused)
            .unwrap()
            .contains("choose one of: low, medium")
    );
    w.stop();

    // A model without it runs at the next one down, and the Chat says so.
    let other = tempfile::tempdir().unwrap();
    let other = other.path().canonicalize().unwrap();
    let w = worker(&other);
    super::super::tests::answered(&w.config, &[row("claude-small-9", &["low", "high"])]);
    turn(&w, &other, "one", "claude-small-9", "max").await;
    assert_eq!(started(&other), flags("claude-small-9", "high"));
    let deadline = Instant::now() + Duration::from_secs(5);
    while told(&w) == 0 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(told(&w), 1);
    w.stop();
}
