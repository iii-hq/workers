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
            "message": appended[1]["message"], "user_entry_id": "e_idem_k2",
            "confirm_read": true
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

/// A send of a client that shows held messages, as the console does.
async fn send_from_the_console(stack: &Stack, text: &str, key: &str) -> SendResponse {
    let send = json!({ "session_id": "s1", "message": text, "idempotency_key": key,
        "options": { "hold_on_restart": true } });
    // As the registered function: that is what tells a person from a program.
    crate::functions::send::handle_call(&stack.deps, request(send))
        .await
        .unwrap()
}

// Prevents: a message in the agent's hands twice. Its worker had it and did not say so, or
// the chat could not write it down: it went out again after the turn, or came back to the
// person as not sent, who sent it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_the_agent_may_have_waits_for_the_person() {
    for how in ["error", "not written"] {
        let stack = steering_harness().await;
        let turn = send_from_the_console(&stack, "read the files", "k1")
            .await
            .turn_id;
        match how {
            "error" => stack.data.lock().unwrap().steer = json!("error"),
            _ => stack.data.lock().unwrap().fail_append_of = Some("e_idem_k2"),
        }

        let second = send_from_the_console(&stack, "end with BANANA", "k2").await;

        assert_eq!((second.queued, second.merged), (Some(true), None), "{how}");
        let waits = |rows: Vec<QueuedMessage>| {
            rows.into_iter()
                .map(|row| (row.entry_id, row.held, row.held_for))
                .collect::<Vec<_>>()
        };
        let held = [(
            "e_idem_k2".to_string(),
            true,
            Some(crate::held_queue::HeldFor::Unconfirmed),
        )];
        assert_eq!(waits(queued(&stack).await), held, "{how}");

        // Neither the turn's end nor the same send once more gives it to the agent again.
        stack.data.lock().unwrap().fail_append_of = None;
        reports(&stack, &turn, json!({ "kind": "completed" })).await;
        let again = send_from_the_console(&stack, "end with BANANA", "k2").await;
        assert_eq!(again.deduplicated, Some(true), "{how}");
        assert_eq!(waits(queued(&stack).await), held, "{how}");
        assert_eq!(stack.calls(STEER).len(), 1, "{how}");
        assert_eq!(stack.calls(TURN).len(), 1, "{how}");

        // The agent had read it after all: it is in the chat, and nothing waits.
        reports(&stack, &turn, json!({ "read": ["e_idem_k2"] })).await;
        assert!(queued(&stack).await.is_empty(), "{how}");
        let chat = stack.appended("s1");
        let ids: Vec<_> = chat.iter().map(|e| e["entry_id"].clone()).collect();
        assert_eq!(ids, ["e_idem_k1", "e_idem_k2"], "{how}");
        let read = json!([{ "entry_id": "e_idem_k2", "state": "read" }]);
        assert_eq!(marks(&stack).await, read, "{how}");
    }
}

// Prevents: a message in the agent's hands twice, because the harness died right after its
// worker got it, and the client, which heard nothing, sent it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_repeated_after_a_crash_in_the_hand_over_waits_for_the_person() {
    for ended in [false, true] {
        let stack = steering_harness().await;
        let turn = send_from_the_console(&stack, "read the files", "k1")
            .await
            .turn_id;
        // As far as it had come: noted, and the worker has it.
        let given = crate::steered::Given {
            message: AgentMessage::user_text("end with BANANA"),
            origin: None,
            sender: None,
        };
        crate::steered::offered(&stack.deps, "s1", &turn, "e_idem_k2", given)
            .await
            .unwrap();
        if ended {
            reports(&stack, &turn, json!({ "kind": "completed" })).await;
        }

        let again = send_from_the_console(&stack, "end with BANANA", "k2").await;

        assert_eq!((again.queued, again.merged), (Some(true), None), "{ended}");
        let rows = queued(&stack).await;
        assert_eq!(rows.len(), 1, "{ended}");
        assert_eq!(
            (rows[0].entry_id.as_str(), rows[0].held_for),
            ("e_idem_k2", Some(crate::held_queue::HeldFor::Unconfirmed)),
            "{ended}"
        );
        assert!(stack.calls(STEER).is_empty(), "{ended}");
        assert_eq!(stack.calls(TURN).len(), 1, "{ended}");

        reports(&stack, &turn, json!({ "read": ["e_idem_k2"] })).await;
        assert!(queued(&stack).await.is_empty(), "{ended}");
        assert_eq!(stack.appended("s1").len(), 2, "{ended}");
    }
}

