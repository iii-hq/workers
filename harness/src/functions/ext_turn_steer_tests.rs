//! A send while a foreign turn runs, taken into that turn by a harness that
//! declares `steer` (chat-harnesses H24), over the mock engine of
//! `ext_turn_tests.rs`.
use super::*;

const STEER: &str = "cc-steer::harness::steer";
const TURN: &str = "cc-steer::harness::turn";

/// A harness that declares `steer`, as provider-claude-code's does, for
/// session `s1`.
pub(super) async fn steering_harness() -> Stack {
    let stack = Stack::new()
        .await
        .with_registry(&[
            "cc-steer::harness::describe",
            "cc-steer::harness::turn",
            "cc-steer::harness::steer",
        ])
        .await;
    {
        let mut data = stack.data.lock().unwrap();
        data.describe.insert(
            "cc-steer".into(),
            json!({"id":"cc-steer","name":"Claude Code","worker":"provider-claude-code",
                "state":"ready","capabilities":{"stop":true,"steer":true}}),
        );
        data.harness = json!("cc-steer");
    }
    stack
}

async fn send_text(stack: &Stack, text: &str, key: &str) -> SendResponse {
    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": text, "idempotency_key": key })),
    )
    .await
    .unwrap()
}

async fn queued(stack: &Stack) -> Vec<QueuedMessage> {
    crate::state::list_queued(&stack.deps.iii, "s1", 1000)
        .await
        .unwrap()
}

// Prevents: a message sent while Claude Code works waiting for the whole
// turn to end, where iii's loop and Claude Code's own terminal hand it to the
// agent at its next step.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_while_a_steerable_turn_runs_is_taken_into_it() {
    let stack = steering_harness().await;
    let first = send_text(&stack, "read the files", "k1").await;
    assert!(stack.record("s1").await.steer);

    let steered = send_text(&stack, "end with BANANA", "k2").await;

    assert_eq!(steered.merged, Some(true));
    assert_eq!(steered.queued, None);
    assert_eq!(steered.turn_id, first.turn_id);
    let appended = stack.appended("s1");
    assert_eq!(
        appended
            .iter()
            .map(|e| e["entry_id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["e_idem_k1", "e_idem_k2"]
    );
    assert_eq!(
        stack.calls(STEER),
        vec![json!({
            "session_id": "s1", "turn_id": first.turn_id, "harness": "cc-steer",
            "message": appended[1]["message"], "user_entry_id": "e_idem_k2"
        })]
    );
    assert!(queued(&stack).await.is_empty());
    assert_eq!(stack.calls(TURN).len(), 1);
    let record = stack.record("s1").await;
    assert_eq!(record.turn_id, first.turn_id);
    assert_eq!(record.status, TurnStatus::Running);

    // The turn ends once, and nothing is left to start after it.
    let ended = report(
        &stack.deps,
        serde_json::from_value(json!({
            "session_id": "s1", "turn_id": first.turn_id, "kind": "completed",
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert!(ended.ok);
    assert_eq!(stack.record("s1").await.status, TurnStatus::Completed);
    assert_eq!(stack.calls(TURN).len(), 1);
    assert_eq!(stack.appended("s1").len(), 2);
}

// Prevents: a message lost, or shown in the transcript ahead of its turn,
// when the worker cannot take it now (its turn is ending, its agent still
// starts).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_the_worker_does_not_take_waits_in_the_queue() {
    for answer in [json!({"accepted": false}), json!("error"), json!({})] {
        let stack = steering_harness().await;
        let first = send_text(&stack, "read the files", "k1").await;
        stack.data.lock().unwrap().steer = answer.clone();

        let second = send_text(&stack, "end with BANANA", "k2").await;

        assert_eq!(second.queued, Some(true), "{answer}");
        assert_eq!(second.merged, None, "{answer}");
        assert_eq!(second.turn_id, first.turn_id);
        assert_eq!(stack.calls(STEER).len(), 1, "{answer}");
        assert_eq!(stack.appended("s1").len(), 1, "{answer}");
        let rows = queued(&stack).await;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].entry_id, "e_idem_k2");
    }
}

// Prevents: a send that hangs on a worker that does not answer, holding the
// session lock and the person's composer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_steer_that_does_not_answer_leaves_the_send_to_the_queue() {
    let stack = steering_harness().await;
    send_text(&stack, "read the files", "k1").await;
    stack.data.lock().unwrap().steer = json!("hang");

    let started = std::time::Instant::now();
    let second = send_text(&stack, "end with BANANA", "k2").await;

    assert!(
        started.elapsed() < Duration::from_millis(STEER_TIMEOUT_MS + 2_000),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(second.queued, Some(true));
    assert_eq!(stack.calls(STEER).len(), 1);
    assert_eq!(stack.appended("s1").len(), 1);
    assert_eq!(queued(&stack).await.len(), 1);
}

// Prevents: a send handed to a function a harness never registered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_without_steer_is_never_asked() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "first" })),
    )
    .await
    .unwrap();
    assert!(!stack.record("s1").await.steer);

    let second = handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "second" })),
    )
    .await
    .unwrap();

    assert_eq!(second.queued, Some(true));
    let calls = stack.data.lock().unwrap().calls.clone();
    assert!(
        !calls.iter().any(|(f, _)| f.ends_with("::harness::steer")),
        "{calls:?}"
    );
}

