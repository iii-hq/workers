#![cfg(feature = "test-fixtures")]
//! The earlier messages of the chat that a new agent session is owed
//! (`harness::handoff::render`), and when they stop being owed.

mod support;

use std::time::Duration;

use acp_client::config::check_agent;
use acp_client::handoff::Omitted;
use acp_client::runtime::{RunTimings, SESSION_SCOPE};
use acp_client::turn::{iii_cli_note, iii_cli_note_before_context};
use serde_json::{Value, json};
use support::{HANG, Started, boot, boot_with, eventually, fast_run, path_folder, wants_v2};

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

fn says(text: &str) -> Value {
    json!({"prompts": [{"updates": [msg(text)]}]})
}

fn logged(s: &Started, method: &str) -> Vec<Value> {
    s.log()
        .into_iter()
        .filter(|f| f["method"] == method)
        .map(|f| f["params"].clone())
        .collect()
}

const ENGINE: &str = "ws://127.0.0.1:49999";

fn hi() -> Value {
    json!({"type": "text", "text": "hi"})
}

fn prompts(s: &Started) -> Vec<Value> {
    logged(s, "session/prompt")
        .into_iter()
        .map(|p| p["prompt"].clone())
        .collect()
}

/// The fake agent with only `path` on its PATH, `top` in the configuration,
/// on a worker that connected to `engine`.
async fn boot_iii(path: &tempfile::TempDir, top: Value, engine: Option<&str>) -> Started {
    let entry = json!({"env": {"PATH": path.path()}});
    boot_with(says("ok"), entry, top, fast_run(), engine).await
}

fn says_text(text: &str) -> Value {
    json!({"message": {"role": "user", "timestamp": 0, "content": [{"type": "text", "text": text}]}})
}

fn idle(ms: u64) -> RunTimings {
    RunTimings {
        idle: Some(Duration::from_millis(ms)),
        ..fast_run()
    }
}

fn count(s: &Started, method: &str) -> usize {
    logged(s, method).len()
}

async fn live_sessions(s: &Started) -> usize {
    s.manager.list().await.agents[0].live_sessions
}

async fn idle_stopped(s: &Started) {
    eventually("the idle stop", || async { live_sessions(s).await == 0 }).await;
}

async fn cancel(s: &Started, session: &str, turn: &str) -> Value {
    let payload = json!({"session_id": session, "turn_id": turn, "_caller_worker_id": "w"});
    let answer = s.host.invoke("acp-fake::harness::cancel", payload);
    answer.await.unwrap()
}

const RENDER: &str = "harness::handoff::render";
const BOOM: &str = "remote error (invocation_failed): handler error: boom";

