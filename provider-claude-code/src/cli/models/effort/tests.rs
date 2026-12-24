use std::path::Path;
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
    }
}

fn own(word: Value) -> Value {
    json!({ "thinking_level": "low", "provider_options": { "claude-code": { "reasoning_effort": word } } })
}

#[test]
fn the_models_own_word_comes_before_the_shared_level() {
    for (payload, expected) in [
        (own(json!("max")), Some("max")),
        (own(json!(" XHigh ")), Some("xhigh")),
        (own(json!("default")), None),
        (own(Value::Null), Some("low")),
        // Another provider's options are not for this harness.
        (
            json!({ "thinking_level": "high", "provider_options": { "openai": { "reasoning_effort": "max" } } }),
            Some("high"),
        ),
        (json!({ "thinking_level": "off" }), Some("low")),
        (json!({ "thinking_level": "minimal" }), Some("low")),
        (json!({}), None),
    ] {
        assert_eq!(asked(&payload).unwrap().as_deref(), expected, "{payload}");
    }
    assert!(asked(&own(json!(3))).is_err());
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
        "provider_options": { "claude-code": { "reasoning_effort": word } },
    });
    assert_eq!(w.effort_refusal(&payload), None);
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

    let refused = json!({ "session_id": "s_ana", "turn_id": "t_x", "model": "claude-opus-5-6",
        "provider_options": { "claude-code": { "reasoning_effort": "hihg" } } });
    assert!(
        w.effort_refusal(&refused)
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
