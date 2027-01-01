use super::*;
use crate::functions::ext_turn::tests::{Stack, foreign_session, report_req, start};
use crate::functions::switch::tests::{observer, store_observer};

/// An agent's worker, beside a session-manager that can go back, or an older one.
async fn agents_stack(goes_back: bool) -> Stack {
    let ids = [
        "acp-fake::harness::describe",
        "acp-fake::harness::turn",
        "acp-fake::harness::cancel",
        "acp-fake::harness::release",
        GO_BACK_FN,
    ];
    let known = ids.len() - usize::from(!goes_back);
    let stack = Stack::new().await;
    // A public function, so that the registry counts as read.
    let public = crate::clients::FunctionDescriptor {
        namespace: "harness".into(),
        function_id: "harness::send".into(),
        description: None,
        parameters: None,
    };
    let ids = ids[..known].iter().map(|id| id.to_string()).collect();
    crate::discovery::apply_with_internal(&stack.deps.functions, vec![public], Some(ids)).await;
    stack
}

/// A chat an agent's worker runs, with one message answered per `text`.
async fn answered(texts: &[&str]) -> Stack {
    answered_beside(true, texts).await
}

async fn answered_beside(goes_back: bool, texts: &[&str]) -> Stack {
    let stack = agents_stack(goes_back).await;
    foreign_session(&stack);
    let described = json!({ "id": "acp-fake", "name": "Fake", "worker": "fake",
        "state": "ready", "capabilities": { "go_back": true } });
    {
        let mut data = stack.data.lock().unwrap();
        data.describe.insert("acp-fake".into(), described);
    }
    for text in texts {
        say(&stack, text).await;
    }
    stack
}

async fn say(stack: &Stack, text: &str) {
    let turn = start(stack, text).await;
    let reply = json!({ "entry_id": format!("e_{turn}_0"), "message": { "role": "assistant",
        "content": [{ "type": "text", "text": format!("On {text}") }], "stop_reason": "end",
        "model": "m", "provider": "p", "timestamp": 1 } });
    {
        let mut data = stack.data.lock().unwrap();
        data.messages.get_mut("s1").unwrap().push(reply);
    }
    let end = json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" });
    let end = crate::functions::ext_turn::report(&stack.deps, report_req(end));
    assert!(end.await.unwrap().ok);
}

/// The entry of the person's message `text`.
fn message(stack: &Stack, text: &str) -> String {
    let mut entries = stack.appended("s1").into_iter();
    let theirs = |e: &Value| e["message"]["role"] == "user" && e.to_string().contains(text);
    let entry = entries.find(theirs).expect("their message");
    entry["entry_id"].as_str().unwrap().to_string()
}

async fn go(stack: &Stack, place: Value) -> Result<GoBackResponse, HarnessError> {
    let mut request = json!({ "session_id": "s1" });
    for (key, value) in place.as_object().unwrap() {
        request[key] = value.clone();
    }
    handle(&stack.deps, serde_json::from_value(request).unwrap()).await
}

async fn back_before(stack: &Stack, text: &str) -> Result<GoBackResponse, HarnessError> {
    go(stack, json!({ "before_entry_id": message(stack, text) })).await
}

fn reason(error: &HarnessError) -> String {
    let error: Value = serde_json::from_str(&error.to_string()).unwrap();
    assert_eq!(error["code"], "go_back_refused");
    error["reason"].as_str().unwrap().to_string()
}

fn user(id: &str, origin: Value) -> Value {
    json!({ "entry_id": id, "origin": origin, "message": AgentMessage::user_text("hello") })
}

