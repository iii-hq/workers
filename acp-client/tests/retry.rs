#![cfg(feature = "test-fixtures")]
//! A failed turn run again (`retry: true`): what the agent is told, and what stays as it was.

mod support;

use std::time::Duration;

use acp_client::runtime::{RunTimings, SESSION_SCOPE};
use serde_json::{Value, json};
use support::{Started, boot, eventually, fast_run};

const RENDER: &str = "harness::handoff::render";
const GET_MESSAGE: &str = "session::get-message";

fn says(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

fn text(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn limit() -> Value {
    json!({"code": -32003, "message": "You've hit your usage limit.",
        "data": {"resetsAt": "2026-10-06T18:00:00Z"}})
}

/// Of each prompt the agent got, its blocks.
fn prompts(s: &Started) -> Vec<Value> {
    let log = s.log().into_iter();
    log.filter(|f| f["method"] == "session/prompt")
        .map(|f| f["params"]["prompt"].clone())
        .collect()
}

fn rendered_before(s: &Started) -> Vec<Value> {
    let calls = s.host.calls().into_iter();
    calls
        .filter(|(id, _)| id == RENDER)
        .map(|(_, payload)| payload["before_entry_id"].clone())
        .collect()
}

/// Starts `turn` and waits for its end.
async fn run(s: &Started, turn: &str, extra: Value) -> Value {
    s.turn("s1", turn, extra).await.unwrap();
    s.completed("s1", turn).await
}

/// As the harness hands it over.
async fn retry(s: &Started, turn: &str) -> Value {
    run(
        s,
        turn,
        json!({"message": null, "user_entry_id": "", "retry": true}),
    )
    .await
}

/// The chat's transcript holds the first turn's message.
fn keeps_the_message(s: &Started) {
    s.host.answer_with(GET_MESSAGE, |payload| {
        assert_eq!(payload["session_id"], "s1");
        Ok(match payload["entry_id"] == "e_t1_user" {
            true => json!({"entry": {"message": {"role": "user", "content": [text("hi")]}}}),
            false => json!({"entry": null}),
        })
    });
}

fn soon_idle() -> RunTimings {
    RunTimings {
        idle: Some(Duration::from_millis(300)),
        ..fast_run()
    }
}

async fn process_gone(s: &Started) {
    eventually("the idle stop", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;
}

// Prevents: "continue" sent to an agent that never read what it should continue with.
#[tokio::test]
async fn an_agent_that_said_nothing_gets_the_message_again() {
    let steps = json!([{"error": limit()}, {"error": limit()}, {"updates": [says("Done")]}]);
    let s = boot(json!({"prompts": steps}), json!({}), fast_run()).await;
    keeps_the_message(&s);
    assert_eq!(
        run(&s, "t1", json!({})).await["failure"]["code"],
        "llm.usage_limit"
    );
    assert_eq!(retry(&s, "t2").await["failure"]["code"], "llm.usage_limit");
    let written = s.host.transcript("s1").len();

    assert_eq!(retry(&s, "t3").await["status"], "completed");

    assert_eq!(prompts(&s), vec![json!([text("hi")]); 3]);
    let transcript = s.host.transcript("s1");
    assert_eq!(
        transcript.len(),
        written + 1,
        "only its answer: {transcript:?}"
    );
}

// Prevents: a message no person wrote read as a command the second time.
#[tokio::test]
async fn a_message_that_is_tried_again_is_held_to_the_same() {
    let steps = json!([{"error": limit()}, {"updates": [says("Done")]}]);
    let s = boot(json!({"prompts": steps}), json!({}), fast_run()).await;
    let command = json!({"role": "user", "content": [text("/logout")]});
    let kept = command.clone();
    s.host.answer_with(GET_MESSAGE, move |_| {
        Ok(json!({"entry": {"message": kept.clone()}}))
    });
    let first = json!({"message": command, "limited": true, "person": true});
    run(&s, "t1", first).await;
    let again = |person: bool| {
        json!({"message": null, "user_entry_id": "", "retry": true,
            "limited": true, "person": person})
    };

    assert_eq!(run(&s, "t2", again(false)).await["status"], "failed");
    assert_eq!(prompts(&s).len(), 1, "the agent was not asked");
    assert_eq!(run(&s, "t3", again(true)).await["status"], "completed");
}

// Prevents: "do that" tried again without what "that" was: the harness hands over what was
// said aloud once.
#[tokio::test]
async fn what_was_said_aloud_goes_again_with_its_message() {
    let steps = json!([{"error": limit()}, {"updates": [says("Done")]}, {}]);
    let s = boot(json!({"prompts": steps}), json!({}), fast_run()).await;
    keeps_the_message(&s);
    run(&s, "t1", json!({"said": "Said aloud: fix the header"})).await;
    assert_eq!(retry(&s, "t2").await["status"], "completed");
    run(&s, "t3", json!({"user_entry_id": "e_t3_user"})).await;

    let told: Vec<bool> = prompts(&s)
        .iter()
        .map(|prompt| prompt.to_string().contains("fix the header"))
        .collect();
    assert_eq!(told, [true, true, false]);
}

// Prevents: a message done twice because the agent had already begun with it.
#[tokio::test]
async fn an_agent_that_had_begun_is_asked_to_go_on() {
    let steps = json!([
        {"updates": [says("Working")], "error": limit()},
        // Its try says nothing: it still has the message.
        {"error": limit()},
        {"updates": [says("Done")]},
        {"error": limit()},
    ]);
    let s = boot(json!({"prompts": steps}), json!({}), fast_run()).await;
    keeps_the_message(&s);
    run(&s, "t1", json!({})).await;
    retry(&s, "t2").await;
    assert_eq!(retry(&s, "t3").await["status"], "completed");

    let go_on = json!([text("continue")]);
    assert_eq!(prompts(&s), [json!([text("hi")]), go_on.clone(), go_on]);
    let read = s.host.calls().iter().any(|(id, _)| id == GET_MESSAGE);
    assert!(!read, "nothing to hand over");

    // The next message counts for itself.
    run(&s, "t4", json!({"user_entry_id": "e_t1_user"})).await;
    retry(&s, "t5").await;
    assert_eq!(prompts(&s)[3..], [json!([text("hi")]), json!([text("hi")])]);
}

// Prevents: a chat whose agent was stopped meanwhile, for a limit takes hours, that
// starts over.
#[tokio::test]
async fn a_stopped_agent_goes_on_in_its_session() {
    let steps = json!([{"updates": [says("Working")], "error": limit()}]);
    let s = boot(json!({"prompts": steps}), json!({}), soon_idle()).await;
    run(&s, "t1", json!({})).await;
    process_gone(&s).await;
    s.agent
        .rewrite(json!({"prompts": [{"updates": [says("Done")]}]}));

    assert_eq!(retry(&s, "t2").await["status"], "completed");

    assert_eq!(
        s.methods()
            .iter()
            .filter(|m| *m == "session/resume")
            .count(),
        1
    );
    assert_eq!(prompts(&s)[1], json!([text("continue")]));
}

// Prevents: "continue" as the first thing a new agent session hears.
#[tokio::test]
async fn a_new_agent_session_gets_what_it_cannot_remember() {
    let cannot =
        json!({"session/resume": {"error": {"code": -32603, "message": "No such session"}}});
    let began = json!({"updates": [says("Working")], "error": limit()});
    let silent = json!({"error": limit()});
    // The whole chat for one that had begun, for no entry has the turn's id.
    for (failed, before, last) in [(began, "t2", "continue"), (silent, "e_t1_user", "hi")] {
        let s = boot(json!({"prompts": [failed]}), json!({}), soon_idle()).await;
        keeps_the_message(&s);
        run(&s, "t1", json!({})).await;
        process_gone(&s).await;
        s.host
            .answer(RENDER, json!({"text": "EARLIER", "omitted": null}));
        let answers = json!({"prompts": [{"updates": [says("Done")]}], "answers": cannot});
        s.agent.rewrite(answers);

        assert_eq!(retry(&s, "t2").await["status"], "completed");

        assert_eq!(rendered_before(&s).last().unwrap(), before);
        assert_eq!(
            *prompts(&s).last().unwrap(),
            json!([text("EARLIER"), text(last)])
        );
    }
}

// Prevents: a new agent session asked to go on with nothing it knows of.
#[tokio::test]
async fn an_agent_that_cannot_be_told_is_not_asked_to_go_on() {
    let steps = json!([{"updates": [says("Working")], "error": limit()}]);
    let s = boot(json!({"prompts": steps}), json!({}), soon_idle()).await;
    run(&s, "t1", json!({})).await;
    process_gone(&s).await;
    let cannot =
        json!({"session/resume": {"error": {"code": -32603, "message": "No such session"}}});
    let done = json!([{"updates": [says("Done")]}]);
    s.agent.rewrite(json!({"prompts": done, "answers": cannot}));

    // The harness has no text, or can't be asked.
    let boom = Err("boom".to_string());
    // Only the second is worth another try by itself.
    let gap = json!({"count": 9, "from_entry_id": "e_a", "to_entry_id": "e_b"});
    let left_out = Ok(json!({"text": "Items left out for size: 9.", "omitted": gap}));
    for (turn, answer, again) in [
        ("t2", Ok(Value::Null), false),
        ("t2b", left_out, false),
        ("t3", boom, true),
    ] {
        s.host.answer_with(RENDER, move |_| answer.clone());
        let ended = retry(&s, turn).await;
        assert_eq!(ended["status"], "failed", "{ended}");
        assert_eq!(ended["failure"]["retryable"] == true, again, "{ended}");
        let words = "could not get it as text";
        assert!(ended["reason"].as_str().unwrap().contains(words), "{ended}");
    }
    assert_eq!(prompts(&s).len(), 1);

    s.host
        .answer_with(RENDER, |_| Ok(json!({"text": "EARLIER", "omitted": null})));
    assert_eq!(retry(&s, "t4").await["status"], "completed");
    assert_eq!(prompts(&s)[1], json!([text("EARLIER"), text("continue")]));
}

// Prevents: a chat that forgets its earlier messages because they went out with the
// message a limit stopped.
#[tokio::test]
async fn the_earlier_messages_go_again_with_the_message() {
    let steps = json!([{"error": limit()}, {"updates": [says("Done")]}]);
    let s = boot(json!({"prompts": steps}), json!({}), fast_run()).await;
    keeps_the_message(&s);
    s.host
        .answer(RENDER, json!({"text": "EARLIER", "omitted": null}));
    run(&s, "t1", json!({})).await;
    assert_eq!(retry(&s, "t2").await["status"], "completed");
    run(&s, "t3", json!({})).await;

    let both = json!([text("EARLIER"), text("hi")]);
    assert_eq!(prompts(&s), [both.clone(), both, json!([text("hi")])]);
}

// Prevents: a chat from before retries that is asked to go on with a message its agent
// may never have got.
#[tokio::test]
async fn a_row_that_does_not_say_gets_the_whole_chat() {
    let steps = json!([{"error": limit()}, {"updates": [says("Done")]}]);
    let s = boot(json!({"prompts": steps}), json!({}), fast_run()).await;
    run(&s, "t1", json!({})).await;
    let row = || s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    eventually("the turn is off the row", || async {
        row()["turn_id"].is_null()
    })
    .await;
    let mut before = row();
    before
        .as_object_mut()
        .unwrap()
        .remove("last_message")
        .unwrap();
    s.host.set_state_value(SESSION_SCOPE, "s1", before);
    s.host
        .answer(RENDER, json!({"text": "EARLIER", "omitted": null}));

    assert_eq!(retry(&s, "t2").await["status"], "completed");

    assert_eq!(rendered_before(&s).last().unwrap(), "t2");
    assert_eq!(prompts(&s)[1], json!([text("EARLIER"), text("continue")]));
    // Now it has the chat: another limit doesn't send it all again.
    retry(&s, "t3").await;
    assert_eq!(prompts(&s)[2], json!([text("continue")]));
}

// Prevents: a message lost because a queued one ran after the turn that never sent it.
#[tokio::test]
async fn a_message_the_agent_never_got_is_reported_so() {
    let steps = json!([{"error": limit()}]);
    let s = boot(json!({"prompts": steps}), json!({}), fast_run()).await;
    let ended = run(&s, "t1", json!({"cwd": "/no/such/folder"})).await;
    assert_eq!(
        (&ended["status"], &ended["undelivered"]),
        (&json!("failed"), &json!(true))
    );
    let ended = run(&s, "t2", json!({})).await;
    assert_eq!(ended["status"], "failed");
    assert!(ended.get("undelivered").is_none(), "{ended}");
}

// Prevents: a try that says nothing when its message can't be had.
#[tokio::test]
async fn a_message_that_is_gone_fails_the_try_in_words() {
    let s = boot(
        json!({"prompts": [{"error": limit()}]}),
        json!({}),
        fast_run(),
    )
    .await;
    run(&s, "t1", json!({})).await;
    let boom = Err("boom".to_string());
    for (turn, answer, words, again) in [
        (
            "t2",
            Ok(json!({"entry": null})),
            "no longer in this chat",
            false,
        ),
        ("t3", boom, "Could not read the message", true),
    ] {
        s.host.answer_with(GET_MESSAGE, move |_| answer.clone());
        let ended = retry(&s, turn).await;
        assert_eq!(ended["status"], "failed");
        assert!(ended["reason"].as_str().unwrap().contains(words), "{ended}");
        assert_eq!(ended["failure"]["retryable"] == true, again, "{ended}");
    }
    assert_eq!(prompts(&s).len(), 1);
    // And it can still be tried.
    keeps_the_message(&s);
    retry(&s, "t4").await;
    assert_eq!(prompts(&s)[1], json!([text("hi")]));
}

// Prevents: a retry that goes by what a turn wrote after another had taken its place.
#[tokio::test]
async fn a_replaced_turn_leaves_the_row_alone() {
    // Talks on after its stop was asked for.
    let chatter: Vec<Value> = (0..20).map(|n| says(&format!("{n} "))).collect();
    let steps = json!([{"updates": chatter, "delay_ms": 100}, {"error": limit()}]);
    let s = boot(json!({"prompts": steps}), json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the first prompt", || async { prompts(&s).len() == 1 }).await;
    // The old turn's next write is slow: it is under way when the harness moves on.
    s.host
        .send_slowly(SESSION_SCOPE, Duration::from_millis(200));
    tokio::time::sleep(Duration::from_millis(160)).await;
    s.turn("s1", "t2", json!({"user_entry_id": "e_second"}))
        .await
        .unwrap();
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    assert_eq!(
        (&row["turn_id"], &row["last_message"]["entry_id"]),
        (&json!("t2"), &json!("e_second"))
    );
    tokio::time::sleep(Duration::from_millis(400)).await;
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    assert_eq!(row["last_message"]["entry_id"], "e_second", "{row}");
}

// Prevents: a queued message, which comes as soon as the harness has the report, whose
// row the ended turn then clears.
#[tokio::test]
async fn a_turn_that_only_reports_leaves_the_next_ones_row_alone() {
    let steps = json!([{"updates": [says("Done")]}, {"error": limit()}]);
    let s = boot(json!({"prompts": steps}), json!({}), fast_run()).await;
    // Once the harness has the report, only one write is left: the turn goes off the row.
    let host = std::sync::Arc::downgrade(&s.host);
    s.host.answer_with("harness::turn::report", move |report| {
        if report["kind"] == "completed" && report["turn_id"] == "t1" {
            let host = host.upgrade().ok_or("the host is gone")?;
            host.send_slowly(SESSION_SCOPE, Duration::from_millis(150));
        }
        Ok(json!({"ok": true}))
    });
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let second = json!({"user_entry_id": "e_second"});
    s.turn("s1", "t2", second).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    assert_eq!(row["last_message"]["entry_id"], "e_second", "{row}");
}

// Prevents: an empty prompt.
#[tokio::test]
async fn a_turn_with_neither_a_message_nor_a_retry_is_refused() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    let refused = s.turn("s1", "t1", json!({"message": null})).await;
    assert_eq!(refused.unwrap_err(), "This turn has no message.");
    assert!(prompts(&s).is_empty());
}
