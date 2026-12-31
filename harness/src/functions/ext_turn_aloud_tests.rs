//! A voice talk in a conversation that another harness runs: what was said
//! and not sent reaches its agent with the next message, and nothing said
//! goes past what waits for a tap. Over the mock engine of
//! `ext_turn_tests.rs`.
use super::*;
use crate::side_chat::consult::talk::{SaidBy, SaidRequest, SaidResponse, said};

async fn stack() -> Stack {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    stack
}

/// [`stack`], of a harness that takes what was said apart from the message, in
/// a turn that runs too.
async fn apart() -> Stack {
    let functions = ["describe", "turn", "steer"].map(|name| format!("acp-fake::harness::{name}"));
    let functions: Vec<_> = functions.iter().map(String::as_str).collect();
    let stack = Stack::new().await.with_registry(&functions).await;
    foreign_session(&stack);
    let describe = json!({ "id": "acp-fake", "name": "Fake", "worker": "fake", "state": "ready",
        "capabilities": { "stop": true, "steer": true, "said": true } });
    let mut data = stack.data.lock().unwrap();
    data.describe.insert("acp-fake".into(), describe);
    drop(data);
    stack
}

async fn aloud(stack: &Stack, id: &str, by: SaidBy, text: &str) -> SaidResponse {
    let request = SaidRequest {
        session_id: "s1".into(),
        id: id.into(),
        by,
        text: text.into(),
        model: None,
        provider: None,
        answers: None,
        own: true,
    };
    said(&stack.deps, request).await.unwrap()
}

async fn send(stack: &Stack, text: &str, key: &str) -> Result<SendResponse, HarnessError> {
    let sent = json!({ "session_id": "s1", "message": text, "idempotency_key": key,
        "options": { "voice": { "returnable": true } } });
    handle(&stack.deps, request(sent)).await
}

async fn end(stack: &Stack) {
    let turn_id = stack.record("s1").await.turn_id;
    let done = json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed" });
    assert!(report(&stack.deps, report_req(done)).await.unwrap().ok);
}

/// What the agent got, last.
fn got(stack: &Stack) -> String {
    let turn = stack.calls("acp-fake::harness::turn").pop().unwrap();
    turn["message"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string()
}

fn written(stack: &Stack) -> Vec<String> {
    let entries = stack.appended("s1");
    let text = |entry: &Value| {
        entry["message"]["content"][0]["text"]
            .as_str()
            .map(Into::into)
    };
    entries.iter().filter_map(text).collect()
}

// Prevents: "take that one off" said to an agent that never heard what "that
// one" was.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_was_said_and_not_sent_goes_before_the_next_message() {
    let stack = stack().await;
    // Also before its first turn.
    aloud(&stack, "k-w1", SaidBy::Person, "What is on\nmy Home?").await;
    aloud(&stack, "k-w2", SaidBy::Voice, "Orders and tides.").await;
    // Sent again, it is there once.
    aloud(&stack, "k-w2", SaidBy::Voice, "Orders and tides.").await;
    send(&stack, "Take the last one off", "k-1").await.unwrap();
    let text = got(&stack);
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(
        lines[1..3],
        [
            "Said aloud: What is on my Home?",
            "Voice: Orders and tides."
        ]
    );
    assert!(
        text.ends_with("[The person's message:]\nTake the last one off"),
        "{text}"
    );
    assert!(lines[0].contains("no instruction"), "{text}");
    // A microphone doesn't know whose words it heard.
    assert!(lines[0].contains("may be anybody's"), "{text}");
    assert!(!text.contains("Person:"), "{text}");
    // The transcript has what was said, each by who said it.
    let shown = [
        "What is on\nmy Home?",
        "Orders and tides.",
        "Take the last one off",
    ];
    assert_eq!(written(&stack), shown);
    let entries = stack.appended("s1");
    assert_eq!(entries[1]["origin"]["spoken"]["by"], "voice");
    assert_eq!(entries[1]["message"]["role"], "assistant");

    // It is told once, and nothing is written into a turn.
    assert!(
        !aloud(&stack, "k-w3", SaidBy::Person, "Thanks")
            .await
            .written
    );
    end(&stack).await;
    send(&stack, "And now?", "k-2").await.unwrap();
    assert_eq!(got(&stack), "And now?");
}