#[test]
fn the_stored_message_decides_who_wrote_it() {
    let theirs = |row| is_theirs(&serde_json::from_value(row).unwrap());
    for id in ["import_7", "e_fire_1", "e_idem_1"] {
        assert!(theirs(user(id, Value::Null)));
    }
    for block in [
        json!({ "type": "image", "mime": "image/png", "data": "" }),
        json!({ "type": "file", "attachment_id": "a", "name": "plan", "mime": "text/plain", "size": 4 }),
    ] {
        let mut row = user("file", Value::Null);
        row["message"]["content"] = json!([block]);
        assert!(theirs(row));
    }
    for origin in [
        json!({"notification": true}),
        json!({"notification": true, "child_report": {"name": "Reader"}}),
        json!({"peer_message": {"sender": {"name": "Other"}}}),
        json!({"sender": {"name": "Other"}}),
        json!({"reaction": true}),
        json!({"spawn": true}),
        json!({"validation": true}),
        json!({"skill_update": true}),
        json!({"resume": true}),
        json!({"turn_id": "t"}),
    ] {
        assert!(!theirs(user("e_idem_1", origin.clone())), "{origin}");
    }
    for kind in ["command", "notice", "compaction", "model_notice", WENT_BACK] {
        assert!(!theirs(
            json!({"entry_id": "e_1", "custom": {"custom_type": kind, "data": {}}})
        ));
    }
    for message in [
        json!({"role": "custom", "custom_type": "notice", "content": [], "timestamp": 1}),
        json!({"role": "assistant", "content": [], "stop_reason": "end", "model": "m", "provider": "p", "timestamp": 1}),
        json!({"role": "function_result", "function_call_id": "c", "function_id": "f",
            "content": [], "details": null, "is_error": false, "timestamp": 1}),
        json!({"role": "user", "content": [{"type": "function_result", "function_call_id": "c", "content": []}], "timestamp": 1}),
    ] {
        assert!(!theirs(json!({"entry_id": "e_1", "message": message})));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notification_leaves_the_chat_and_agent_alone() {
    let stack = answered(&["Hello"]).await;
    let notice = user("e_2", json!({"notification": true, "binding": "b"}));
    stack
        .data
        .lock()
        .unwrap()
        .messages
        .get_mut("s1")
        .unwrap()
        .push(notice);
    let before = stack.appended("s1");
    let error = go(&stack, json!({"before_entry_id": "e_2"}))
        .await
        .unwrap_err();
    assert_eq!(reason(&error), "not_theirs");
    assert_eq!(stack.appended("s1"), before);
    assert!(stack.calls("acp-fake::harness::release").is_empty());
    assert!(stack.calls("session::go-back").is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn points_only_names_requested_messages_of_the_person() {
    let stack = answered(&["Another message"]).await;
    let entries = [
        user("import_7", Value::Null),
        user("e_2", json!({"notification": true})),
        json!({"entry_id": "e_3", "custom": {"custom_type": "command", "data": {}}}),
    ];
    stack
        .data
        .lock()
        .unwrap()
        .messages
        .get_mut("s1")
        .unwrap()
        .extend(entries);
    let before = stack.appended("s1");
    let request = |entry_ids| PointsRequest {
        session_id: "s1".into(),
        entry_ids,
    };
    let mut ids = vec!["e_2".into(), "import_7".into(), "e_3".into()];
    let reply = points(&stack.deps, request(ids.clone())).await.unwrap();
    assert_eq!(reply.entry_ids, ["import_7"]);
    assert_eq!(stack.calls("session::messages-range").len(), 1);
    ids.push("gone".into());
    assert_eq!(
        points(&stack.deps, request(ids)).await.unwrap().entry_ids,
        ["import_7"]
    );
    assert!(matches!(
        points(&stack.deps, request(vec!["x".into(); 501])).await,
        Err(HarnessError::InvalidRequest(_))
    ));
    assert_eq!(stack.appended("s1"), before);
    assert!(stack.calls("session::go-back").is_empty());
    let command = go(&stack, json!({"before_entry_id": "e_3"}))
        .await
        .unwrap_err();
    assert_eq!(reason(&command), "not_theirs");
    go(&stack, json!({"before_entry_id": "import_7"}))
        .await
        .unwrap();
}

/// What the agent's next session is told of the chat so far.
async fn told(stack: &Stack) -> String {
    let turns = stack.calls("acp-fake::harness::turn");
    let before = turns.last().unwrap()["user_entry_id"].as_str().unwrap();
    let request = crate::handoff::HandoffRequest {
        session_id: "s1".into(),
        before_entry_id: before.into(),
    };
    let told = crate::handoff::render(&stack.deps, request).await.unwrap();
    told.map(|told| told.text).unwrap_or_default()
}

// Prevents: an agent that answers an edited message with what came after the old one
// in mind, or that no longer asks as the person wanted; and a way that is lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_agent_forgets_what_was_left_and_each_way_can_be_brought_back() {
    let stack = answered(&["Pick a name", "Make it blue"]).await;
    let left = back_before(&stack, "Make it blue").await.unwrap();
    assert_eq!(left.messages, 2);
    let release = stack.calls("acp-fake::harness::release");
    assert_eq!(
        release,
        [json!({ "session_id": "s1", "keep_options": true })]
    );
    say(&stack, "Make it green").await;
    let earlier = told(&stack).await;
    assert!(earlier.contains("On Pick a name"), "{earlier}");
    assert!(!earlier.contains("blue"), "{earlier}");

    let forward = go(&stack, json!({ "marker_id": left.entry_id }));
    assert_eq!(forward.await.unwrap().messages, 2);
    say(&stack, "And bigger").await;
    let earlier = told(&stack).await;
    assert!(earlier.contains("On Make it blue"), "{earlier}");
    assert!(!earlier.contains("green"), "{earlier}");
}

// Prevents: a chat cut under a running turn or a waiting question, and one that
// stands still but lost its agent session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_works_or_waits_stays_as_it_is() {
    let stack = answered(&["Hello"]).await;
    let turn = start(&stack, "Go on").await;
    let refused = back_before(&stack, "Hello").await.unwrap_err();
    assert_eq!(reason(&refused), "turn_running");
    let end = json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" });
    crate::functions::ext_turn::report(&stack.deps, report_req(end))
        .await
        .unwrap();

    let arriving = stack.deps.arriving.enter("s1");
    let refused = back_before(&stack, "Hello").await.unwrap_err();
    assert_eq!(reason(&refused), "turn_running");
    drop(arriving);

    let gone = go(&stack, json!({ "before_entry_id": "e_gone" })).await;
    assert_eq!(reason(&gone.unwrap_err()), "not_found");
    let entries = stack.data.lock().unwrap().messages["s1"].clone();
    let is_reply = |entry: &&Value| entry["message"]["role"] == "assistant";
    let reply = entries.iter().find(is_reply).unwrap()["entry_id"].clone();
    let reply = go(&stack, json!({ "before_entry_id": reply })).await;
    assert_eq!(reason(&reply.unwrap_err()), "not_theirs");

    for link in ["parent_session_id", "side_chat_of"] {
        stack.data.lock().unwrap().metadata = json!({ link: "s0" });
        let refused = back_before(&stack, "Hello").await.unwrap_err();
        assert_eq!(reason(&refused), "not_here", "{link}");
        let req = PointsRequest {
            session_id: "s1".into(),
            entry_ids: vec![message(&stack, "Hello")],
        };
        assert!(points(&stack.deps, req).await.unwrap().entry_ids.is_empty());
    }
    stack.data.lock().unwrap().metadata = Value::Null;

    let ask = serde_json::from_value(json!({ "questions": [{ "header": "Builds",
        "question": "How?", "options": [{ "label": "Isolate" }, { "label": "Allow" }] }] }))
    .unwrap();
    crate::ask_store::accept(&stack.deps, "s1", &turn, "q1", &ask)
        .await
        .unwrap();
    let refused = back_before(&stack, "Hello").await.unwrap_err();
    assert_eq!(reason(&refused), "open_card");
    assert!(stack.calls("acp-fake::harness::release").is_empty());
    assert!(stack.calls("session::go-back").is_empty());
}

// Prevents: a chat of an agent that would remember all of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_that_can_not_forget_or_let_go_keeps_the_chat_whole() {
    let stack = answered(&["Hello"]).await;
    stack.data.lock().unwrap().release = json!({ "status": "busy", "reason": "background" });
    let refused = back_before(&stack, "Hello").await.unwrap_err();
    assert_eq!(reason(&refused), "agent_busy");
    assert!(refused.to_string().contains("then go back"), "{refused}");

    let stack = agents_stack(true).await;
    foreign_session(&stack);
    say(&stack, "Hello").await;
    let refused = back_before(&stack, "Hello").await.unwrap_err();
    assert_eq!(reason(&refused), "not_here");
    assert!(stack.calls("session::go-back").is_empty());
}

// Prevents: an agent that let go of a chat which can't go back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_session_manager_is_noticed_before_anything_changes() {
    let stack = answered_beside(false, &["Hello"]).await;
    let refused = back_before(&stack, "Hello").await.unwrap_err();
    assert!(refused.to_string().contains("update it"), "{refused}");
    assert!(stack.calls("acp-fake::harness::release").is_empty());
}

