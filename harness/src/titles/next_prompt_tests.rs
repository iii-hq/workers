use serde_json::json;

use super::super::tests::{Fake, assistant, entries, untitled, user};
use super::*;

const NOW: i64 = 10_000_000;

/// The asked-for reply at the chat's end, written `ago` before now.
fn chat(ago: i64) -> Vec<Value> {
    let mut reply = assistant("e_reply", "Done. The tests pass.");
    reply["message"]["timestamp"] = json!(NOW - ago);
    vec![user("e_ask", "Fix the build"), reply]
}

fn follows(values: &[Value]) -> Option<String> {
    reply_to_follow(&entries(values), NOW).map(str::to_string)
}

#[test]
fn it_follows_a_fresh_finished_reply_to_a_person() {
    assert_eq!(follows(&chat(1_000)).as_deref(), Some("e_reply"));
    assert_eq!(follows(&chat(FRESH_MS)), None, "an old one");
    assert_eq!(follows(&chat(0)[..1]), None, "no reply yet");
    for (field, value) in [
        ("stop_reason", json!("aborted")),
        ("stop_reason", json!("error")),
        ("stop_reason", json!("function_call")),
        ("streaming", json!(true)),
        ("content", json!([])),
    ] {
        let mut values = chat(0);
        values[1]["message"][field] = value.clone();
        assert_eq!(follows(&values), None, "{field}: {value}");
    }
}

/// Nobody typed what a schedule, an observer or another chat sent.
#[test]
fn it_follows_no_notification_and_no_other_chat() {
    for origin in [
        json!({ "notification": true }),
        json!({ "notification": true, "peer_message": { "v": 1 } }),
    ] {
        let mut values = chat(0);
        values[0]["origin"] = origin.clone();
        assert_eq!(follows(&values), None, "{origin}");
    }
    let mut values = chat(0);
    values[0]["sender"] = json!({ "kind": "session", "session_id": "s_other" });
    assert!(entries(&values)[0].sender.is_some());
    assert_eq!(follows(&values), None);
}

#[test]
fn nobody_types_in_a_sub_agents_or_an_automations_chat() {
    let summary = |over: Value| {
        let mut meta = untitled();
        for (key, value) in over.as_object().unwrap() {
            meta[key] = value.clone();
        }
        serde_json::from_value::<SessionSummary>(meta).unwrap()
    };
    assert!(somebody_types(&summary(json!({ "status": "done" }))));
    for over in [
        json!({ "metadata": { "parent_session_id": "s_root" } }),
        json!({ "metadata": { "side_chat_of": "s_root" } }),
        json!({ "kind": "automation" }),
        json!({ "status": "working" }),
        json!({ "status": "done", "status_reason": "awaiting answer" }),
        json!({ "status": "done", "status_reason": "stopped" }),
        json!({ "status": "error", "status_reason": "the provider is down" }),
    ] {
        assert!(!somebody_types(&summary(over.clone())), "{over}");
    }
}

#[test]
fn only_a_line_somebody_would_send_is_offered() {
    assert_eq!(
        offerable(" Now commit\n it. ").as_deref(),
        Some("Now commit it.")
    );
    assert_eq!(offerable("Ja, mach das").as_deref(), Some("Ja, mach das"));
    for nothing in ["", "-", "…", " -- ", &"word ".repeat(80)] {
        assert_eq!(offerable(nothing), None, "{nothing}");
    }
}

/// Adapted from T3 Code's test of the same name in `promptSuggestion.test.ts`.
#[test]
fn a_sentence_that_there_is_none_is_no_suggestion() {
    for explains in [
        "Next step isn't obvious, so no suggestion.",
        "<system-reminder> is not present; nothing to suggest.",
        "No suggestion.",
        "no suggestions",
        "Nothing to suggest…",
    ] {
        assert_eq!(offerable(explains), None, "{explains}");
    }
    for meant in [
        "Add a test for when autocomplete returns no suggestions.",
        "List errors only; no suggestions.",
        "Change the empty state to “No matches; no suggestions”",
        "Change the empty state to \"No matches; no suggestions\".",
        "Use this exact label: No matches; no suggestions.",
    ] {
        assert_eq!(offerable(meant).as_deref(), Some(meant));
    }
}

/// Only what was written goes along: no call, no result, no notification.
#[test]
fn the_model_gets_the_last_words_only() {
    let mut noise = user("e_n", "[notification] the build is green");
    noise["origin"] = json!({ "notification": true });
    let mut other = user("e_other", "What another chat sent");
    other["sender"] = json!({ "kind": "session", "session_id": "s_other" });
    // Between the two messages that count, so that each would show.
    let mut calls = assistant("e_c", "");
    calls["message"]["content"] = json!([{ "type": "function_call", "id": "c1",
        "function_id": "shell::exec", "arguments": { "command": "SECRET=x make" } }]);
    let values = [
        user("e_0", "far back"),
        assistant("e_1", "old"),
        user("e_2", "Fix it"),
        noise,
        other,
        calls,
        assistant("e_3", "Fixed."),
    ];
    assert_eq!(entries(&values).len(), values.len(), "every one is read");
    assert_eq!(
        conversation::last_words(&entries(&values), 2).as_deref(),
        Some("USER:\nFix it\n\nASSISTANT:\nFixed.")
    );
    assert_eq!(conversation::last_words(&[], 6), None);
}