// Prevents: a message the agent gets although nothing would tell so after a crash.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_cannot_be_noted_waits_for_the_end_of_the_turn() {
    let stack = steering_harness().await;
    send_from_the_console(&stack, "read the files", "k1").await;
    stack.data.lock().unwrap().fail_steered_set = true;

    let sent = send_from_the_console(&stack, "end with BANANA", "k2").await;

    assert_eq!((sent.queued, sent.merged), (Some(true), None));
    assert!(stack.calls(STEER).is_empty());
    assert!(!queued(&stack).await[0].held);
}

// Prevents: a message that counts as one the agent may have, although its worker said no.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_the_worker_turned_away_is_an_ordinary_one() {
    let stack = steering_harness().await;
    send_from_the_console(&stack, "read the files", "k1").await;
    stack.data.lock().unwrap().steer = json!({ "accepted": false });
    send_from_the_console(&stack, "end with BANANA", "k2").await;
    let id = ["e_idem_k2".to_string()];
    let given = crate::steered::given(&stack.deps, "s1", &id).await;
    assert!(given.unwrap().is_empty());
    assert!(!queued(&stack).await[0].held);
}

// Prevents: a message that waits for good although the agent has read it, because an earlier
// turn it was sent into says only now that it never got it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn that_an_earlier_turn_never_got_it_says_nothing_of_this_one() {
    let stack = steering_harness().await;
    let first = send_from_the_console(&stack, "read the files", "k1")
        .await
        .turn_id;
    stack.data.lock().unwrap().steer = json!("error");
    send_from_the_console(&stack, "end with BANANA", "k2").await;
    reports(&stack, &first, json!({ "kind": "completed" })).await;
    let second = send_from_the_console(&stack, "and the tests", "k3")
        .await
        .turn_id;
    assert_ne!(first, second);
    let now = json!({ "session_id": "s1", "entry_id": "e_idem_k2" });
    let now = serde_json::from_value(now).unwrap();
    crate::functions::send_queued::handle(&stack.deps, now)
        .await
        .unwrap();
    assert_eq!(stack.calls(STEER).len(), 2);

    reports(&stack, &first, json!({ "lost": ["e_idem_k2"] })).await;
    assert_eq!(queued(&stack).await.len(), 1);
    reports(&stack, &second, json!({ "read": ["e_idem_k2"] })).await;
    assert!(queued(&stack).await.is_empty());
}

// Prevents: the words of a message the agent may have forgotten, because many others joined
// a turn after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_the_agent_may_have_outlasts_the_marks_of_a_hundred_others() {
    let stack = steering_harness().await;
    let given = crate::steered::Given {
        message: AgentMessage::user_text("end with BANANA"),
        origin: None,
        sender: None,
    };
    crate::steered::offered(&stack.deps, "s1", "t1", "e_open", given)
        .await
        .unwrap();
    for at in 0..101 {
        let id = format!("e_{at}");
        crate::steered::taken(&stack.deps, "s1", "t1", &id, false).await;
    }
    let id = ["e_open".to_string()];
    let given = crate::steered::given(&stack.deps, "s1", &id).await;
    assert_eq!(given.unwrap().len(), 1);
    let marks = crate::steered::list(&stack.deps, "s1", None).await;
    assert_eq!(marks.len(), 99);
    assert_eq!(marks[0].entry_id, "e_2");
}

