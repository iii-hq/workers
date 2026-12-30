#![cfg(all(unix, feature = "test-fixtures"))]
//! A message sent while a version 1 agent works.

mod support;

use serde_json::{Value, json};
use std::time::Duration;
use support::fake_agent::as_program;
use support::{Started, boot, eventually, fast_run};

fn msg(text: &str) -> Value {
    json!({"sessionUpdate":"agent_message_chunk", "content":{"type":"text", "text":text}})
}

fn script(program: &str, offers: bool, step: Value) -> Value {
    let version = if offers { "1.5.0" } else { "1.4.99" };
    let mut init = json!({"protocolVersion":1, "agentInfo":{"name":program, "version":version}});
    if program == "fx" {
        init["agentCapabilities"] = json!({"_meta":{"fx":{"steering":offers}},
            "sessionCapabilities":{"close":{}, "resume":{}}});
    }
    let mut options = vec![];
    if program == "kiro-cli" && offers {
        options.push(json!({"id":"autopilot", "type":"boolean","currentValue":false}));
    }
    json!({"answers":{"initialize":{"result":init},
        "session/new":{"result":{"sessionId":"fake-1","configOptions":options}}},
        "prompts":[step, {"updates":[msg("next answer")]}]})
}

fn says(text: &str) -> Value {
    json!({"role":"user","content":[{"type":"text","text":text}]})
}

async fn steer(s: &Started, message: Value) -> Value {
    let input = json!({"session_id":"s1","turn_id":"t1","message":message,
        "user_entry_id":"e_extra","_caller_worker_id":"w"});
    let answer = s
        .host
        .invoke("acp-fake::harness::steer", input)
        .await
        .unwrap();
    answer["accepted"].clone()
}

async fn described(s: &Started) -> Value {
    s.host
        .invoke("acp-fake::harness::describe", json!({}))
        .await
        .unwrap()["capabilities"]["steer"]
        .clone()
}

fn sent(s: &Started) -> Vec<Value> {
    s.log()
        .into_iter()
        .filter(|f| {
            matches!(
                f["method"].as_str(),
                Some("session/prompt" | "_session/steer")
            )
        })
        .map(|f| f["params"].clone())
        .collect()
}

async fn start(s: &Started) {
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("first reply", || async {
        !s.host.transcript("s1").is_empty()
    })
    .await;
}

async fn stop(s: &Started) {
    let input = json!({"session_id":"s1","turn_id":"t1","_caller_worker_id":"w"});
    s.host
        .invoke("acp-fake::harness::cancel", input)
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
}

#[tokio::test]
async fn kiros_note_is_hidden_across_chunks_without_eating_the_reply_or_its_last_prefix() {
    let (_dir, entry) = as_program("kiro-cli");
    let injected = json!({"sessionUpdate":"session_info_update",
        "_meta":{"kiro":{"kind":"steering_injected","messageId":"steer-7"}}});
    let step = json!({"updates":[msg("before")],"steer":{
        "result":{"queued":true,"messageId":"steer-7"},
        "after":[injected,msg("é [STE"), msg("P] [STEE"),msg("RING steer-7: hi"),msg("dden]後[STE")] }});
    let s = boot(script("kiro-cli", true, step), entry, fast_run()).await;
    assert_eq!(described(&s).await, true);
    start(&s).await;
    assert_eq!(steer(&s, says("also this")).await, true);
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(
        sent(&s)[1],
        json!({"sessionId":"fake-1","message":"also this"})
    );
    let rows = s.host.transcript("s1");
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(rows[1]["id"], "e_extra");
    assert_eq!(rows[2]["message"]["content"][0]["text"], "é [STEP] 後[STE");
}

#[tokio::test]
async fn a_missing_id_or_a_no_from_kiro_leaves_the_message_for_the_harness() {
    for result in [
        json!({"queued":true}),
        json!({"queued":false,"messageId":"id"}),
    ] {
        let (_dir, entry) = as_program("kiro-cli");
        let step =
            json!({"updates":[msg("before")],"steer":{"result":result,"after":[msg("after")]}});
        let s = boot(script("kiro-cli", true, step), entry, fast_run()).await;
        start(&s).await;
        assert_eq!(steer(&s, says("also")).await, false);
        assert_eq!(s.completed("s1", "t1").await["status"], "completed");
        assert_eq!(s.host.transcript("s1").len(), 1);
    }
}