fn ctx(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn earlier() -> Value {
    json!({"text": "EARLIER", "omitted": null})
}

fn renders(s: &Started) -> Vec<Value> {
    s.host
        .calls()
        .into_iter()
        .filter(|(id, _)| id == RENDER)
        .map(|(_, p)| p)
        .collect()
}

fn owed(s: &Started) -> Value {
    s.host.state_value(SESSION_SCOPE, "s1").unwrap_or_default()["context_owed"].clone()
}

fn owed_before(s: &Started) -> Value {
    s.host.state_value(SESSION_SCOPE, "s1").unwrap_or_default()["context_before"].clone()
}

fn render_before(entry_id: &str) -> Value {
    json!({"session_id": "s1", "before_entry_id": entry_id})
}

#[tokio::test]
async fn the_context_comes_after_the_note_and_before_the_message() {
    let path = path_folder(true);
    let s = boot_iii(&path, json!({}), Some(ENGINE)).await;
    let omitted = json!({"count": 2, "from_entry_id": "e_a", "to_entry_id": "e_b"});
    s.host
        .answer(RENDER, json!({"text": "EARLIER", "omitted": omitted}));
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(
        renders(&s),
        [json!({"session_id": "s1", "before_entry_id": "e_t1_user"})]
    );
    let gap = Omitted {
        count: 2,
        from_entry_id: "e_a".into(),
        to_entry_id: "e_b".into(),
    };
    let note = ctx(&iii_cli_note_before_context(
        fast_run().turn_idle.unwrap(),
        Some(&gap),
        None,
    ));
    assert_eq!(prompts(&s), [json!([note, ctx("EARLIER"), hi()])]);
    eventually("nothing is owed", || async { owed(&s) == false }).await;
    let transcript = serde_json::to_string(&s.host.transcript("s1")).unwrap();
    assert!(!transcript.contains("EARLIER"), "{transcript}");
}

#[tokio::test]
async fn owed_context_is_sent_on_a_resumed_session_with_the_note() {
    let path = path_folder(true);
    let entry = json!({"env": {"PATH": path.path()}});
    let s = boot_with(says("ok"), entry, json!({}), idle(300), Some(ENGINE)).await;
    s.host.answer_with(RENDER, |_| Err(BOOM.into()));
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let note = ctx(&iii_cli_note(fast_run().turn_idle.unwrap(), None));
    assert_eq!(prompts(&s), [json!([note, hi()])]);
    let notice = s
        .host
        .transcript("s1")
        .into_iter()
        .find(|e| e["id"] == "e_t1_context");
    assert_eq!(
        notice.expect("the deferred notice")["custom"]["data"],
        json!({
            "reason": "context_deferred", "tone": "warn",
            "message": "Fake did not get the earlier messages of this conversation this time: they will be sent with the next message.",
        })
    );
    assert_eq!(owed(&s), true);
    idle_stopped(&s).await;
    s.host.answer_with(RENDER, |_| Ok(earlier()));
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    assert_eq!(count(&s, "session/resume"), 1);
    let before = ctx(&iii_cli_note_before_context(
        fast_run().turn_idle.unwrap(),
        None,
        None,
    ));
    assert_eq!(prompts(&s)[1], json!([before, ctx("EARLIER"), hi()]));
    eventually("nothing is owed", || async { owed(&s) == false }).await;
}

#[tokio::test]
async fn a_slash_command_defers_the_context_across_a_process_restart() {
    let s = boot(says("ok"), json!({}), idle(300)).await;
    s.host.answer(RENDER, earlier());
    s.turn("s1", "t1", says_text("/review")).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["earlier"], "owed");
    assert!(renders(&s).is_empty());
    assert_eq!(owed(&s), true);
    idle_stopped(&s).await;
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    // The earlier messages end before the turn that opened the agent session.
    assert_eq!(renders(&s), [render_before("e_t1_user")]);
    assert_eq!(
        prompts(&s),
        [
            json!([{"type": "text", "text": "/review"}]),
            json!([ctx("EARLIER"), hi()])
        ]
    );
}

// Prevents: rendering before the current turn, so the agent gets its own `/review` exchange back as another agent's conversation.
#[tokio::test]
async fn a_chat_that_starts_with_a_slash_command_gets_no_context_on_its_second_message() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    // Nothing comes before turn 1; turn 2 would be preceded by the `/review` exchange.
    s.host.answer_with(RENDER, |p| {
        Ok(match p["before_entry_id"].as_str() {
            Some("e_t1_user") => Value::Null,
            _ => earlier(),
        })
    });
    s.turn("s1", "t1", says_text("/review")).await.unwrap();
    s.completed("s1", "t1").await;
    assert_eq!(owed_before(&s), "e_t1_user");
    s.turn("s1", "t2", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    assert_eq!(renders(&s), [render_before("e_t1_user")]);
    assert_eq!(
        prompts(&s),
        [json!([{"type": "text", "text": "/review"}]), json!([hi()])]
    );
    let transcript = serde_json::to_string(&s.host.transcript("s1")).unwrap();
    assert!(!transcript.contains("earlier messages"), "{transcript}");
    eventually("nothing is owed", || async { owed(&s) == false }).await;
    assert_eq!(owed_before(&s), Value::Null);
}

