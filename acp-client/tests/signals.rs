#![cfg(feature = "test-fixtures")]
//! What the agent says about the conversation beside its reply: a
//! compaction, and why a turn ended early. Each is one notice line.

mod support;

use std::time::Duration;

use acp_client::runtime::RunTimings;
use serde_json::{Value, json};
#[cfg(unix)]
use support::fake_agent::as_program;
use support::{Started, boot, eventually, fast_run, wants_v2};

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

fn compaction(id: &str, status: &str, error: Option<&str>) -> Value {
    let mut update =
        json!({"sessionUpdate": "compaction_update", "compactionId": id, "status": status});
    if let Some(error) = error {
        update["error"] = json!(error);
    }
    update
}

fn entry(s: &Started, id: &str) -> Option<Value> {
    s.host.transcript("s1").into_iter().find(|e| e["id"] == id)
}

fn ids(s: &Started) -> Vec<String> {
    let entries = s.host.transcript("s1").into_iter();
    entries
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect()
}

/// The `session::append` calls for `entry_id`: a notice is written once.
fn appends(s: &Started, entry_id: &str) -> usize {
    let calls = s.host.calls().into_iter();
    calls
        .filter(|(id, p)| id == "session::append" && p["entry_id"] == entry_id)
        .count()
}

async fn run_turn(s: &Started, turn: &str) -> Value {
    s.turn("s1", turn, json!({})).await.unwrap();
    s.completed("s1", turn).await
}

const COMPACTED: &str = "The agent compacted the conversation.";

#[tokio::test]
async fn a_compaction_in_a_turn_is_one_notice_when_it_ends_and_not_an_empty_turn() {
    let summary = json!({"sessionUpdate": "compaction_summary_chunk", "compactionId": "c1",
        "content": {"type": "text", "text": "Summary"}});
    let updates = [
        compaction("c1", "in_progress", None),
        summary,
        compaction("c1", "completed", None),
        compaction("c1", "completed", None),
    ];
    let s = boot(
        json!({"prompts": [{"updates": updates}]}),
        json!({}),
        fast_run(),
    )
    .await;
    assert_eq!(run_turn(&s, "t1").await["status"], "completed");
    assert_eq!(ids(&s), ["e_t1_compaction_c1"]);
    assert_eq!(
        entry(&s, "e_t1_compaction_c1").unwrap()["custom"],
        json!({"custom_type": "notice", "data": {"reason": "compaction", "message": COMPACTED, "tone": "info"}})
    );
    assert_eq!(appends(&s, "e_t1_compaction_c1"), 1);
}

#[tokio::test]
async fn a_compaction_that_fails_between_turns_says_the_error_it_gave_earlier() {
    let later = [
        compaction("c2", "in_progress", Some("context too large")),
        compaction("c2", "failed", None),
    ];
    let script =
        json!({"prompts": [{"updates": [msg("ok")], "later_delay_ms": 50, "later": later}]});
    let s = boot(script, json!({}), fast_run()).await;
    assert_eq!(run_turn(&s, "t1").await["status"], "completed");
    eventually("the notice between turns", || async {
        entry(&s, "e_t1_after_compaction_c2").is_some()
    })
    .await;
    assert_eq!(
        entry(&s, "e_t1_after_compaction_c2").unwrap()["custom"]["data"],
        json!({"reason": "compaction", "tone": "warn",
               "message": "The agent could not compact the conversation: context too large."})
    );
}

