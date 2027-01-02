use super::*;
use crate::functions::ext_turn::tests::{Stack, foreign_session, report_req, request, start};
use crate::functions::ext_turn::{self, TurnReportRequest};
use crate::functions::send::{self, SendResponse, handle_call};
use crate::functions::switch::tests::{observer, store_observer};
use crate::types::turn::{SkillAck, TurnStatus};

const TIMEOUT: u64 = 1_000;

#[test]
fn the_command_stands_alone_in_any_case() {
    for text in ["/clear", " /clear\n", "/Clear", "/CLEAR"] {
        assert!(is_command(text), "{text}");
    }
    for text in [
        "/clear the table",
        "please /clear",
        "/clearance",
        "clear",
        "",
    ] {
        assert!(!is_command(text), "{text}");
    }
}

#[test]
fn a_line_counts_only_for_what_came_before_it() {
    let entry = |id: &str, data: Value| -> LoadedEntry {
        let custom = json!({ "custom_type": COMPACTION, "data": data });
        serde_json::from_value(json!({ "entry_id": id, "custom": custom })).unwrap()
    };
    let summary = json!({ "summary": "s", "tail_start_entry_id": null, "timestamp": 90 });
    // The fresh session was compacted since.
    let path = [entry("l1", line(50)), entry("c1", summary.clone())];
    assert!(drawn_after(&path, 40) && drawn_after(&path, 50));
    assert!(!drawn_after(&path, 60));
    assert!(!drawn_after(&[entry("c1", summary)], 40));
}

/// As a person's client sends it: every message under a key of its own.
async fn clear(stack: &Stack) -> Result<SendResponse, HarnessError> {
    let key = uuid::Uuid::new_v4().to_string();
    let clear = json!({ "session_id": "s1", "message": "/Clear", "idempotency_key": key });
    handle_call(&stack.deps, request(clear)).await
}

/// The `reason` a clear was refused with; no line stands in the chat.
async fn refusal(stack: &Stack) -> String {
    let error = clear(stack).await.unwrap_err();
    assert!(lines(stack).is_empty());
    let error: Value = serde_json::from_str(&error.to_string()).unwrap();
    assert_eq!(error["code"], "clear_refused");
    error["reason"].as_str().unwrap().to_string()
}

fn lines(stack: &Stack) -> Vec<Value> {
    let mut entries = stack.appended("s1");
    entries.retain(|entry| entry["custom"]["data"][CLEARED] == true);
    entries
}

/// A chat an agent's worker runs, which can let go of it.
async fn agents_chat() -> Stack {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let described = json!({ "id": "acp-fake", "name": "Fake", "worker": "fake",
        "state": "ready", "capabilities": { "clear": true } });
    {
        let mut data = stack.data.lock().unwrap();
        data.describe.insert("acp-fake".into(), described);
    }
    stack
}