// Prevents: messages for the old way sent into the new one, and an agent surprised
// by a report on something it doesn't know.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_waits_is_held_and_what_still_runs_is_told_once() {
    let stack = answered(&["Pick a name", "Watch the build"]).await;
    let queued = json!({ "id": "q1", "session_id": "s1", "entry_id": "e_q1", "queued_at": 1,
        "message": { "role": "user", "timestamp": 1,
                     "content": [{ "type": "text", "text": "And then ship" }] } });
    let queued = serde_json::from_value(queued).unwrap();
    crate::state::enqueue_message(&stack.deps.iii, &queued, 1_000)
        .await
        .unwrap();
    store_observer(&stack, &observer("the build", 2)).await;

    let place = json!({ "before_entry_id": message(&stack, "Watch the build"),
                        "idempotency_key": "k" });
    let first = go(&stack, place.clone()).await.unwrap();
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1_000);
    let rows = rows.await.unwrap();
    assert!(rows.len() == 1 && rows[0].held, "{rows:?}");
    assert!(rows[0].left_behind);
    let says = |entry: &Value| entry["custom"]["custom_type"] == "notice";
    assert_eq!(stack.appended("s1").into_iter().filter(says).count(), 1);

    // Its answer got lost, and the client asks again.
    let again = go(&stack, place).await.unwrap();
    assert_eq!(again.entry_id, first.entry_id);
    assert_eq!(stack.calls("acp-fake::harness::release").len(), 1);
    assert_eq!(stack.appended("s1").into_iter().filter(says).count(), 1);

    // Their next message goes without it, and Resume sends it.
    say(&stack, "Watch the tests").await;
    let sent = || stack.calls("acp-fake::harness::turn").len();
    let ships = |stack: &Stack| {
        let turns = stack.calls("acp-fake::harness::turn");
        turns.last().unwrap()["message"]
            .to_string()
            .contains("And then ship")
    };
    let before = sent();
    assert!(!ships(&stack));
    let resume = crate::held_queue::ResumeQueuedRequest {
        session_id: "s1".into(),
    };
    let resumed = crate::held_queue::resume(&stack.deps, resume)
        .await
        .unwrap();
    assert_eq!((resumed.resumed, sent()), (1, before + 1));
    assert!(ships(&stack));
}