// Prevents: a compaction that begins in a turn and ends after it, or the other way round, losing
// its error or getting a second line.
#[tokio::test]
async fn a_compaction_goes_on_across_the_ends_of_turns() {
    let script = json!({"prompts": [
        {
            "updates": [compaction("c1", "in_progress", Some("context too large")), msg("one")],
            "later_delay_ms": 50,
            "later": [
                compaction("c1", "failed", None),
                compaction("c2", "in_progress", Some("no summary")),
                msg("later"),
            ],
        },
        {"updates": [compaction("c1", "failed", None), compaction("c2", "failed", None), msg("two")]},
    ]});
    let s = boot(script, json!({}), fast_run()).await;
    assert_eq!(run_turn(&s, "t1").await["status"], "completed");
    eventually("what the agent says between turns", || async {
        ids(&s).iter().any(|id| id == "e_t1_after_1_assistant")
    })
    .await;
    assert_eq!(run_turn(&s, "t2").await["status"], "completed");
    let entries = s.host.transcript("s1").into_iter();
    let notices: Vec<(String, String)> = entries
        .filter(|e| e["custom"]["data"]["reason"] == "compaction")
        .map(|e| (e["id"].clone(), e["custom"]["data"]["message"].clone()))
        .map(|(id, text)| (id.as_str().unwrap().into(), text.as_str().unwrap().into()))
        .collect();
    let failed = |why: &str| format!("The agent could not compact the conversation: {why}.");
    assert_eq!(
        notices,
        [
            (
                "e_t1_after_compaction_c1".into(),
                failed("context too large")
            ),
            ("e_t2_compaction_c2".into(), failed("no summary")),
        ]
    );
}

#[tokio::test]
async fn a_v2_compaction_is_a_notice_too() {
    let updates = [compaction("c1", "failed", None), msg("ok")];
    let script = json!({"protocol": 2, "prompts": [{"updates": updates}]});
    let s = boot(script, wants_v2(), fast_run()).await;
    assert_eq!(run_turn(&s, "t1").await["status"], "completed");
    assert_eq!(
        entry(&s, "e_t1_compaction_c1").expect("the notice")["custom"]["data"],
        json!({"reason": "compaction", "tone": "warn",
               "message": "The agent could not compact the conversation."})
    );
}

#[tokio::test]
async fn a_compaction_the_agent_replays_on_resume_is_not_written_again() {
    let run = RunTimings {
        idle: Some(Duration::from_millis(300)),
        ..fast_run()
    };
    let script =
        json!({"prompts": [{"updates": [compaction("c1", "completed", None), msg("ok")]}]});
    let s = boot(script, json!({}), run).await;
    assert_eq!(run_turn(&s, "t1").await["status"], "completed");
    eventually("the idle stop", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;
    s.agent
        .rewrite(json!({"prompts": [{"updates": [msg("ok")]}],
        "before": {"session/resume": [compaction("c1", "completed", None)]}}));
    assert_eq!(run_turn(&s, "t2").await["status"], "completed");
    assert!(s.methods().iter().any(|m| m == "session/resume"));
    let compactions: Vec<String> = ids(&s)
        .into_iter()
        .filter(|id| id.contains("compaction"))
        .collect();
    assert_eq!(compactions, ["e_t1_compaction_c1"]);
}

fn early(reason: &str) -> Option<&'static str> {
    match reason {
        "refusal" => Some(
            "The agent refused this request. It may not remember this message in the next turn.",
        ),
        "max_tokens" => Some("The agent stopped: its reply reached the token limit."),
        "max_turn_requests" => {
            Some("The agent stopped: it reached its limit of model requests for one turn.")
        }
        _ => None,
    }
}

/// The turn's notices, as `(entry id, data)`.
fn notices(s: &Started, turn: &str) -> Vec<(String, Value)> {
    let prefix = format!("e_{turn}_");
    let entries = s.host.transcript("s1").into_iter();
    entries
        .filter(|e| e["custom"]["custom_type"] == "notice")
        .map(|e| {
            (
                e["id"].as_str().unwrap().to_string(),
                e["custom"]["data"].clone(),
            )
        })
        .filter(|(id, _)| id.starts_with(&prefix))
        .collect()
}