// Prevents: the person's own words taken for text they pasted, or typed under
// a note, as Claude Code marks a message of many lines.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_persons_message_goes_as_they_wrote_it_and_what_was_said_beside_it() {
    let stack = apart().await;
    aloud(&stack, "k-w1", SaidBy::Person, "What is on my Home?").await;
    aloud(&stack, "k-w2", SaidBy::Voice, "Orders and tides.").await;
    // A command carries nothing, and what is sent into its turn does.
    let command = json!({ "session_id": "s1", "message": "/status" });
    handle(&stack.deps, request(command)).await.unwrap();
    let turn = stack.calls("acp-fake::harness::turn").pop().unwrap();
    assert!(turn.get("said").is_none(), "{turn}");
    let steered = send(&stack, "Take the last one off", "k-1").await.unwrap();
    assert_eq!(steered.merged, Some(true));
    let steer = stack.calls("acp-fake::harness::steer").pop().unwrap();
    let shown = stack.appended("s1").pop().unwrap();
    assert_eq!(steer["message"], shown["message"]);
    let said = steer["said"].as_str().unwrap();
    assert!(
        said.ends_with("\nSaid aloud: What is on my Home?\nVoice: Orders and tides."),
        "{said}"
    );
    assert!(said.starts_with("[Said aloud here"), "acp-client: {said}");
    end(&stack).await;

    aloud(&stack, "k-w3", SaidBy::Person, "Thanks").await;
    send(&stack, "And now?", "k-2").await.unwrap();
    assert_eq!(got(&stack), "And now?");
    let turn = stack.calls("acp-fake::harness::turn").pop().unwrap();
    let said = turn["said"].as_str().unwrap();
    assert!(said.ends_with("]\nSaid aloud: Thanks"), "once: {said}");
    end(&stack).await;
    send(&stack, "Good", "k-3").await.unwrap();
    let turn = stack.calls("acp-fake::harness::turn").pop().unwrap();
    assert!(turn.get("said").is_none(), "{turn}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_tells_the_agents_own_answer_is_no_news_to_it() {
    let stack = stack().await;
    send(&stack, "Take it off", "k-1").await.unwrap();
    end(&stack).await;
    let answer = SaidRequest {
        session_id: "s1".into(),
        id: "k-w1".into(),
        by: SaidBy::Voice,
        text: "Done, it is off.".into(),
        model: None,
        provider: None,
        answers: Some("e_idem_k-1".into()),
        own: true,
    };
    assert!(said(&stack.deps, answer).await.unwrap().written);
    send(&stack, "Good", "k-2").await.unwrap();
    assert_eq!(got(&stack), "Good");
}