// Prevents: the message out again although the news that it was read came in time, and words
// the person wrote into it shown as read by an agent that never got them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_was_let_go_is_taken_back_once_the_agent_has_read_it() {
    let stack = steering_harness().await;
    let turn = send_from_the_console(&stack, "read the files", "k1")
        .await
        .turn_id;
    stack.data.lock().unwrap().steer = json!("error");
    send_from_the_console(&stack, "end with BANANA", "k2").await;
    let edit = json!({ "session_id": "s1", "entry_id": "e_idem_k2", "message": "end with KIWI" });
    let edit = serde_json::from_value(edit).unwrap();
    let edited = crate::functions::send::edit_queued(&stack.deps, edit).await;
    assert!(!edited.unwrap().updated);
    let resume = serde_json::from_value(json!({ "session_id": "s1" })).unwrap();
    let resumed = crate::held_queue::resume(&stack.deps, resume).await;
    assert_eq!(resumed.unwrap().resumed, 1);

    reports(&stack, &turn, json!({ "read": ["e_idem_k2"] })).await;

    assert!(queued(&stack).await.is_empty());
    let chat = stack.appended("s1");
    assert_eq!(chat.len(), 2);
    assert!(chat[1].to_string().contains("BANANA"), "{}", chat[1]);
    reports(&stack, &turn, json!({ "kind": "completed" })).await;
    assert_eq!(stack.calls(TURN).len(), 1);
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

async fn marks(stack: &Stack) -> Value {
    let report = crate::functions::status::handle(
        &stack.deps,
        crate::functions::status::StatusRequest {
            session_id: "s1".into(),
            verbose: true,
        },
    );
    serde_json::to_value(report.await.unwrap().unwrap()).unwrap()["steered"].clone()
}

async fn reports(stack: &Stack, turn: &str, more: Value) -> TurnReportResponse {
    let mut report = json!({ "session_id": "s1", "turn_id": turn, "kind": "progress" });
    let fields = more.as_object().unwrap().clone();
    report.as_object_mut().unwrap().extend(fields);
    crate::functions::ext_turn::report(&stack.deps, report_req(report))
        .await
        .unwrap()
}

// Prevents: a person who can't tell whether the agent has what they sent into its turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_sent_into_the_turn_says_whether_the_agent_has_read_it() {
    let stack = steering_harness().await;
    stack.data.lock().unwrap().steer = json!({ "accepted": true, "confirms_read": true });
    let turn = send_text(&stack, "read the files", "k1").await.turn_id;
    assert_eq!(marks(&stack).await, Value::Null);
    send_text(&stack, "end with BANANA", "k2").await;
    send_text(&stack, "and with KIWI", "k3").await;
    let row =
        |key: &str, state: &str| json!({ "entry_id": format!("e_idem_{key}"), "state": state });
    assert_eq!(
        marks(&stack).await,
        json!([row("k2", "waiting"), row("k3", "waiting")])
    );

    // The turn's own message and one of nobody are passed over.
    let read = json!({ "read": ["e_idem_k2", "e_idem_k1", "e_nobody"] });
    assert!(reports(&stack, &turn, read).await.ok);
    assert_eq!(
        marks(&stack).await,
        json!([row("k2", "read"), row("k3", "waiting")])
    );

    let end = json!({ "kind": "completed", "status": "cancelled" });
    assert!(reports(&stack, &turn, end).await.ok);
    assert_eq!(
        marks(&stack).await,
        json!([row("k2", "read"), row("k3", "unconfirmed")])
    );

    // Claude Code runs what was typed for it after the Stop: the turn is over, the mark is not.
    assert!(
        reports(&stack, &turn, json!({ "read": ["e_idem_k3"] }))
            .await
            .stale
    );
    assert_eq!(
        marks(&stack).await,
        json!([row("k2", "read"), row("k3", "read")])
    );
    // They outlive the next turn.
    send_text(&stack, "again", "k4").await;
    assert_eq!(
        marks(&stack).await,
        json!([row("k2", "read"), row("k3", "read")])
    );
}