#[tokio::test]
async fn a_context_deferred_by_a_failed_render_ends_before_the_turn_that_opened_the_session() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.host.answer_with(RENDER, |_| Err(BOOM.into()));
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    s.host.answer_with(RENDER, |_| Ok(earlier()));
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    assert_eq!(
        renders(&s),
        [render_before("e_t1_user"), render_before("e_t1_user")]
    );
    assert_eq!(prompts(&s)[1], json!([ctx("EARLIER"), hi()]));
}

// Prevents: clearing the debt on an AUTH_REQUIRED answer, which the agent sends before it reads the prompt.
#[tokio::test]
async fn a_sign_in_error_keeps_the_context_owed() {
    let error = json!({"code": -32000, "message": "Authentication required"});
    let script = json!({"prompts": [{"error": error}, {"updates": [msg("ok")]}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.host.answer(RENDER, earlier());
    s.turn("s1", "t1", json!({})).await.unwrap();
    let signed_out = s.completed("s1", "t1").await;
    assert_eq!(signed_out["status"], "failed");
    assert_eq!(signed_out["earlier"], "owed");
    assert_eq!(owed(&s), true);
    s.turn("s1", "t2", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    assert_eq!(
        prompts(&s),
        [json!([ctx("EARLIER"), hi()]), json!([ctx("EARLIER"), hi()])]
    );
    eventually("nothing is owed", || async { owed(&s) == false }).await;
}

// Prevents: deferring only on a chat's first message, so a slash command sent while the context is still owed gets it as an argument.
#[tokio::test]
async fn a_later_slash_command_also_defers_the_owed_context() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.host.answer_with(RENDER, |_| Err(BOOM.into()));
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    assert_eq!(owed(&s), true);
    s.host.answer_with(RENDER, |_| Ok(earlier()));
    s.turn("s1", "t2", says_text("/review")).await.unwrap();
    s.completed("s1", "t2").await;
    assert_eq!(renders(&s).len(), 1, "a slash prompt asks no render");
    assert_eq!(owed(&s), true);
    s.turn("s1", "t3", json!({})).await.unwrap();
    s.completed("s1", "t3").await;
    assert_eq!(prompts(&s)[2], json!([ctx("EARLIER"), hi()]));
}

#[tokio::test]
async fn a_stop_before_the_prompt_keeps_the_context_owed() {
    let run = RunTimings {
        render_timeout: Duration::from_secs(5),
        ..fast_run()
    };
    let s = boot(says("ok"), json!({}), run).await;
    s.host.answer_with(RENDER, |_| Err(HANG.into()));
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the render is asked", || async { !renders(&s).is_empty() }).await;
    assert_eq!(cancel(&s, "s1", "t1").await, json!({"cancelling": true}));
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert!(logged(&s, "session/prompt").is_empty());
    assert_eq!(owed(&s), true);
    s.host.answer_with(RENDER, |_| Ok(earlier()));
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    assert_eq!(prompts(&s), [json!([ctx("EARLIER"), hi()])]);
}

#[tokio::test]
async fn each_render_outcome() {
    let older = "remote error (function_not_found): Function harness::handoff::render not found in namespace default.";
    // (answer, owed after, notice written). HANG sleeps the call's own 300 ms, so it ends as an error or as no answer in time: both keep it owed. handoff::tests::no_answer_in_time_keeps_it_owed pins the timeout arm itself.
    let cases: [(Result<Value, String>, bool, bool); 5] = [
        (Ok(Value::Null), false, false),
        (Err(older.into()), false, false),
        (Err(HANG.into()), true, true),
        (Err(BOOM.into()), true, true),
        (Ok(json!({})), true, true),
    ];
    for (answer, still_owed, notice) in cases {
        let s = boot(says("ok"), json!({}), fast_run()).await;
        s.host.answer_with(RENDER, move |_| answer.clone());
        s.turn("s1", "t1", json!({})).await.unwrap();
        assert_eq!(s.completed("s1", "t1").await["status"], "completed");
        assert_eq!(prompts(&s), [json!([hi()])]);
        eventually("the flag settles", || async { owed(&s) == still_owed }).await;
        assert_eq!(
            s.host
                .transcript("s1")
                .iter()
                .any(|e| e["id"] == "e_t1_context"),
            notice
        );
    }
    // No user entry: no call, no notice, still owed.
    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({"user_entry_id": ""}))
        .await
        .unwrap();
    s.completed("s1", "t1").await;
    assert!(renders(&s).is_empty());
    assert!(
        !s.host
            .transcript("s1")
            .iter()
            .any(|e| e["id"] == "e_t1_context")
    );
    assert_eq!(owed(&s), true);
}

#[tokio::test]
async fn nothing_is_owed_after_it_was_sent() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.host.answer(RENDER, earlier());
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    assert_eq!(renders(&s).len(), 1);
    // Without the note's conditions the context comes alone.
    assert_eq!(prompts(&s), [json!([ctx("EARLIER"), hi()]), json!([hi()])]);
}

#[tokio::test]
async fn a_prompt_the_agent_refused_is_not_sent_the_context_again() {
    let error = json!({"code": -32603, "message": "prompt is too long"});
    let script = json!({"prompts": [{"error": error}, {"updates": [msg("ok")]}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.host.answer(RENDER, earlier());
    s.turn("s1", "t1", json!({})).await.unwrap();
    let turned_down = s.completed("s1", "t1").await;
    assert_eq!(turned_down["status"], "failed");
    assert_eq!(turned_down["earlier"], "refused");
    eventually("nothing is owed", || async { owed(&s) == false }).await;
    s.turn("s1", "t2", json!({})).await.unwrap();
    let after = s.completed("s1", "t2").await;
    assert_eq!(after["status"], "completed");
    assert_eq!(after["earlier"], Value::Null);
    assert_eq!(prompts(&s), [json!([ctx("EARLIER"), hi()]), json!([hi()])]);
}

// Prevents: a chat its agent never gets because an error that has nothing to do
// with its length (an account at its limit, the network) came with the first
// prompt.
#[tokio::test]
async fn any_other_error_keeps_the_context_owed() {
    let limit = json!({"code": -32603, "message": "Internal error",
        "data": {"message": "Codex turn failed.", "codexErrorInfo": "usageLimitExceeded"}});
    let signed_out = json!({"code": -32000, "message": "Authentication required"});
    for (v2, error, said) in [
        (false, &limit, false),
        // Codex writes the reason as an ordinary message first.
        (false, &limit, true),
        (true, &limit, true),
        (false, &signed_out, true),
        (true, &signed_out, true),
    ] {
        let updates = match said {
            true => json!([msg("You've hit your usage limit.")]),
            false => json!([]),
        };
        let key = if v2 { "idle_error" } else { "error" };
        let mut script = json!({"prompts": [{"updates": updates, "delay_ms": 30},
            {"updates": [msg("ok")]}]});
        script["prompts"][0][key] = error.clone();
        let mut entry = json!({});
        if v2 {
            script["protocol"] = json!(2);
            entry = wants_v2();
        }
        let s = boot(script, entry, fast_run()).await;
        s.host.answer(RENDER, earlier());
        s.turn("s1", "t1", json!({})).await.unwrap();
        let failed = s.completed("s1", "t1").await;
        let case = format!("v2 {v2}, said {said}, {error}");
        assert_eq!(failed["status"], "failed", "{case}");
        assert_eq!(failed["earlier"], "owed", "{case}");
        assert!(
            s.host.reports("s1").iter().all(|r| r["earlier"] != "taken"),
            "{case}"
        );
        assert_eq!(owed(&s), true, "{case}");
        s.turn("s1", "t2", json!({})).await.unwrap();
        assert_eq!(s.completed("s1", "t2").await["earlier"], "taken", "{case}");
        assert_eq!(
            prompts(&s),
            [json!([ctx("EARLIER"), hi()]), json!([ctx("EARLIER"), hi()])],
            "{case}"
        );
        eventually("nothing is owed", || async { owed(&s) == false }).await;
    }
}

// Prevents: a chat too long for Codex sent to it again with every message.
#[tokio::test]
async fn a_chat_too_long_for_codex_is_not_sent_again() {
    let error = json!({"code": -32603, "message": "Internal error",
        "data": {"message": "Codex turn failed.", "codexErrorInfo": "contextWindowExceeded"}});
    let updates = json!([msg("Codex ran out of room in the model's context window.")]);
    let script = json!({"prompts": [{"updates": updates, "error": error}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.host.answer(RENDER, earlier());
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["earlier"], "refused");
    eventually("nothing is owed", || async { owed(&s) == false }).await;
}

// Prevents: a chat shown as still on its way to an agent that is already
// answering, for as long as its first turn runs.
#[tokio::test]
async fn the_harness_hears_from_the_first_thought_that_the_context_was_read() {
    let thought = json!({"sessionUpdate": "agent_thought_chunk",
        "content": {"type": "text", "text": "reading"}});
    let updates = json!([thought, {"sessionUpdate": "nothing_known"}]);
    let script = json!({"prompts": [{"delay_ms": 100, "updates": updates}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.host.answer(RENDER, earlier());
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let told: Vec<(Value, Value)> = s
        .host
        .reports("s1")
        .iter()
        .map(|r| (r["kind"].clone(), r["earlier"].clone()))
        .collect();
    assert_eq!(
        told,
        [
            (json!("progress"), json!("taken")),
            (json!("completed"), json!("taken"))
        ]
    );
}

#[tokio::test]
async fn owed_context_survives_a_worker_restart() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let fingerprint = check_agent("fake", &s.config["agents"]["fake"])
        .unwrap()
        .fingerprint();
    // The row a stopped worker left; this worker has no conversation for it.
    s.host.set_state_value(
        SESSION_SCOPE,
        "s1",
        json!({
            "session_id": "s1", "agent": "fake", "fingerprint": fingerprint,
            "cwd": s.folder.path(), "acp_session_id": "fake-1", "context_owed": true,
        }),
    );
    s.host.answer(RENDER, earlier());
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    assert_eq!(count(&s, "session/resume"), 1);
    assert_eq!(renders(&s).len(), 1);
    assert_eq!(prompts(&s), [json!([ctx("EARLIER"), hi()])]);
}

async fn offers_compact(s: &Started) -> Value {
    let described = s.host.invoke("acp-fake::harness::describe", json!({}));
    described.await.unwrap()["capabilities"]["compact"].clone()
}

// Prevents: refusing `/compact` for an agent that has it, or sending it the owed messages as its argument.
#[tokio::test]
async fn compact_is_offered_once_the_agent_lists_it_and_waits_like_any_slash_command() {
    let compact = json!({"sessionUpdate": "available_commands_update",
        "availableCommands": [{"name": "compact", "description": "Compact the conversation"}]});
    let script = json!({"prompts": [{"updates": [compact, msg("ok")]}]});
    let s = boot(script, json!({}), fast_run()).await;
    assert_eq!(offers_compact(&s).await, false);
    s.host.answer_with(RENDER, |_| Err(BOOM.into()));
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    assert_eq!(offers_compact(&s).await, true);
    assert_eq!(owed(&s), true);

    s.host.answer_with(RENDER, |_| Ok(earlier()));
    s.turn("s1", "t2", says_text("/compact keep the API notes"))
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    assert_eq!(renders(&s).len(), 1, "a slash prompt asks no render");
    assert_eq!(prompts(&s)[1], json!([ctx("/compact keep the API notes")]));
    assert_eq!(owed(&s), true);
}