// Prevents: a turn that started before its worker declared `steer` (an
// older worker, restarted since) handed a message it cannot take.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_turn_record_decides_not_the_harness_s_description_now() {
    let stack = steering_harness().await;
    stack
        .data
        .lock()
        .unwrap()
        .describe
        .get_mut("cc-steer")
        .unwrap()["capabilities"] = json!({"stop": true});
    send_text(&stack, "read the files", "k1").await;
    assert!(!stack.record("s1").await.steer);
    // The worker now declares it; the route is read again.
    stack
        .data
        .lock()
        .unwrap()
        .describe
        .get_mut("cc-steer")
        .unwrap()["capabilities"] = json!({"stop": true, "steer": true});
    let stack = stack
        .with_registry(&[
            "cc-steer::harness::describe",
            "cc-steer::harness::turn",
            "cc-steer::harness::steer",
        ])
        .await;

    let second = send_text(&stack, "end with BANANA", "k2").await;

    assert_eq!(second.queued, Some(true));
    assert!(stack.calls(STEER).is_empty());
}

// Prevents: a message typed into an agent the person just stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_being_stopped_takes_nothing_in() {
    let stack = steering_harness().await;
    let first = send_text(&stack, "read the files", "k1").await;
    stop_with_deadline(
        &stack.deps,
        &StopRequest {
            session_id: "s1".into(),
            turn_id: Some(first.turn_id.clone()),
            ..Default::default()
        },
        None,
        60_000,
    )
    .await
    .unwrap();

    let second = send_text(&stack, "end with BANANA", "k2").await;

    assert_eq!(second.queued, Some(true));
    assert!(stack.calls(STEER).is_empty());
}

// Prevents: a steered message that overtakes one already waiting in the
// queue, so the agent reads the two out of the person's order.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_behind_queued_messages_waits_behind_them() {
    let stack = steering_harness().await;
    send_text(&stack, "read the files", "k1").await;
    stack.data.lock().unwrap().steer = json!({"accepted": false});
    assert_eq!(send_text(&stack, "second", "k2").await.queued, Some(true));
    stack.data.lock().unwrap().steer = Value::Null;

    let third = send_text(&stack, "third", "k3").await;

    assert_eq!(third.queued, Some(true));
    assert_eq!(stack.calls(STEER).len(), 1);
    let rows = queued(&stack).await;
    assert_eq!(
        rows.iter().map(|r| r.entry_id.as_str()).collect::<Vec<_>>(),
        ["e_idem_k2", "e_idem_k3"]
    );
}

// Prevents: a client's retry of a steered send typing the message twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repeated_steered_send_answers_its_first_response() {
    let stack = steering_harness().await;
    let first = send_text(&stack, "read the files", "k1").await;
    let steered = send_text(&stack, "end with BANANA", "k2").await;

    let again = send_text(&stack, "end with BANANA", "k2").await;

    assert_eq!(again.deduplicated, Some(true));
    assert_eq!(again.turn_id, first.turn_id);
    assert_eq!(steered.turn_id, first.turn_id);
    assert_eq!(stack.calls(STEER).len(), 1);
    assert_eq!(stack.appended("s1").len(), 2);
}