// Prevents: a refusal or a limit that ends the turn reading as a normal end, or as an empty turn.
#[tokio::test]
async fn a_turn_the_agent_ended_early_says_why_once() {
    let reasons = ["refusal", "max_tokens", "max_turn_requests", "end_turn"];
    // A refusal that said nothing, and limits after some text.
    let steps: Vec<Value> = reasons
        .iter()
        .map(|r| {
            let updates = if *r == "refusal" {
                vec![]
            } else {
                vec![msg("part")]
            };
            json!({"updates": updates, "stop_reason": r})
        })
        .collect();
    let s = boot(json!({"prompts": steps}), json!({}), fast_run()).await;
    for (i, reason) in reasons.iter().enumerate() {
        let turn = format!("t{i}");
        assert_eq!(run_turn(&s, &turn).await["status"], "completed", "{reason}");
        let expected: Vec<(String, Value)> = early(reason)
            .map(|message| {
                let data = json!({"reason": reason, "message": message, "tone": "warn"});
                (format!("e_{turn}_stopped_early"), data)
            })
            .into_iter()
            .collect();
        assert_eq!(notices(&s, &turn), expected, "{reason}");
    }
    let last = s
        .host
        .transcript("s1")
        .into_iter()
        .rev()
        .find(|e| e.get("message").is_some());
    assert_eq!(last.unwrap()["message"]["stop_reason"], "end");
}

#[tokio::test]
async fn a_v2_turn_says_why_it_ended_early_from_its_idle() {
    let script = json!({"protocol": 2, "prompts": [{"updates": [msg("part")], "stop_reason": "max_tokens"}]});
    let s = boot(script, wants_v2(), fast_run()).await;
    assert_eq!(run_turn(&s, "t1").await["status"], "completed");
    let message = early("max_tokens").unwrap();
    assert_eq!(
        notices(&s, "t1"),
        [(
            "e_t1_stopped_early".to_string(),
            json!({"reason": "max_tokens", "message": message, "tone": "warn"})
        )]
    );
}

fn says(text: &str) -> Value {
    json!({"message": {"role": "user", "timestamp": 0, "content": [{"type": "text", "text": text}]}})
}

fn notice(title: &str) -> Value {
    json!({"sessionUpdate": "notice", "severity": "warning", "title": title})
}

fn idle_run() -> RunTimings {
    RunTimings {
        idle: Some(Duration::from_millis(300)),
        ..fast_run()
    }
}