fn fresh_chat() -> Vec<Value> {
    let mut values = chat(0);
    values[1]["message"]["timestamp"] = json!(AgentMessage::now_ms());
    values
}

async fn fake(draft: Result<Value, String>) -> Fake {
    let fake = Fake::new(untitled()).await;
    let mut data = fake.data.lock().unwrap();
    data.messages = fresh_chat();
    data.written = Some(draft);
    drop(data);
    fake
}

async fn next(fake: &Fake) -> NextPromptResponse {
    let session_id = "s_main".into();
    handle(&fake.deps, NextPromptRequest { session_id })
        .await
        .unwrap()
}

fn draft(text: &str) -> Value {
    json!({ "text": text, "model": "openai-codex::codex/gpt-6-luna",
            "usage": { "input": 300, "output": 8, "cost_usd": 0.000_2 } })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_reply_is_asked_about_once_for_every_client() {
    let fake = fake(Ok(draft("Commit it"))).await;
    let (first, second) = tokio::join!(next(&fake), next(&fake));
    assert_eq!(first.suggestion.as_deref(), Some("Commit it"));
    assert_eq!(first.entry_id.as_deref(), Some("e_reply"));
    assert_eq!(first, second);
    let asked = fake.calls_to("router::draft");
    assert_eq!(
        asked,
        [json!({ "kind": "next-prompt",
                 "text": "USER:\nFix the build\n\nASSISTANT:\nDone. The tests pass." })]
    );
    // A look while a turn runs shows none and forgets nothing.
    for (status, shown) in [("working", None), ("done", Some("Commit it"))] {
        fake.data.lock().unwrap().meta["status"] = json!(status);
        assert_eq!(next(&fake).await.suggestion.as_deref(), shown, "{status}");
    }
    assert_eq!(fake.calls_to("router::draft").len(), 1);
    // The next reply is another question.
    fake.data.lock().unwrap().messages[1]["entry_id"] = json!("e_later");
    assert_eq!(next(&fake).await.entry_id.as_deref(), Some("e_later"));
    assert_eq!(fake.calls_to("router::draft").len(), 2);
}

/// What only the person sees goes to no model, and ends no chat for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_only_the_person_sees_is_not_read() {
    let fake = fake(Ok(draft("Commit it"))).await;
    {
        let mut data = fake.data.lock().unwrap();
        for at in [1, 3] {
            let mut card = assistant(&format!("e_card_{at}"), "For your eyes only");
            card["origin"] = json!({ "person_only": true });
            data.messages.insert(at, card);
        }
    }
    let answer = next(&fake).await;
    assert_eq!(answer.entry_id.as_deref(), Some("e_reply"));
    assert_eq!(
        fake.calls_to("router::draft")[0]["text"],
        "USER:\nFix the build\n\nASSISTANT:\nDone. The tests pass."
    );
}

/// "No idea" is an answer and is kept; a missing router is none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_idea_is_kept_and_a_missing_router_is_asked_again() {
    for (answer, asked) in [
        (Ok(draft("-")), 1),
        (Err("router/bad_answer".to_string()), 1),
        (Err("function_not_found".to_string()), 2),
        (Err("invocation_stopped".to_string()), 2),
        (Err("router/unknown_kind".to_string()), 2),
    ] {
        let fake = fake(answer.clone()).await;
        for _ in 0..2 {
            assert_eq!(next(&fake).await.suggestion, None, "{answer:?}");
        }
        assert_eq!(fake.calls_to("router::draft").len(), asked, "{answer:?}");
    }
}

/// A model that fails or hangs is left alone for a while, by every chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_model_rests_before_any_chat_asks_it_again() {
    let fake = fake(Err("router/no_model".to_string())).await;
    for _ in 0..3 {
        assert_eq!(next(&fake).await, NextPromptResponse::default());
    }
    // Another chat, which has no answer of its own either.
    let session_id = "s_other".into();
    let other = handle(&fake.deps, NextPromptRequest { session_id }).await;
    assert_eq!(other.unwrap(), NextPromptResponse::default());
    assert_eq!(fake.calls_to("router::draft").len(), 1);
    // The rest is over, and the model well again.
    *fake.deps.next_prompts.resting_until.lock().unwrap() = Some(Instant::now());
    fake.data.lock().unwrap().written = Some(Ok(draft("Commit it")));
    assert_eq!(next(&fake).await.suggestion.as_deref(), Some("Commit it"));
    assert_eq!(fake.calls_to("router::draft").len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn turned_off_it_reads_and_sends_nothing() {
    let fake = fake(Ok(draft("Commit it"))).await;
    let mut cfg = (*fake.deps.cfg().await).clone();
    cfg.next_prompt.enabled = false;
    *fake.deps.config.write().await = Arc::new(cfg);
    assert_eq!(next(&fake).await, NextPromptResponse::default());
    assert!(fake.calls_to("router::draft").is_empty());
    assert!(fake.calls_to("session::messages-tail").is_empty());
}