async fn ends(stack: &Stack, turn: &str, end: Value) {
    let mut report = json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" });
    for (key, value) in end.as_object().unwrap() {
        report[key] = value.clone();
    }
    let report: TurnReportRequest = report_req(report);
    ext_turn::report(&stack.deps, report).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agents_chat_goes_on_with_a_fresh_session() {
    let stack = agents_chat().await;
    // Its message never reached the agent: the harness would hand it over
    // again with the next one.
    let turn = start(&stack, "Old secret").await;
    let undelivered = json!({ "status": "failed", "reason": "no agent", "undelivered": true });
    ends(&stack, &turn, undelivered).await;
    assert!(stack.record("s1").await.undelivered_entry_id.is_some());

    let answer = clear(&stack).await.unwrap();
    assert_eq!(answer.cleared, Some(true));
    assert_eq!(stack.calls("acp-fake::harness::release").len(), 1);
    assert_eq!(lines(&stack).len(), 1);
    assert_eq!(stack.record("s1").await.undelivered_entry_id, None);
    // No turn ran for the command, and nothing was said since.
    assert_eq!(stack.calls("acp-fake::harness::turn").len(), 1);
    assert_eq!(clear(&stack).await.unwrap().cleared, Some(false));
    assert_eq!(stack.calls("acp-fake::harness::release").len(), 1);
    assert_eq!(lines(&stack).len(), 1);

    start(&stack, "New topic").await;
    let turns = stack.calls("acp-fake::harness::turn");
    assert_eq!(turns.len(), 2);
    assert!(turns[1]["message"].to_string().contains("New topic"));
    let earlier = crate::handoff::HandoffRequest {
        session_id: "s1".into(),
        before_entry_id: turns[1]["user_entry_id"].as_str().unwrap().into(),
    };
    let told = crate::handoff::render(&stack.deps, earlier).await.unwrap();
    assert_eq!(told, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_clear_that_would_lose_something_is_refused_and_draws_no_line() {
    let stack = agents_chat().await;
    let turn = start(&stack, "Hello").await;
    ends(&stack, &turn, json!({})).await;

    let busy = json!({ "status": "busy", "reason": "background" });
    stack.data.lock().unwrap().release = busy;
    assert_eq!(refusal(&stack).await, "agent_busy");
    stack.data.lock().unwrap().fail_release = true;
    assert_eq!(refusal(&stack).await, "release_failed");
    stack.data.lock().unwrap().fail_release = false;
    stack.data.lock().unwrap().release = Value::Null;

    let ask = serde_json::from_value(json!({ "questions": [{ "header": "Builds",
        "question": "How?", "options": [{ "label": "Isolate" }, { "label": "Allow" }] }] }))
    .unwrap();
    crate::ask_store::accept(&stack.deps, "s1", &turn, "q1", &ask)
        .await
        .unwrap();
    assert_eq!(refusal(&stack).await, "open_card");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_on_its_way_never_lands_above_the_line() {
    let stack = agents_chat().await;
    let arriving = stack.deps.arriving.enter("s1");
    assert_eq!(refusal(&stack).await, "turn_running");
    drop(arriving);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_fresh_agent_is_told_once_what_still_runs() {
    let stack = agents_chat().await;
    let turn = start(&stack, "Old secret").await;
    ends(&stack, &turn, json!({})).await;
    store_observer(&stack, &observer("CI of the login fix", 2)).await;
    assert_eq!(clear(&stack).await.unwrap().cleared, Some(true));
    // Being told is nothing said: the session is still fresh.
    assert_eq!(clear(&stack).await.unwrap().cleared, Some(false));
    start(&stack, "New topic").await;
    let turns = stack.calls("acp-fake::harness::turn");
    let earlier = crate::handoff::HandoffRequest {
        session_id: "s1".into(),
        before_entry_id: turns[1]["user_entry_id"].as_str().unwrap().into(),
    };
    let told = crate::handoff::render(&stack.deps, earlier).await.unwrap();
    let told = told.unwrap().text;
    assert_eq!(told.matches("CI of the login fix").count(), 1, "{told}");
    assert!(!told.contains("Old secret"), "{told}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repeated_clear_is_answered_like_the_first() {
    let stack = agents_chat().await;
    let turn = start(&stack, "Hello").await;
    ends(&stack, &turn, json!({})).await;
    let send = || {
        let keyed = json!({ "session_id": "s1", "message": "/clear", "idempotency_key": "k" });
        handle_call(&stack.deps, request(keyed))
    };
    assert_eq!(send().await.unwrap().cleared, Some(true));
    // Its idempotency record was lost.
    stack
        .data
        .lock()
        .unwrap()
        .state
        .retain(|(scope, _), _| !scope.contains("idem"));
    let again = send().await.unwrap();
    assert_eq!(
        (again.deduplicated, again.cleared),
        (Some(true), Some(true))
    );
    assert_eq!(stack.calls("acp-fake::harness::release").len(), 1);
}

/// The harness dies after a waiting send drew its line and wrote its message,
/// and starts it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_that_starts_again_keeps_its_own_line() {
    let stack = agents_chat().await;
    let turn = start(&stack, "Old secret").await;
    ends(&stack, &turn, json!({})).await;
    let route = crate::functions::harnesses::resolve_route(&stack.deps, None, Some("s1"));
    let (crate::functions::harnesses::Route::Foreign(target), _) = route.await.unwrap() else {
        panic!("another harness runs the chat")
    };
    let begin = || begin(&stack.deps, "s1", Some(&target), "e_q_1", false);
    assert!(begin().await.unwrap());
    let message = json!({ "entry_id": "e_q_1", "message": { "role": "user",
        "content": [{ "type": "text", "text": "New topic" }], "timestamp": 1 } });
    {
        let mut data = stack.data.lock().unwrap();
        data.messages.get_mut("s1").unwrap().push(message);
    }
    assert!(!begin().await.unwrap());
    assert_eq!(lines(&stack).len(), 1);
    assert_eq!(stack.calls("acp-fake::harness::release").len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_nobody_waits_for_is_said_once_per_attempt() {
    let stack = agents_chat().await;
    let error = refused("s1", "open_card", "Answer it first.");
    for attempt in [1, 1, 2] {
        say_refused(&stack.deps, "s1", "e_q_1", attempt, &error)
            .await
            .unwrap();
    }
    let said = stack.appended("s1");
    assert_eq!(said.len(), 2, "{said:?}");
    assert_eq!(said[1]["custom"]["data"]["message"], "Answer it first.");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_a_file_it_is_no_command_and_no_message() {
    let stack = agents_chat().await;
    let message = json!({ "role": "user", "timestamp": 1, "content": [
        { "type": "text", "text": "/clear" },
        { "type": "file", "attachment_id": "a1", "name": "trace.log",
          "mime": "text/plain", "size": 12 } ] });
    let send = json!({ "session_id": "s1", "message": message, "idempotency_key": "k" });
    let error = handle_call(&stack.deps, request(send)).await.unwrap_err();
    assert!(error.to_string().contains("has_files"), "{error}");
    assert!(stack.calls("acp-fake::harness::turn").is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_that_cannot_let_go_never_sees_the_command() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "Hello").await;
    ends(&stack, &turn, json!({})).await;
    assert_eq!(refusal(&stack).await, "not_clearable");
    assert_eq!(stack.calls("acp-fake::harness::turn").len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_agents_chat_and_a_read_only_one_are_not_cleared() {
    for metadata in [
        json!({ "parent_session_id": "s0" }),
        json!({ "read_only": true }),
    ] {
        let stack = agents_chat().await;
        // Only this chat's: with it on every chat, the parent would be its own parent.
        let row = json!({ "session_id": "s1", "harness": "acp-fake", "metadata": metadata });
        stack.data.lock().unwrap().sessions.insert("s1".into(), row);
        assert_eq!(refusal(&stack).await, "not_clearable");
        assert!(stack.calls("acp-fake::harness::release").is_empty());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn iiis_own_loop_forgets_what_the_agent_had_read() {
    let stack = Stack::new().await;
    let mut last = crate::types::turn::tests::record();
    last.session_id = "s1".into();
    last.status = TurnStatus::Completed;
    last.functions_acknowledged = Some(vec![1]);
    last.skills_started = true;
    last.skill_ack = Some(SkillAck {
        generation: 3,
        fingerprint: None,
        ids: None,
    });
    crate::state::put_turn(&stack.deps.iii, &last, TIMEOUT)
        .await
        .unwrap();
    let said = json!({ "entry_id": "e1", "message": { "role": "user",
        "content": [{ "type": "text", "text": "Old secret" }], "timestamp": 1 } });
    {
        let mut data = stack.data.lock().unwrap();
        data.messages.insert("s1".into(), vec![said]);
    }

    // Its summary would land behind the line.
    let compacting = stack.deps.compactions.begin("s1", "c1").unwrap();
    assert_eq!(refusal(&stack).await, "compacting");
    drop(compacting);

    let list = json!({ "items": [{ "text": "Old secret", "status": "pending" }] });
    let todo = (crate::todo::SCOPE.to_string(), "s1".to_string());
    stack.data.lock().unwrap().state.insert(todo.clone(), list);
    assert_eq!(clear(&stack).await.unwrap().cleared, Some(true));
    let left = stack.data.lock().unwrap().state.get(&todo).cloned();
    assert!(left.is_none_or(|list| list.is_null()));
    assert_eq!(lines(&stack).len(), 1);
    let kept = crate::state::get_turn(&stack.deps.iii, "s1", TIMEOUT)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(kept.options.model, last.options.model);
    assert_eq!((kept.functions_acknowledged, kept.skill_ack), (None, None));
    assert!(!kept.skills_started);
}

/// The harness makes this call for an agent in chat `of`.
fn for_an_agent(of: &str) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        function_id: "harness::send".into(),
        invocation_id: "i".into(),
        caller: None,
        activation: None,
        observe_depth: 0,
        metadata: Some(crate::clients::engine::session_stamp(of)),
        traceparent: None,
        baggage: None,
    }
}

// Prevents: a chat cleared by anything but the person's own message, and the word handed
// to an agent that would take it as its own command.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_persons_own_message_clears_a_chat() {
    for (foreign, working) in [(false, false), (false, true), (true, false), (true, true)] {
        let stack = match foreign {
            true => agents_chat().await,
            false => Stack::new().await,
        };
        if foreign {
            let turn = start(&stack, "Hello").await;
            if !working {
                ends(&stack, &turn, json!({})).await;
            }
        } else {
            let mut last = crate::types::turn::tests::record();
            last.session_id = "s1".into();
            if !working {
                last.status = TurnStatus::Completed;
            }
            crate::state::put_turn(&stack.deps.iii, &last, TIMEOUT)
                .await
                .unwrap();
        }
        let before = stack.appended("s1").len();
        let turns = stack.calls("acp-fake::harness::turn").len();
        let keyed =
            || request(json!({ "session_id": "s1", "message": "/clear", "idempotency_key": "k" }));
        let bare = request(json!({ "session_id": "s1", "message": " /Clear\n" }));
        let note = serde_json::from_value(json!({ "role": "user", "timestamp": 1,
            "content": [{ "type": "text", "text": "/clear" }] }))
        .unwrap();
        let origin = json!({ "observer": "o1" });
        let deps = &stack.deps;
        let by_an_agent =
            |of: &str| iii_sdk::scope(for_an_agent(of), Box::pin(handle_call(deps, keyed())));
        let refused = [
            // In another chat, and in its own.
            by_an_agent("s2").await.map(drop),
            by_an_agent("s1").await.map(drop),
            Box::pin(send::handle_from_invoke(deps, keyed(), "s2", false, None))
                .await
                .map(drop),
            // A script or a worker: no client of a person's.
            Box::pin(handle_call(deps, bare)).await.map(drop),
            // An observer, a rule or a notice.
            Box::pin(send::inject(deps, "s1", note, Some("e_n"), Some(&origin)))
                .await
                .map(drop),
        ];
        for (at, sent) in refused.into_iter().enumerate() {
            let error = sent.unwrap_err().to_string();
            let case = format!("{at}, foreign {foreign}, working {working}: {error}");
            assert!(error.contains("not_a_person"), "{case}");
        }
        let queued = crate::state::list_queued(&stack.deps.iii, "s1", TIMEOUT);
        assert!(queued.await.unwrap().is_empty());
        assert_eq!(stack.appended("s1").len(), before);
        assert_eq!(stack.calls("acp-fake::harness::turn").len(), turns);
        assert!(stack.calls("acp-fake::harness::release").is_empty());
    }
}

// Prevents: a message that waits turned into the command by an agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agents_edit_makes_no_command_of_a_queued_message() {
    let stack = agents_chat().await;
    start(&stack, "Hello").await;
    let next = json!({ "session_id": "s1", "message": "next", "idempotency_key": "n" });
    let next = handle_call(&stack.deps, request(next)).await.unwrap();
    assert_eq!(next.queued, Some(true));
    let edit = json!({ "session_id": "s1", "entry_id": "e_idem_n", "message": "/clear" });
    let edit = send::edit_queued(&stack.deps, serde_json::from_value(edit).unwrap());
    let error = iii_sdk::scope(for_an_agent("s2"), edit).await.unwrap_err();
    assert!(error.to_string().contains("not_a_person"), "{error}");
    let queued = crate::state::list_queued(&stack.deps.iii, "s1", TIMEOUT);
    assert_eq!(queued.await.unwrap()[0].alone, None);
}