async fn idle_stopped(s: &Started) {
    eventually("the idle stop", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;
}

// Prevents: dropping a v2 compaction that ends while the session resumes, as if it were history.
#[tokio::test]
async fn a_v2_compaction_before_the_resume_answer_is_live() {
    let script = json!({"protocol": 2, "prompts": [{"updates": [msg("ok")]}]});
    let s = boot(script, wants_v2(), idle_run()).await;
    assert_eq!(run_turn(&s, "t1").await["status"], "completed");
    idle_stopped(&s).await;
    s.agent
        .rewrite(json!({"protocol": 2, "prompts": [{"updates": [msg("ok")]}],
        "before": {"session/resume": [compaction("c1", "completed", None)]}}));
    assert_eq!(run_turn(&s, "t2").await["status"], "completed");
    assert_eq!(
        entry(&s, "e_t2_compaction_c1").expect("the notice")["custom"]["data"]["message"],
        COMPACTED
    );
}

// Prevents: an empty-turn line under a `/compact` the agent ran without a word.
#[tokio::test]
async fn a_compact_command_that_says_nothing_is_not_an_empty_turn() {
    let s = boot(json!({"prompts": [{"updates": []}]}), json!({}), fast_run()).await;
    for (turn, text, empty) in [
        ("t1", "/compact", false),
        ("t2", "/compact keep the API notes", false),
        ("t3", "/compacted", true),
        ("t4", "hi", true),
    ] {
        s.turn("s1", turn, says(text)).await.unwrap();
        assert_eq!(s.completed("s1", turn).await["status"], "completed");
        let id = format!("e_{turn}_empty");
        assert_eq!(entry(&s, &id).is_some(), empty, "{text}");
    }
}

// Prevents: a hook's block, sent as a notice in the turn, also reading as a turn that said nothing.
#[tokio::test]
async fn a_notice_in_the_turn_is_something_said() {
    let script = json!({"prompts": [{"updates": [notice("Hook blocked the prompt")]}]});
    let s = boot(script, json!({}), fast_run()).await;
    assert_eq!(run_turn(&s, "t1").await["status"], "completed");
    assert_eq!(ids(&s), ["e_t1_agent_notice_1"]);
}

#[tokio::test]
async fn a_notice_before_the_prompt_is_not_something_said() {
    let mut warning = notice("Configuration warning");
    warning["session"] = json!("fake-1");
    let script = json!({"prompts": [{"updates": []}], "before": {"session/new": [warning]}});
    let s = boot(script, json!({}), fast_run()).await;
    assert_eq!(run_turn(&s, "t1").await["status"], "completed");
    assert_eq!(ids(&s), ["e_t1_before_agent_notice_1", "e_t1_empty"]);
}

#[cfg(unix)]
const KIRO_COMPACT: &str = "_kiro/session/compact";

/// A Kiro whose version 3 engine lists its own methods; it sends `before`,
/// then answers its call to compact with `answer`.
#[cfg(unix)]
fn kiro(before: &[Value], answer: Value) -> Value {
    let capabilities = json!({
        "loadSession": true,
        "_meta": {"kiro": {"extensionMethods": ["_kiro/knowledge", KIRO_COMPACT]}},
    });
    json!({
        "answers": {
            "initialize": {"result": {"protocolVersion": 1, "agentCapabilities": capabilities,
                "agentInfo": {"name": "kiro", "version": "2.33.1"}, "authMethods": []}},
            KIRO_COMPACT: answer,
        },
        "before": {KIRO_COMPACT: before},
        "prompts": [{"updates": [msg("ok")]}],
    })
}

/// The params of each `method` the agent got since its probe.
#[cfg(unix)]
fn got(s: &Started, method: &str) -> Vec<Value> {
    let frames = s.log().into_iter().filter(|f| f["method"] == method);
    frames.map(|f| f["params"].clone()).collect()
}

/// What Kiro CLI 2.33.1 sent before it answered.
#[cfg(unix)]
fn summarized() -> Value {
    let kiro = json!({"kind": "summarization_completed", "conversationSummary": "## Overview",
        "summarization": {"status": "success"}, "truncated": false});
    json!({"sessionUpdate": "session_info_update", "_meta": {"kiro": kiro}})
}

#[cfg(unix)]
#[tokio::test]
async fn a_compact_message_to_kiro_is_its_own_call_and_one_notice() {
    let done = json!({"result": {"success": true}});
    for (before, id) in [
        (vec![summarized()], "asked"),
        // By its documentation a later version sends these as well.
        (
            vec![
                compaction("c1", "in_progress", None),
                compaction("c1", "completed", None),
            ],
            "c1",
        ),
    ] {
        let (_dir, entry) = as_program("kiro-cli");
        let s = boot(kiro(&before, done.clone()), entry, fast_run()).await;
        let described = s.host.invoke("acp-fake::harness::describe", json!({}));
        assert_eq!(described.await.unwrap()["capabilities"]["compact"], true);

        s.turn("s1", "t1", says("/compact")).await.unwrap();
        assert_eq!(s.completed("s1", "t1").await["status"], "completed");
        assert_eq!(got(&s, KIRO_COMPACT), [json!({"sessionId": "fake-1"})]);
        assert!(got(&s, "session/prompt").is_empty());
        let notice = format!("e_t1_compaction_{id}");
        assert_eq!(ids(&s), std::slice::from_ref(&notice));
        assert_eq!(
            entry_data(&s, &notice),
            json!({"reason": "compaction", "message": COMPACTED, "tone": "info"})
        );

        // The next message is one like any other, in the same session.
        assert_eq!(run_turn(&s, "t2").await["status"], "completed");
        let prompts = got(&s, "session/prompt");
        assert_eq!(prompts.len(), 1);
        assert_eq!(prompts[0]["sessionId"], "fake-1");
    }
}

#[cfg(unix)]
fn entry_data(s: &Started, id: &str) -> Value {
    entry(s, id).expect("the notice")["custom"]["data"].clone()
}

#[cfg(unix)]
#[tokio::test]
async fn a_compaction_kiro_fails_says_so_in_the_chat() {
    let failed = "The agent could not compact the conversation";
    // Kiro gives its errors the code others use for a missing sign-in.
    let error = json!({"code": -32000, "message": "The conversation is empty."});
    for (answer, message) in [
        (json!({"result": {"success": false}}), format!("{failed}.")),
        (json!({"result": {}}), format!("{failed}.")),
        (
            json!({"error": error}),
            format!("{failed}: The conversation is empty."),
        ),
    ] {
        let (_dir, entry) = as_program("kiro-cli");
        let s = boot(kiro(&[], answer), entry, fast_run()).await;
        s.turn("s1", "t1", says("/compact")).await.unwrap();
        assert_eq!(s.completed("s1", "t1").await["status"], "completed");
        assert_eq!(ids(&s), ["e_t1_compaction_asked"]);
        assert_eq!(
            entry_data(&s, "e_t1_compaction_asked"),
            json!({"reason": "compaction", "message": message, "tone": "warn"})
        );
    }
}

/// Kiro's older engine, which lists no methods, another agent, and a message
/// the method has no place for.
#[cfg(unix)]
#[tokio::test]
async fn any_other_compact_message_goes_to_the_agent_as_it_is() {
    let listed = kiro(&[], json!({"result": {"success": true}}));
    let older = json!({"prompts": [{"updates": [msg("ok")]}]});
    for (program, script, text) in [
        ("kiro-cli", &older, "/compact"),
        ("other", &listed, "/compact"),
        ("kiro-cli", &listed, "/compact keep the API notes"),
    ] {
        let (_dir, entry) = as_program(program);
        let s = boot(script.clone(), entry, fast_run()).await;
        s.turn("s1", "t1", says(text)).await.unwrap();
        assert_eq!(s.completed("s1", "t1").await["status"], "completed");
        let prompts = got(&s, "session/prompt");
        assert_eq!(prompts.len(), 1, "{program}: {text}");
        assert_eq!(prompts[0]["prompt"][0]["text"], text);
        assert!(got(&s, KIRO_COMPACT).is_empty());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_stop_ends_a_compaction_kiro_does_not_answer() {
    let (_dir, entry) = as_program("kiro-cli");
    let s = boot(kiro(&[], json!({"hang": true})), entry, fast_run()).await;
    s.turn("s1", "t1", says("/compact")).await.unwrap();
    eventually("Kiro compacts", || async {
        !got(&s, KIRO_COMPACT).is_empty()
    })
    .await;
    let stop = json!({"session_id": "s1", "turn_id": "t1"});
    let stopped = s.host.invoke("acp-fake::harness::cancel", stop);
    stopped.await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(got(&s, "session/cancel").len(), 1);
    assert!(!ids(&s).iter().any(|id| id.contains("compaction")));
}

/// The session is compacted all the same, and the chat says so.
#[cfg(unix)]
#[tokio::test]
async fn a_compaction_that_is_done_when_the_stop_comes_is_told() {
    let gate = tempfile::tempdir().unwrap();
    let file = gate.path().join("go");
    let mut script = kiro(&[], json!({"result": {"success": true}}));
    script["wait_for"][KIRO_COMPACT] = json!(file);
    let (_dir, entry) = as_program("kiro-cli");
    let s = boot(script, entry, fast_run()).await;
    s.turn("s1", "t1", says("/compact")).await.unwrap();
    eventually("Kiro compacts", || async {
        !got(&s, KIRO_COMPACT).is_empty()
    })
    .await;
    let stop = json!({"session_id": "s1", "turn_id": "t1"});
    let stopped = s.host.invoke("acp-fake::harness::cancel", stop);
    stopped.await.unwrap();
    std::fs::write(&file, "").unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert!(ids(&s).iter().any(|id| id.contains("compaction")));
}