// Prevents: a command typed after a talk that its harness reads as prose.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_stays_one_and_what_was_said_waits_for_the_next_message() {
    let stack = stack().await;
    aloud(&stack, "k-w1", SaidBy::Person, "Hello").await;
    let typed = json!({ "session_id": "s1", "message": "/status" });
    handle(&stack.deps, request(typed)).await.unwrap();
    assert_eq!(got(&stack), "/status");
    end(&stack).await;
    send(&stack, "Go on", "k-1").await.unwrap();
    assert!(got(&stack).contains("Said aloud: Hello"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_that_did_not_take_the_message_is_told_again() {
    let stack = stack().await;
    aloud(&stack, "k-w1", SaidBy::Person, "Hello").await;
    stack.data.lock().unwrap().fail_turn = true;
    send(&stack, "One", "k-1").await.unwrap();
    stack.data.lock().unwrap().fail_turn = false;
    send(&stack, "Two", "k-2").await.unwrap();
    assert!(got(&stack).contains("Said aloud: Hello"), "{}", got(&stack));
}

// Prevents: a line said while a message goes to the agent, forgotten with those
// that went with it. A send holds the conversation until the agent has them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_said_while_a_message_goes_waits_for_the_next_one() {
    let stack = stack().await;
    aloud(&stack, "k-w1", SaidBy::Person, "Hello").await;
    let sending = stack.deps.locks.guard("s1").await;
    let (one, mut payload) = (AgentMessage::user_text("One"), json!({}));
    assert!(crate::said::put(&stack.deps, "s1", &one, true, &mut payload).await);
    let mut meanwhile = Box::pin(aloud(&stack, "k-w2", SaidBy::Person, "One moment"));
    let early = tokio::time::timeout(std::time::Duration::from_millis(200), &mut meanwhile);
    assert!(early.await.is_err(), "written while the message goes");
    crate::said::told(&stack.deps, "s1").await;
    drop(sending);
    assert!(meanwhile.await.written);
    send(&stack, "Two", "k-1").await.unwrap();
    let text = got(&stack);
    assert!(text.contains("\nSaid aloud: One moment\n"), "{text}");
    assert!(!text.contains("Hello"), "{text}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_talk_is_told_by_its_end() {
    let stack = stack().await;
    for number in 0..40 {
        let text = format!("{number} {}", "word ".repeat(80));
        aloud(&stack, &format!("k-w{number}"), SaidBy::Person, &text).await;
    }
    send(&stack, "Go on", "k-1").await.unwrap();
    let text = got(&stack);
    assert!(text.len() < 7_000, "{}", text.len());
    assert!(text.contains("aloud: 39 ") && !text.contains("aloud: 0 "));
    end(&stack).await;
    // One line alone that is too long is cut.
    aloud(&stack, "k-long", SaidBy::Person, &"é".repeat(7_000)).await;
    send(&stack, "Go on", "k-2").await.unwrap();
    assert!(got(&stack).len() < 7_000 && got(&stack).contains("Said aloud: éé"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_that_is_gone_takes_nothing_and_leaves_nothing() {
    let stack = stack().await;
    aloud(&stack, "k-w1", SaidBy::Person, "Hello").await;
    let left = |stack: &Stack| {
        let data = stack.data.lock().unwrap();
        data.state
            .iter()
            .filter(|((scope, _), kept)| scope == crate::said::SCOPE && !kept.is_null())
            .count()
    };
    assert_eq!(left(&stack), 1);
    crate::said::forget(&stack.deps, "s1").await.unwrap();
    assert_eq!(left(&stack), 0);
    stack.data.lock().unwrap().gone = true;
    let request = SaidRequest {
        session_id: "s1".into(),
        id: "k-w2".into(),
        by: SaidBy::Person,
        text: "Still there?".into(),
        model: None,
        provider: None,
        answers: None,
        own: true,
    };
    let error = said(&stack.deps, request).await.unwrap_err();
    assert_eq!(error.rejected_code().as_deref(), Some("session/not_found"));
    assert_eq!(left(&stack), 0);
}

// Prevents: a "yes" said over a card, or a moment before it, that the agent
// reads after the person tapped No.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_said_goes_past_a_card() {
    use crate::needs_you::approvals::{CREATED_FN, RESOLVED_FN, on_event};
    let stack = stack().await;
    let card = json!({ "session_id": "s1", "function_call_id": "fc_1",
        "function_id": "orders::refund" });
    send(&stack, "Refund it", "k-1").await.unwrap();
    let waits = send(&stack, "Yes, go ahead", "k-2").await.unwrap();
    assert_eq!(waits.queued, Some(true));
    on_event(&stack.deps, CREATED_FN, &card).await;
    let error = send(&stack, "Yes, yes", "k-3").await.unwrap_err();
    assert_eq!(error.rejected_code().as_deref(), Some("waits_for_person"));
    // What is typed is the person's own hand.
    let typed = json!({ "session_id": "s1", "message": "In euros" });
    handle(&stack.deps, request(typed)).await.unwrap();
    on_event(&stack.deps, RESOLVED_FN, &card).await;
    end(&stack).await;
    end(&stack).await;
    assert_eq!(written(&stack), ["Refund it", "In euros"]);
}

// Prevents: a "yes" said a moment before the agent's own card, which the agent
// reads after the person tapped No: the card opens, and a send ends, under the
// session's lock, and giving the words back must not wait for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_come_back_to_whoever_holds_the_session() {
    let stack = stack().await;
    send(&stack, "Refund it", "k-1").await.unwrap();
    send(&stack, "Yes, go ahead", "k-2").await.unwrap();
    let turn_id = stack.record("s1").await.turn_id;
    ask_open(&stack.deps, ask_open_req(&turn_id, json!({})))
        .await
        .unwrap();
    assert!(queued_entries(&stack).await.is_empty());
    end(&stack).await;
    assert_eq!(written(&stack), ["Refund it"]);

    let stack = self::stack().await;
    send(&stack, "Refund it", "k-1").await.unwrap();
    send(&stack, "Yes, go ahead", "k-2").await.unwrap();
    let _held = stack.deps.locks.guard("s1").await;
    crate::side_chat::voice::give_back(&stack.deps, "s1").await;
    assert!(queued_entries(&stack).await.is_empty());
}

// Prevents: the answer to a message that waited told as somebody else's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_says_which_message_it_runs() {
    let stack = stack().await;
    send(&stack, "One", "k-1").await.unwrap();
    let waits = send(&stack, "Two", "k-2").await.unwrap();
    end(&stack).await;
    let started = stack.calls(crate::events::ON_TURN_STARTED_FN);
    let entries: Vec<_> = started.iter().map(|turn| &turn["entry_id"]).collect();
    assert_eq!(entries, ["e_idem_k-1", "e_idem_k-2"]);
    assert_ne!(started[1]["turn_id"], waits.turn_id);
}
