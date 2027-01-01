use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::super::{effort::DEFAULT, tests::answered_with};
use crate::cli::sess::Sess;
use crate::cli::settings::tests::{read, worker};
use crate::cli::worker::{Worker, tests_support};

const ALL: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// Claude Code has said what these models have.
fn describe(w: &Worker) {
    let row = |id: &str, efforts: &[&str], fast: bool, off: bool| {
        json!({ "value": id, "resolvedModel": id, "displayName": id, "supportsEffort": true,
            "supportedEffortLevels": efforts, "supportsAdaptiveThinking": true,
            "supportsFastMode": fast, "supportsThinkingOff": off })
    };
    let rows = [
        row("claude-opus-5", &ALL, true, true),
        row("claude-opus-5-6", &ALL, false, false),
        row("claude-opus-4-6", &["low", "high", "max"], false, true),
    ];
    let applied = [
        ("claude-opus-5", "high", true),
        ("claude-opus-5-6", "medium", true),
        ("claude-opus-4-6", "high", false),
    ];
    answered_with(&w.config, &rows, &applied);
}

fn started_in(root: &tempfile::TempDir) -> (PathBuf, Arc<Worker>) {
    let root = root.path().canonicalize().unwrap();
    let w = worker(&root);
    describe(&w);
    (root, w)
}

fn payload(root: &Path, text: &str, model: &str, more: Value) -> Value {
    let mut payload = json!({
        "session_id": "s_ana", "turn_id": format!("t_{text}"), "harness": "claude-code",
        "cwd": root.join("acme-web").to_string_lossy(), "model": model, "provider": "claude-code",
        "message": { "role": "user", "content": [{ "type": "text", "text": text }] },
        "user_entry_id": format!("e_{text}"),
    });
    let more = more.as_object().unwrap().clone();
    payload.as_object_mut().unwrap().extend(more);
    payload
}

fn picks(picks: &[(&str, Value)]) -> Value {
    let picks: Vec<Value> = picks
        .iter()
        .map(|(id, value)| json!({ "id": id, "value": value }))
        .collect();
    json!({ "model_options": picks })
}