// Prevents: iii's own agent that still has the to-do list and the files of the part
// that was left.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn iiis_own_loop_forgets_what_the_agent_had_read() {
    let stack = Stack::new().await;
    let mut last = crate::types::turn::tests::record();
    last.session_id = "s1".into();
    last.status = crate::types::turn::TurnStatus::Completed;
    last.skills_started = true;
    crate::state::put_turn(&stack.deps.iii, &last, 1_000)
        .await
        .unwrap();
    let said = json!({ "entry_id": "e1", "message": { "role": "user",
        "content": [{ "type": "text", "text": "Old plan" }], "timestamp": 1 } });
    let todo = (crate::todo::SCOPE.to_string(), "s1".to_string());
    {
        let mut data = stack.data.lock().unwrap();
        data.messages.insert("s1".into(), vec![said]);
        let list = json!({ "items": [{ "text": "Old plan", "status": "pending" }] });
        data.state.insert(todo.clone(), list);
    }
    back_before(&stack, "Old plan").await.unwrap();
    let left = stack.data.lock().unwrap().state.get(&todo).cloned();
    assert!(left.is_none_or(|list| list.is_null()));
    let kept = crate::state::get_turn(&stack.deps.iii, "s1", 1_000).await;
    let kept = kept.unwrap().unwrap();
    assert_eq!(kept.options.model, last.options.model);
    assert!(!kept.skills_started);
}

// Prevents: a failed read at every first turn after going back, for usage counted up to
// a reply that is on the other way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_usage_is_read_anew_after_going_back() {
    // The harness keeps the usage of all its chats in one place: an id of its own.
    const ID: &str = "s_usage_after_going_back";
    let stack = Stack::new().await;
    let mut last = crate::types::turn::tests::record();
    last.session_id = ID.into();
    last.status = crate::types::turn::TurnStatus::Completed;
    crate::state::put_turn(&stack.deps.iii, &last, 1_000)
        .await
        .unwrap();
    let said = |id: &str| {
        json!({ "entry_id": id, "message": { "role": "user",
            "content": [{ "type": "text", "text": id }], "timestamp": 1 } })
    };
    let path = vec![said("e1"), said("e2")];
    stack.data.lock().unwrap().messages.insert(ID.into(), path);
    // Where the last read of the usage began.
    let read_after = async || {
        let request = json!({ "root_session_id": ID, "omit_context": true, "omit_traces": true });
        let request = serde_json::from_value(request).unwrap();
        crate::functions::metrics::handle(&stack.deps, request)
            .await
            .unwrap();
        let mut reads = stack.calls("session::messages").into_iter();
        let usage = reads.rfind(|read| read["content"] == "usage");
        usage.expect("a read of the usage")["after_entry_id"].clone()
    };
    assert_eq!(read_after().await, Value::Null);
    assert_eq!(read_after().await, "e2");
    let back = json!({ "session_id": ID, "before_entry_id": "e2" });
    handle(&stack.deps, serde_json::from_value(back).unwrap())
        .await
        .unwrap();
    assert_eq!(read_after().await, Value::Null);
}

#[test]
fn a_turn_from_before_going_back_is_not_run_again() {
    let left = json!({ "entry_id": "e_b", "custom": { "custom_type": WENT_BACK,
        "data": { "leaf": "e_9", "timestamp": 50 } } });
    let path: Vec<LoadedEntry> = vec![serde_json::from_value(left).unwrap()];
    assert!(left_since(&path, 40) && left_since(&path, 50));
    assert!(!left_since(&path, 60));
}