// Prevents: a notification (from an observer) typed into a busy agent:
// notifications keep waiting for the turn to end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notification_is_queued_not_steered() {
    let stack = steering_harness().await;
    let first = send_text(&stack, "read the files", "k1").await;

    let outcome = inject(
        &stack.deps,
        "s1",
        AgentMessage::user_text("a child finished"),
        Some("e_note_1"),
        Marks::default(),
    )
    .await
    .unwrap();

    assert!(outcome.queued && !outcome.merged);
    assert_eq!(outcome.turn_id, first.turn_id);
    assert!(stack.calls(STEER).is_empty());
}

async fn tells(stack: &Stack, entry_id: &str, origin: Value) {
    let marks = Marks {
        origin: Some(&origin),
        ..Marks::default()
    };
    let text = AgentMessage::user_text("something happened");
    let outcome = inject(&stack.deps, "s1", text, Some(entry_id), marks).await;
    assert!(outcome.unwrap().queued);
    // The queue is in the order of its milliseconds.
    tokio::time::sleep(Duration::from_millis(2)).await;
}

async fn news(stack: &Stack, entry_id: &str) {
    let origin = json!({ "notification": true, "binding": "sub_1" });
    tells(stack, entry_id, origin).await;
}

async fn sub_agent_ends(stack: &Stack, entry_id: &str) {
    let origin = json!({ "notification": true, "binding": "sub_2", "child_report": {} });
    tells(stack, entry_id, origin).await;
}

// Prevents: a message kept from the running turn because an observer told something
// during it; or one that overtakes what a sub-agent reported.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_news_that_waits_lets_a_send_into_the_turn() {
    let stack = steering_harness().await;
    send_text(&stack, "read the files", "k1").await;
    news(&stack, "e_news").await;

    let steered = send_text(&stack, "end with BANANA", "k2").await;
    assert_eq!(steered.merged, Some(true));
    assert_eq!(stack.calls(STEER).len(), 1);

    sub_agent_ends(&stack, "e_report").await;
    let behind = send_text(&stack, "and then?", "k3").await;
    assert_eq!(behind.queued, Some(true));
    assert_eq!(stack.calls(STEER).len(), 1);
}

// Prevents: a person's message that waits until the agent has had a turn for each thing
// an observer told before it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_starts_before_the_news_that_piled_up() {
    let stack = steering_harness().await;
    stack.data.lock().unwrap().steer = json!({ "accepted": false });
    send_text(&stack, "read the files", "k1").await;
    news(&stack, "e_news_1").await;
    sub_agent_ends(&stack, "e_report").await;
    news(&stack, "e_news_2").await;
    send_text(&stack, "first", "k2").await;
    tokio::time::sleep(Duration::from_millis(2)).await;
    send_text(&stack, "second", "k3").await;

    let order = ["e_report", "e_idem_k2", "e_idem_k3", "e_news_1", "e_news_2"];
    let ask = json!({ "session_id": "s1", "verbose": true });
    let status =
        crate::functions::status::handle(&stack.deps, serde_json::from_value(ask).unwrap());
    let listed = status.await.unwrap().unwrap().queued.unwrap();
    let listed: Vec<&str> = listed.iter().map(|row| row.entry_id.as_str()).collect();
    assert_eq!(listed, order);

    for _ in order {
        let turn_id = stack.record("s1").await.turn_id;
        let end = json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed" });
        report(&stack.deps, serde_json::from_value(end).unwrap())
            .await
            .unwrap();
    }
    let turns = stack.calls(TURN);
    let started: Vec<&str> = turns[1..]
        .iter()
        .map(|turn| turn["user_entry_id"].as_str().unwrap())
        .collect();
    assert_eq!(started, order);
}

// Prevents: the worker's own send (a prompt typed in its terminal, a turn it
// opens for output its agent started by itself) handed back to it as a
// message to type.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_from_the_harness_s_own_worker_is_not_steered() {
    let stack = steering_harness().await;
    let first = send_text(&stack, "read the files", "k1").await;
    let caller = iii_sdk::InvocationCtx {
        function_id: "harness::send".into(),
        invocation_id: "i".into(),
        caller: Some(iii_sdk::Caller {
            worker_name: Some("provider-claude-code".into()),
            ..Default::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    };

    let own = iii_sdk::scope(caller, send_text(&stack, "a notification", "cc_notify_1")).await;

    assert_eq!(own.queued, Some(true));
    assert_eq!(own.turn_id, first.turn_id);
    assert!(stack.calls(STEER).is_empty());
}