/// Runs a turn, and waits until its text is typed.
async fn turn(w: &Arc<Worker>, root: &Path, text: &str, model: &str, more: Value) {
    let payload = payload(root, text, model, more);
    assert_eq!(w.picks_refusal(&payload), None);
    assert_eq!(w.on_turn(payload).await, json!({ "accepted": true }));
    let deadline = Instant::now() + Duration::from_secs(15);
    while !read(root.join("out/typed")).contains(text) {
        let calls = read(root.join("out/calls"));
        assert!(Instant::now() < deadline, "{text} was not typed: {calls}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The starts of Claude Code so far.
fn starts(root: &Path) -> Vec<String> {
    let calls = read(root.join("out/calls"));
    let starts = calls.lines().filter(|l| l.starts_with("--bg"));
    starts.map(str::to_string).collect()
}

/// The conversation's settings file: Ultracode, fast mode, thinking.
fn switches(w: &Worker) -> [Value; 3] {
    let file = read(w.config.conversation_settings_file("s_ana"));
    let file: Value = serde_json::from_str(&file).unwrap();
    ["ultracode", "fastMode", "alwaysThinkingEnabled"].map(|key| file[key].clone())
}

// Prevents: a switch in the picker that never reaches Claude Code, or that
// restarts it at every message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_picks_reach_claude_code_once_and_stay() {
    let dir = tempfile::tempdir().unwrap();
    let (root, w) = started_in(&dir);
    let own = root.join("claude-config/settings.json");
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    std::fs::write(&own, r#"{"ultracode":false}"#).unwrap();
    let on = picks(&[
        ("effort", json!("max")),
        ("ultracode", json!(true)),
        ("fastMode", json!(true)),
    ]);
    turn(&w, &root, "one", "claude-opus-5", on.clone()).await;
    assert!(starts(&root)[0].contains("--model claude-opus-5 --effort max"));
    assert_eq!(switches(&w), [json!(true), json!(true), Value::Null]);

    // The same again, and a turn that says nothing of them.
    turn(&w, &root, "two", "claude-opus-5", on).await;
    turn(&w, &root, "three", "claude-opus-5", json!({})).await;
    assert_eq!(starts(&root).len(), 1);

    // A switch alone: the same session goes on, on its new settings.
    let off = picks(&[
        ("effort", json!("max")),
        ("ultracode", json!(true)),
        ("fastMode", json!(false)),
    ]);
    turn(&w, &root, "four", "claude-opus-5", off).await;
    let session = "00000001-0000-4000-8000-000000000000";
    assert_eq!(starts(&root)[1..], [format!("--bg --resume {session}")]);
    assert_eq!(switches(&w), [json!(true), json!(false), Value::Null]);

    // The worker starts again and writes the files anew.
    w.save_now().await.unwrap();
    w.stop();
    let again = Worker::new(
        iii_sdk::IIIClient::new("ws://127.0.0.1:9"),
        w.config.clone(),
    );
    tests_support::record_calls(&again);
    again.load_state().await;
    describe(&again);
    let _ = again.settings.set(json!({ "env": {} }));
    again.refresh_conversation_settings();
    assert_eq!(switches(&again), [json!(true), json!(false), Value::Null]);
    turn(&again, &root, "five", "claude-opus-5", json!({})).await;
    assert_eq!(starts(&root).len(), 2);

    // An empty list: all of them at their defaults.
    turn(&again, &root, "six", "claude-opus-5", picks(&[])).await;
    let last = starts(&root).pop().unwrap();
    assert!(!last.contains("--effort") && last.contains("--model claude-opus-5"));
    assert_eq!(switches(&again), [Value::Null, Value::Null, Value::Null]);
    assert_eq!(read(own), r#"{"ultracode":false}"#);
    again.stop();
}

// Prevents: the person's own effort variable, which wins over the flag,
// keeping a picked effort from Claude Code.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_picked_effort_empties_the_variable_that_wins_over_it() {
    let dir = tempfile::tempdir().unwrap();
    let (root, w) = started_in(&dir);
    let variable = |w: &Worker| {
        let file = read(w.config.conversation_settings_file("s_ana"));
        let file: Value = serde_json::from_str(&file).unwrap();
        file["env"]["CLAUDE_CODE_EFFORT_LEVEL"].clone()
    };
    turn(&w, &root, "one", "claude-opus-5", picks(&[])).await;
    assert_eq!(variable(&w), Value::Null);
    let low = picks(&[("effort", json!("low"))]);
    turn(&w, &root, "two", "claude-opus-5", low).await;
    assert_eq!(variable(&w), "");
    w.stop();
}

// Prevents: an older harness, which sends no `model_options`, starting
// Claude Code anew at its first turn, or losing its effort.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_harness_goes_on_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let (root, w) = started_in(&dir);
    let high = json!({ "thinking_level": "high" });
    turn(&w, &root, "one", "claude-opus-5", high.clone()).await;
    assert!(starts(&root)[0].contains("--effort high"));
    assert_eq!(switches(&w), [Value::Null, Value::Null, Value::Null]);
    turn(&w, &root, "two", "claude-opus-5", high).await;
    turn(&w, &root, "three", "claude-opus-5", json!({})).await;
    assert_eq!(starts(&root).len(), 1);
    w.stop();
}

/// What the turn of `picked` on `model` wants, and what the Chat is told.
fn wants(w: &Worker, model: &str, picked: &[(&str, Value)]) -> (crate::cli::sess::Want, String) {
    let payload = payload(Path::new("/"), "one", model, picks(picked));
    assert_eq!(w.picks_refusal(&payload), None);
    let (want, told) = w.turn_want("s_ana", &payload);
    (want, told.unwrap_or_default())
}

fn conversation(w: &Worker) {
    let ana = Sess::new("s_ana", "/w/acme-web");
    w.world().sessions.insert("s_ana".into(), ana);
}

#[tokio::test]
async fn an_option_the_model_does_not_have_is_left_out_and_told() {
    let dir = tempfile::tempdir().unwrap();
    let (_, w) = started_in(&dir);
    conversation(&w);
    let (want, told) = wants(
        &w,
        "claude-opus-5-6",
        &[("fastMode", json!(true)), ("serviceTier", json!("fast"))],
    );
    assert_eq!(want.options, Some(Default::default()));
    assert_eq!(
        told,
        "Opus 5.6 has no option \"Fast Mode\": it is ignored. Opus 5.6 has no option \"serviceTier\": it is ignored."
    );
    // Nobody described it: Claude Code decides.
    let (want, told) = wants(&w, "acme/large", &[("fastMode", json!(true))]);
    assert_eq!(want.options.unwrap().fast_mode, Some(true));
    assert_eq!(told, "");
    // Another list, not the kept one: what it leaves out is at its default.
    let (want, _) = wants(&w, "claude-opus-5", &[("thinking", json!(false))]);
    assert_eq!(want.effort.as_deref(), Some(DEFAULT));
    assert_eq!(want.options.unwrap().fast_mode, None);
}

#[tokio::test]
async fn a_wrong_value_refuses_the_turn_in_words() {
    let dir = tempfile::tempdir().unwrap();
    let (root, w) = started_in(&dir);
    for (model, id, value, why) in [
        (
            "claude-opus-5",
            "ultracode",
            json!("yes"),
            "Ultracode is on or off",
        ),
        (
            "claude-opus-5",
            "effort",
            json!("ultrathink"),
            "choose one of: low",
        ),
        (
            "claude-opus-4-6",
            "contextWindow",
            json!("500k"),
            "choose one of: 200k, 1m",
        ),
        (
            "claude-opus-4-6",
            "contextWindow",
            json!(true),
            "choose one of: 200k, 1m",
        ),
    ] {
        let payload = payload(&root, "one", model, picks(&[(id, value)]));
        let refused = w.picks_refusal(&payload).unwrap();
        assert!(refused.contains(why), "{refused}");
    }
}

#[tokio::test]
async fn the_window_goes_into_the_model_and_stays() {
    let dir = tempfile::tempdir().unwrap();
    let (root, w) = started_in(&dir);
    conversation(&w);
    let model = |picked: &[(&str, Value)]| wants(&w, "claude-opus-4-6", picked).0.model.unwrap();
    assert_eq!(model(&[]), "claude-opus-4-6");
    assert_eq!(
        model(&[("contextWindow", json!("1m"))]),
        "claude-opus-4-6[1m]"
    );
    // Named with the window, as a conversation from before has it.
    let small = [("contextWindow", json!("200k"))];
    let (want, _) = wants(&w, "claude-opus-4-6[1m]", &small);
    assert_eq!(want.model.as_deref(), Some("claude-opus-4-6"));
    let (want, _) = wants(&w, "claude-opus-4-6[1m]", &[]);
    assert_eq!(want.model.as_deref(), Some("claude-opus-4-6[1m]"));
    // A turn that says nothing keeps the last pick, even one that did not
    // reach Claude Code yet.
    let large = picks(&[("contextWindow", json!("1m"))]);
    let picked = payload(&root, "one", "claude-opus-4-6", large);
    assert!(w.keep_picks("s_ana", &picked) && !w.keep_picks("s_ana", &picked));
    let silent = payload(&root, "two", "claude-opus-4-6", json!({}));
    let (want, _) = w.turn_want("s_ana", &silent);
    assert_eq!(want.model.as_deref(), Some("claude-opus-4-6[1m]"));
    // The other models have one window.
    let (want, told) = wants(&w, "claude-opus-5", &[("contextWindow", json!("1m"))]);
    assert_eq!(want.model.as_deref(), Some("claude-opus-5"));
    assert!(told.contains("\"contextWindow\""), "{told}");
}

// Prevents: `max` coming back with the turn after an older client chose `low`.
#[tokio::test]
async fn an_older_clients_effort_stays_and_leaves_the_switches() {
    let dir = tempfile::tempdir().unwrap();
    let (root, w) = started_in(&dir);
    conversation(&w);
    let list = picks(&[("effort", json!("max")), ("fastMode", json!(true))]);
    assert!(w.keep_picks("s_ana", &payload(&root, "one", "claude-opus-5", list)));
    let older = json!({ "thinking_level": "low" });
    let older = payload(&root, "two", "claude-opus-5", older);
    // Its own turn has the switches too, which may not have reached Claude Code.
    let (want, _) = w.turn_want("s_ana", &older);
    assert_eq!(want.effort.as_deref(), Some("low"));
    assert_eq!(want.options.unwrap().fast_mode, Some(true));
    assert!(w.keep_picks("s_ana", &older));
    let silent = payload(&root, "three", "claude-opus-5", json!({}));
    assert!(!w.keep_picks("s_ana", &silent));
    let (want, _) = w.turn_want("s_ana", &silent);
    assert_eq!(want.effort.as_deref(), Some("low"));
    assert_eq!(want.options.unwrap().fast_mode, Some(true));
}

// Prevents: Opus 5 running at high while the picker says max.
#[tokio::test]
async fn an_effort_that_needs_thinking_is_lowered_aloud() {
    let dir = tempfile::tempdir().unwrap();
    let (_, w) = started_in(&dir);
    conversation(&w);
    let max = ("effort", json!("max"));
    let off = ("thinking", json!(false));
    let (want, told) = wants(&w, "claude-opus-5", &[max.clone(), off.clone()]);
    assert_eq!(want.effort.as_deref(), Some("high"));
    assert!(told.contains("without thinking"), "{told}");
    let (want, told) = wants(&w, "claude-opus-4-6", &[max, off]);
    assert_eq!((want.effort.as_deref(), told.as_str()), (Some("max"), ""));
}

// Prevents: an agent that gives its sub-agent more than it could have.
#[tokio::test]
async fn an_agents_sub_agent_gets_no_ultracode_and_no_fast_mode() {
    let dir = tempfile::tempdir().unwrap();
    let (_, w) = started_in(&dir);
    conversation(&w);
    w.with("s_ana", |s| s.delegated = true);
    let (want, told) = wants(
        &w,
        "claude-opus-5",
        &[
            ("ultracode", json!(true)),
            ("fastMode", json!(true)),
            ("thinking", json!(false)),
            ("effort", json!("low")),
        ],
    );
    let options = want.options.unwrap();
    assert_eq!((options.ultracode, options.fast_mode), (None, None));
    assert_eq!(options.thinking, Some(false));
    assert_eq!(want.effort.as_deref(), Some("low"));
    assert!(
        told.contains("sub-agent cannot turn on Ultracode"),
        "{told}"
    );
}