#[tokio::test]
async fn an_old_agent_refuses_even_when_the_probe_saw_a_new_one() {
    for program in ["fx", "kiro-cli", "agy"] {
        let (_dir, entry) = as_program(program);
        let old = script(
            program,
            false,
            json!({"updates":[msg("before")],"then":"stall"}),
        );
        let s = boot(old.clone(), entry.clone(), fast_run()).await;
        assert_eq!(described(&s).await, false, "{program}");
        let s = boot(script(program, true, json!({})), entry, fast_run()).await;
        assert_eq!(described(&s).await, true, "{program}");
        s.agent.rewrite(old);
        start(&s).await;
        assert_eq!(steer(&s, says("also")).await, false, "{program}");
        assert_eq!(sent(&s).len(), 1);
        stop(&s).await;
    }
}

#[tokio::test]
async fn fx_too_late_is_queued_once_without_a_second_user_row() {
    let (_dir, entry) = as_program("fx");
    let step =
        json!({"updates":[msg("before")],"steer":{"error":{"code":-32600,"message":"too late"}}});
    let s = boot(script("fx", true, step), entry, fast_run()).await;
    start(&s).await;
    assert_eq!(steer(&s, says("also")).await, false);
    s.completed("s1", "t1").await;
    assert_eq!(s.host.transcript("s1").len(), 1);
    // The harness runs the refused message as the next turn.
    s.turn("s1", "t2", json!({"message":says("also")}))
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    let prompts = sent(&s);
    assert_eq!(prompts.len(), 3);
    assert_eq!(prompts[1]["_meta"], json!({"fx":{"steer":true}}));
    assert!(prompts[2].get("_meta").is_none());
    assert_eq!(prompts[1]["prompt"], prompts[2]["prompt"]);
}

#[tokio::test]
async fn a_steer_never_drops_a_file_and_does_not_block_stop() {
    for program in ["fx", "kiro-cli", "agy"] {
        let (_dir, entry) = as_program(program);
        let end = if program == "fx" { "end" } else { "stall" };
        let step = json!({"updates":[msg("before")],"then":end,"steer":{
            "result":{"queued":true,"messageId":"steer-3"},"hold":program!="kiro-cli"}});
        let s = boot(script(program, true, step), entry, fast_run()).await;
        start(&s).await;
        let file = json!({"content":[{"type":"text","text":"read this"},
            {"type":"file","attachment_id":"a1","name":"a.txt"}]});
        assert_eq!(steer(&s, file).await, false);
        assert_eq!(steer(&s, says("/review")).await, false);
        assert_eq!(steer(&s, says("also")).await, true, "{program}");
        stop(&s).await;
        let messages = sent(&s);
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[1]["_meta"]["fx"]["steer"] == true, program == "fx");
        assert!(s.methods().iter().any(|m| m == "session/cancel"));
        if program == "fx" {
            assert!(
                s.methods()
                    .ends_with(&["session/cancel".into(), "session/close".into()])
            );
            assert_eq!(s.manager.list().await.agents[0].live_sessions, 0);
            s.agent
                .rewrite(script("fx", true, json!({"updates":[msg("back")]})));
            s.turn("s1", "t2", json!({})).await.unwrap();
            assert_eq!(s.completed("s1", "t2").await["status"], "completed");
            assert!(s.methods().iter().any(|m| m == "session/resume"));
        }
    }
}