// Prevents: "waiting to be read" beside the worker's own words that the message is lost, and a
// mark that waits for ever because the next turn began at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_the_worker_could_not_hand_over_says_so_at_once() {
    let stack = steering_harness().await;
    stack.data.lock().unwrap().steer = json!({ "accepted": true, "confirms_read": true });
    let turn = send_text(&stack, "read the files", "k1").await.turn_id;
    send_text(&stack, "end with BANANA", "k2").await;
    let mark = |state: &str| json!([{ "entry_id": "e_idem_k2", "state": state }]);

    let lost = json!({ "lost": ["e_idem_k2"] });
    assert!(reports(&stack, &turn, lost.clone()).await.ok);
    assert_eq!(marks(&stack).await, mark("unconfirmed"));
    // It got there after all, and that stands.
    reports(&stack, &turn, json!({ "read": ["e_idem_k2"] })).await;
    reports(&stack, &turn, lost).await;
    assert_eq!(marks(&stack).await, mark("read"));
}

// Prevents: a message the agent has read that "may not have arrived" for good, because the
// harness could not write it down and answered as if it had; and a turn left running for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_report_that_could_not_be_noted_is_refused_so_the_worker_repeats_it() {
    let stack = steering_harness().await;
    stack.data.lock().unwrap().steer = json!({ "accepted": true, "confirms_read": true });
    let turn = send_text(&stack, "read the files", "k1").await.turn_id;
    send_text(&stack, "end with BANANA", "k2").await;
    let read = |kind: &str| {
        report_req(json!({ "session_id": "s1", "turn_id": turn, "kind": kind,
            "read": ["e_idem_k2"] }))
    };
    let report = crate::functions::ext_turn::report;

    stack.data.lock().unwrap().fail_steered_set = true;
    assert!(report(&stack.deps, read("progress")).await.is_err());
    assert!(report(&stack.deps, read("completed")).await.unwrap().ok);
    assert_eq!(stack.record("s1").await.status, TurnStatus::Completed);

    stack.data.lock().unwrap().fail_steered_set = false;
    assert!(report(&stack.deps, read("progress")).await.unwrap().stale);
    let mark = json!([{ "entry_id": "e_idem_k2", "state": "read" }]);
    assert_eq!(marks(&stack).await, mark);
}

// Prevents: a message in the agent's hands twice, because the harness went down between
// handing it over and noting the send, and the page sent it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_that_joined_the_turn_is_known_again_without_its_note() {
    let stack = steering_harness().await;
    let turn = send_text(&stack, "read the files", "k1").await.turn_id;
    send_text(&stack, "end with BANANA", "k2").await;
    let note = (crate::state::IDEM_SCOPE.to_string(), "k2".to_string());
    assert!(stack.data.lock().unwrap().state.remove(&note).is_some());

    let again = send_text(&stack, "end with BANANA", "k2").await;

    assert_eq!((again.deduplicated, again.turn_id), (Some(true), turn));
    assert_eq!(stack.calls(STEER).len(), 1);
}

// Prevents: "waiting to be read" for ever, from a worker that never tells.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_claimed_for_a_worker_that_does_not_tell() {
    let stack = steering_harness().await;
    let turn = send_text(&stack, "read the files", "k1").await.turn_id;
    send_text(&stack, "end with BANANA", "k2").await;
    let joined = json!([{ "entry_id": "e_idem_k2", "state": "joined" }]);
    assert_eq!(marks(&stack).await, joined);

    reports(&stack, &turn, json!({ "kind": "completed" })).await;
    assert_eq!(marks(&stack).await, joined);
}

#[path = "ext_turn_send_queued_tests.rs"]
mod send_queued;

#[path = "ext_turn_repick_tests.rs"]
mod repick;