#[tokio::test]
async fn the_second_prompt_waits_for_work_on_the_first_one() {
    let (_dir, entry) = as_program("agy");
    let step = json!({"updates":[msg("before")],"delay_ms":350,
        "steer":{"result":{"stopReason":"end_turn"},"after":[msg("after")]}});
    let s = boot(script("agy", true, step), entry, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("prompt sent", || async { sent(&s).len() == 1 }).await;
    let check = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(sent(&s).len(), 1);
    };
    let (accepted, ()) = tokio::join!(steer(&s, says("also")), check);
    assert_eq!(accepted, true);
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(
        sent(&s)[1],
        json!({"sessionId":"fake-1","prompt":says("also")["content"]})
    );
    let rows = s.host.transcript("s1");
    assert_eq!(rows[2]["message"]["content"][0]["text"], "after");
}

#[tokio::test]
async fn fx_rejecting_after_the_harness_has_a_yes_gets_one_plain_prompt() {
    let (_dir, entry) = as_program("fx");
    let step = json!({"updates":[msg("before")],"delay_ms":400,
        "steer":{"before":[msg("ending")],"error":{"code":-32600,"message":"too late"}}});
    let s = boot(script("fx", true, step), entry, fast_run()).await;
    start(&s).await;
    assert_eq!(steer(&s, says("also")).await, true);
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let prompts = sent(&s);
    assert_eq!(prompts.len(), 3);
    assert_eq!(prompts[1]["_meta"], json!({"fx":{"steer":true}}));
    assert!(prompts[2].get("_meta").is_none());
    assert_eq!(prompts[1]["prompt"], prompts[2]["prompt"]);
    let rows = s.host.transcript("s1");
    assert_eq!(rows.iter().filter(|r| r["id"] == "e_extra").count(), 1);
    assert!(json!(rows).to_string().contains("next answer"));
}

#[tokio::test]
async fn stop_drops_a_message_waiting_for_antigravity_to_start() {
    let (_dir, entry) = as_program("agy");
    let step = json!({"then":"stall"});
    let s = boot(script("agy", true, step), entry, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("first prompt", || async { sent(&s).len() == 1 }).await;
    let (accepted, ()) = tokio::join!(biased; steer(&s, says("also")), stop(&s));
    assert_eq!(accepted, false);
    assert_eq!(sent(&s).len(), 1);
    assert!(s.host.transcript("s1").iter().all(|r| r["id"] != "e_extra"));
}

/// Both the probe's and the running session's command names count. Only
/// the agent's copy of a quoted command changes.
#[tokio::test]
async fn antigravity_does_not_run_a_command_quoted_in_a_notification_or_said_aloud() {
    let text = "They ran /goal /prior /recent";
    let quiet = "They ran /\u{2060}goal /\u{2060}prior /\u{2060}recent";
    let listed = |name: &str| json!({"sessionUpdate":"available_commands_update","availableCommands":[{"name":name}]});
    for program in ["agy", "fx"] {
        for person in [Some(true), Some(false), None] {
            let (_dir, entry) = as_program(program);
            let mut probe = script(program, true, json!({}));
            probe["after"] = json!({"session/new":[listed("prior")]});
            let s = boot(probe, entry, fast_run()).await;
            let step = json!({"updates":[listed("recent"),msg("before")],
                "steer":{"result":{"stopReason":"end_turn"},"after":[msg("after")]}});
            s.agent.rewrite(script(program, true, step));
            start(&s).await;
            let mut input = json!({"session_id":"s1","turn_id":"t1","message":says(text),
                "user_entry_id":"e_extra","said":text,"_caller_worker_id":"w"});
            if let Some(person) = person {
                input["person"] = json!(person);
            }
            let answer = s
                .host
                .invoke("acp-fake::harness::steer", input)
                .await
                .unwrap();
            assert_eq!(answer["accepted"], true);
            assert_eq!(s.completed("s1", "t1").await["status"], "completed");
            let said = if program == "agy" { quiet } else { text };
            let sent_text = if person == Some(false) { said } else { text };
            let messages = sent(&s);
            let blocks = &messages[1]["prompt"];
            assert_eq!(blocks[0]["text"], sent_text);
            assert_eq!(blocks[1]["text"], said);
            let rows = s.host.transcript("s1");
            assert_eq!(rows[1]["message"]["content"], says(text)["content"]);
        }
    }
}
