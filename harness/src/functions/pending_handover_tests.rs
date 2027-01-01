//! A handover that counts with the next message, over the mock of
//! `switch_tests.rs`: `acp-fake` has the chat, `acp-two` is picked.
use super::*;
use crate::config::WorkerConfig;
use crate::functions::ext_turn::tests::{Death, SWITCH_REGISTRY, Stack, request, start};
use crate::functions::send::{handle, handle_call};
use crate::functions::switch::handle as switch;
use crate::functions::switch::tests::{
    approved_always, finished_turn, iii_stack, lines, moved_line, switch_stack,
    switch_stack_with_gate,
};

fn pick_of(harness: &str, more: Value) -> SwitchRequest {
    let mut req = json!({"session_id": "s1", "harness": harness, "when": "next_message"});
    req.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    serde_json::from_value(req).unwrap()
}
async fn picked(stack: &Stack, harness: &str, more: Value) -> SwitchResponse {
    switch(&stack.deps, pick_of(harness, more)).await.unwrap()
}
fn stored_pick(stack: &Stack) -> Value {
    stack.data.lock().unwrap().metadata[PENDING_KEY].clone()
}
fn harness_of(stack: &Stack) -> Value {
    stack.data.lock().unwrap().harness.clone()
}
/// A person's message, as their client sends it: with a key.
fn message(text: &str, more: Value) -> SendRequest {
    let mut req = json!({"session_id": "s1", "message": text, "idempotency_key": text});
    req.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    request(req)
}
/// How often the transcript has the message.
fn written(stack: &Stack, text: &str) -> usize {
    let entries = stack.appended("s1");
    let same = |entry: &&Value| entry["message"]["content"][0]["text"] == text;
    entries.iter().filter(same).count()
}
fn body(error: HarnessError) -> Value {
    serde_json::from_str(&error.to_string()).unwrap()
}
/// The harness's own record of the pick.
fn own_row(stack: &Stack) -> Value {
    let key = (SCOPE.to_string(), "s1".to_string());
    let data = stack.data.lock().unwrap();
    data.state.get(&key).cloned().unwrap_or_default()
}
/// Waits until `there`, which another task brings about.
async fn until(what: &str, there: impl Fn() -> bool) {
    let waited = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !there() {
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
    });
    waited.await.unwrap_or_else(|_| panic!("never: {what}"));
}
fn sending(
    stack: &Stack,
    req: SendRequest,
) -> tokio::task::JoinHandle<Result<SendResponse, HarnessError>> {
    let deps = stack.deps.clone();
    tokio::spawn(async move { handle_call(&deps, req).await })
}
/// How often the harness asked for the target and for the chat.
fn asked(stack: &Stack) -> (usize, usize) {
    let count = |function: &str| stack.calls(function).len();
    (count("acp-two::harness::describe"), count("session::get"))
}
/// The model, the provider and the effort of the new agent's first turn.
fn runs_on(stack: &Stack) -> [Value; 3] {
    let turn = stack.calls("acp-two::harness::turn").remove(0);
    ["model", "provider", "thinking_level"].map(|key| turn[key].clone())
}
/// A phone's message, which knows nothing of a pick or a move.
fn from_a_phone(text: &str) -> SendRequest {
    let old = json!({"model": "old", "provider": "acp-fake",
        "options": {"thinking_level": "low"}});
    message(text, old)
}
fn big() -> Value {
    json!({"model": "acp-two::big", "thinking_level": "high"})
}
fn on_big() -> [Value; 3] {
    [json!("big"), json!("acp-two"), json!("high")]
}
/// The chat is as it was, and the pick waits.
fn nothing_moved(stack: &Stack, text: &str) {
    assert_eq!(harness_of(stack), "acp-fake");
    assert_eq!(stored_pick(stack)["harness"], "acp-two");
    assert_eq!(written(stack, text), 0);
    assert!(stack.calls("session::set-harness").is_empty());
    assert!(stack.calls("acp-two::harness::turn").is_empty());
    assert!(lines(stack, "harness_switch").is_empty());
}

// Prevents: an agent let go, or a line in the chat, because somebody looked at
// another one; and a pick only the window knows that it was made in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pick_is_stored_with_the_chat_and_touches_nothing() {
    let stack = switch_stack_with_gate(true).await;
    stack.data.lock().unwrap().approvals = approved_always();
    let before = stack.appended("s1");
    let options = json!([{"id": "fastMode", "value": true}]);
    let answer = picked(
        &stack,
        "acp-two",
        json!({"model": "acp-two::big", "thinking_level": "high", "speed": "fast",
            "model_options": options}),
    )
    .await;
    assert_eq!(
        (answer.from.as_str(), answer.to.as_str()),
        ("acp-fake", "acp-two")
    );
    let pick = stored_pick(&stack);
    assert_eq!(json!(answer.pending), pick);
    assert!(pick["picked_at"].as_i64().unwrap() > 0);
    assert_eq!(
        pick,
        json!({"harness": "acp-two", "name": "Two", "model": "acp-two::big",
            "thinking_level": "high", "speed": "fast", "model_options": options,
            "picked_at": pick["picked_at"]})
    );
    assert_eq!(own_row(&stack), json!({"pick": pick, "anyway": false}));
    // The one message there is.
    let earlier = EarlierCount {
        messages: 1,
        ..Default::default()
    };
    assert_eq!(answer.earlier, Some(earlier));
    assert_eq!(harness_of(&stack), "acp-fake");
    assert_eq!(stack.appended("s1"), before);
    for untouched in [
        "acp-fake::harness::release",
        "session::set-harness",
        "approval::clear-grants",
    ] {
        assert!(stack.calls(untouched).is_empty(), "{untouched}");
    }
    let patches = stack.calls("session::patch-meta");
    assert_eq!(patches.last().unwrap()["touch"], false, "no activity");
}

// Prevents: a pick of a chat that can't move, found out only when the person
// has written their message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pick_is_refused_as_a_switch_is() {
    let stack = switch_stack().await;
    let refused = |answer: Result<SwitchResponse, HarnessError>| body(answer.unwrap_err());
    let unknown = refused(switch(&stack.deps, pick_of("acp-nope", json!({}))).await);
    assert_eq!(unknown["code"], "target_unavailable");
    start(&stack, "hello").await;
    let running = refused(switch(&stack.deps, pick_of("acp-two", json!({}))).await);
    assert_eq!(running["reason"], "turn_running");
    assert_eq!(stored_pick(&stack), Value::Null);
}

// Prevents: two picks of two windows that both count, and a person who can't
// change their mind because of what would hold a chat back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_last_pick_counts_and_the_chats_own_harness_takes_it_back() {
    let stack = switch_stack().await;
    picked(&stack, "acp-two", json!({"model": "acp-two::small"})).await;
    picked(&stack, "acp-two", json!({"speed": "fast"})).await;
    let pick = stored_pick(&stack);
    assert_eq!(
        (&pick["model"], &pick["speed"]),
        (&Value::Null, &json!("fast"))
    );
    // The old agent works, and is described as one that takes no chats.
    start(&stack, "from a script").await;
    stack.data.lock().unwrap().describe.insert(
        "acp-fake".into(),
        json!({"id": "acp-fake", "name": "Fake", "worker": "fake", "state": "sign_in"}),
    );
    let answer = picked(&stack, "acp-fake", json!({})).await;
    assert_eq!((answer.pending, answer.earlier), (None, None));
    assert_eq!(stored_pick(&stack), Value::Null);

    // The same for a chat of iii's own.
    let stack = iii_stack(json!({})).await;
    picked(&stack, "acp-two", json!({})).await;
    assert_eq!(picked(&stack, "iii", json!({})).await.to, "iii");
    assert_eq!(stored_pick(&stack), Value::Null);
}

// Prevents: options of a side chat fixed because its conversation might move.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pick_leaves_the_side_chats_alone() {
    let stack = iii_stack(json!({})).await;
    stack.data.lock().unwrap().side_chats =
        vec![json!({"session_id": "side", "metadata": {"side_chat_of": "s1"}})];
    picked(&stack, "acp-two", json!({})).await;
    let lock = crate::side_chat::load_lock(&stack.deps, "side").await;
    assert!(lock.unwrap().is_none());
}

// Prevents: a message that goes to the old agent, to the new one without what
// was picked, or that hands the chat over twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_next_message_hands_the_chat_over_and_goes_there() {
    let stack = switch_stack_with_gate(true).await;
    {
        let mut data = stack.data.lock().unwrap();
        data.approvals = approved_always();
        data.metadata = json!({"model": "acp-fake::old", "model_options": [], "owner": "u_1"});
    }
    let options = json!([{"id": "fastMode", "value": true}]);
    picked(
        &stack,
        "acp-two",
        json!({"model": "acp-two::big", "thinking_level": "high", "speed": "fast",
            "model_options": options}),
    )
    .await;
    let sent = handle_call(&stack.deps, from_a_phone("go on"))
        .await
        .unwrap();
    assert!(sent.accepted && sent.queued.is_none());
    let turns = stack.calls("acp-two::harness::turn");
    assert_eq!(turns.len(), 1);
    assert_eq!(runs_on(&stack), on_big());
    assert_eq!(turns[0]["turn_id"], sent.turn_id);
    assert_eq!(written(&stack, "go on"), 1);
    assert_eq!(moved_line(&stack)["approvals_ended"], true);
    let metadata = stack.data.lock().unwrap().metadata.clone();
    assert_eq!(metadata[PENDING_KEY], Value::Null);
    assert_eq!(
        (
            &metadata["model"],
            &metadata["thinking_level"],
            &metadata["speed"]
        ),
        (&json!("acp-two::big"), &json!("high"), &json!("fast"))
    );
    assert_eq!(
        (&metadata["model_options"], &metadata["owner"]),
        (&options, &json!("u_1"))
    );
    // The line of the move stands above the message.
    let entries = stack.appended("s1");
    let at = |found: &dyn Fn(&Value) -> bool| entries.iter().position(found).unwrap();
    assert!(
        at(&|e| e["message"]["custom_type"] == "harness_switch")
            < at(&|e| e["message"]["content"][0]["text"] == "go on")
    );
    handle_call(&stack.deps, message("and then", json!({})))
        .await
        .unwrap();
    assert_eq!(stack.calls("session::set-harness").len(), 1);
    assert_eq!(stack.calls("acp-fake::harness::release").len(), 1);
}

// Prevents: a model of the old agent's sent to the new one, one the person
// chose for the new one lost, and an effort wiped by one nobody can read.
#[test]
fn a_send_adds_only_what_it_knows_to_be_for_the_picked_harness() {
    let own = json!({"model": "m", "provider": "p", "options": {"thinking_level": "low"}});
    let mut named = own.clone();
    named["harness"] = json!("acp-two");
    let sent = |req: &Value, model: Option<&str>, level: Option<&str>| {
        let mut req = message("a", req.clone());
        apply(&mut req, model, level);
        let level = req.options.unwrap().thinking_level;
        json!([req.provider, req.model, level])
    };
    assert_eq!(sent(&own, None, None), json!([null, null, null]));
    assert_eq!(sent(&named, None, None), json!(["p", "m", "low"]));
    assert_eq!(
        sent(&named, Some("acp-two::a::b"), Some("high")),
        json!(["acp-two", "a::b", "high"])
    );
    assert_eq!(sent(&own, Some("big"), None), json!([null, "big", null]));
    assert_eq!(
        sent(&named, Some("big"), Some("no such effort")),
        json!([null, "big", "low"])
    );
}

// Prevents: a message lost in, or written into, a chat that did not move.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_handover_writes_nothing_and_the_pick_stays() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    picked(&stack, "acp-two", json!({})).await;
    stack.data.lock().unwrap().release = json!({"status": "busy", "reason": "turn"});
    let error = handle_call(&stack.deps, message("go on", json!({}))).await;
    assert_eq!(body(error.unwrap_err())["reason"], "agent_busy");
    nothing_moved(&stack, "go on");
    // Fine when it was picked, and not any more.
    stack.data.lock().unwrap().release = Value::Null;
    let signed_out = json!({"id": "acp-two", "name": "Two", "worker": "two", "state": "sign_in",
        "capabilities": {"switch_to": true}});
    let describes = |entry: Value| {
        let mut data = stack.data.lock().unwrap();
        data.describe.insert("acp-two".into(), entry);
    };
    describes(signed_out);
    let error = handle_call(&stack.deps, message("go on", json!({}))).await;
    assert_eq!(body(error.unwrap_err())["code"], "target_unavailable");
    nothing_moved(&stack, "go on");
    // Removed since: it goes by the name it was picked under, not by its id.
    describes(json!({}));
    let error = handle_call(&stack.deps, message("go on", json!({}))).await;
    let removed = body(error.unwrap_err());
    assert_eq!(removed["code"], "target_unavailable");
    let said = removed["message"].as_str().unwrap();
    assert!(said.starts_with("No harness called \"Two\""), "{said}");
    nothing_moved(&stack, "go on");
    // Two doesn't say that it holds a chat to what asks the person first.
    stack.data.lock().unwrap().describe.clear();
    let asks = json!({"options": {"functions": {"allow": ["*"], "ask": ["shell::exec"]}}});
    let error = handle_call(&stack.deps, message("go on", asks)).await;
    assert_eq!(body(error.unwrap_err())["code"], "limits_not_held");
    nothing_moved(&stack, "go on");
    // The same message goes once it can.
    handle_call(&stack.deps, message("go on", json!({})))
        .await
        .unwrap();
    assert_eq!(written(&stack, "go on"), 1);
    assert_eq!(harness_of(&stack), "acp-two");
}

// Prevents: a message that goes to an agent its writer did not see.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_that_names_another_harness_is_refused() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    picked(&stack, "acp-two", json!({})).await;
    let old = message("go on", json!({"harness": "acp-fake"}));
    let refused = body(handle_call(&stack.deps, old).await.unwrap_err());
    assert_eq!(
        refused,
        json!({"code": "harness_mismatch", "session_id": "s1", "harness": "acp-fake",
            "requested": "acp-fake", "pending": "acp-two", "message": refused["message"]})
    );
    nothing_moved(&stack, "go on");
    let new = message("go on", json!({"harness": "acp-two"}));
    handle_call(&stack.deps, new).await.unwrap();
    assert_eq!(written(&stack, "go on"), 1);
}

fn call_from(worker: &str) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        function_id: crate::functions::SEND_ID.into(),
        invocation_id: "inv".into(),
        caller: Some(iii_sdk::protocol::Caller {
            worker_name: Some(worker.into()),
            ..Default::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    }
}

// Prevents: a chat handed over by a notification, a schedule, another agent or
// a prompt that already runs in the old agent's terminal.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_no_message_of_the_persons_goes_to_the_agent_that_has_the_chat() {
    let stack = switch_stack().await;
    stack.data.lock().unwrap().describe.insert(
        "acp-fake".into(),
        json!({"id": "acp-fake", "name": "Fake", "worker": "fake", "state": "ready",
            "capabilities": {"switch_from": true, "switch_to": true, "compact": true}}),
    );
    finished_turn(&stack).await;
    picked(&stack, "acp-two", json!({})).await;
    let stays = |sends: usize| {
        assert_eq!(stack.calls("acp-fake::harness::turn").len(), sends);
        assert_eq!(harness_of(&stack), "acp-fake");
        assert_eq!(stored_pick(&stack)["harness"], "acp-two");
    };
    // The harness's own sends, and a script without a key.
    let own = message("a report", json!({}));
    let first = handle(&stack.deps, own).await.unwrap();
    stays(2);
    end(&stack, &first.turn_id).await;
    let mut agent = call_from("harness");
    agent.metadata = Some(crate::clients::engine::session_stamp("another-chat"));
    for (n, (from, text)) in [
        (call_from("workflow"), "a node's task"),
        (call_from("fake"), "typed in its terminal"),
        (agent, "from another chat's agent"),
        (call_from("console"), "/compact"),
    ]
    .into_iter()
    .enumerate()
    {
        let send = handle_call(&stack.deps, message(text, json!({})));
        let sent = iii_sdk::scope(from, send).await.unwrap();
        stays(3 + n);
        end(&stack, &sent.turn_id).await;
    }
    let notice = crate::functions::send::normalize_message("done".to_string().into()).unwrap();
    ext_turn::inject(&stack.deps, "s1", notice, None, Default::default())
        .await
        .unwrap();
    stays(7);
}
async fn end(stack: &Stack, turn_id: &str) {
    let done = json!({"session_id": "s1", "turn_id": turn_id, "kind": "completed"});
    let done = crate::functions::ext_turn::tests::report_req(done);
    ext_turn::report(&stack.deps, done).await.unwrap();
}

// Prevents: an agent let go for one that can't work, as the folder is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_that_is_gone_keeps_the_chat() {
    let mut ids = SWITCH_REGISTRY.to_vec();
    ids.push("shell::fs::stat");
    let stack = switch_stack().await.with_registry(&ids).await;
    finished_turn(&stack).await;
    let there = tempfile::tempdir().unwrap();
    let there = there.path().to_str().unwrap();
    let gone = format!("{there}/gone");
    stack.data.lock().unwrap().metadata = json!({"fs_scope": {"root": gone}});
    picked(&stack, "acp-two", json!({})).await;
    stack.data.lock().unwrap().missing_folder = Some(gone.clone());
    let now = json!({"session_id": "s1", "harness": "acp-two"});
    let answers = [
        switch(&stack.deps, serde_json::from_value(now).unwrap())
            .await
            .unwrap_err(),
        switch(&stack.deps, pick_of("acp-two", json!({})))
            .await
            .unwrap_err(),
        handle_call(&stack.deps, message("go on", json!({})))
            .await
            .unwrap_err(),
    ];
    for error in answers {
        let refused = body(error);
        assert_eq!(
            (&refused["reason"], &refused["folder"]),
            (&json!("folder_gone"), &json!(gone))
        );
        let message = format!(
            "The folder {gone} is gone, so Two can't work in it. The chat is still in Fake. Bring the folder back or pick another one, then try again."
        );
        assert_eq!(refused["message"], message);
    }
    assert!(stack.calls("acp-fake::harness::release").is_empty());
    nothing_moved(&stack, "go on");
    // The message names another folder, and that one counts for its turn. The
    // worker of the files protects it, which reads the same, and it is there.
    stack.data.lock().unwrap().missing_folder = Some(there.into());
    let elsewhere = json!({"options": {"metadata": {"fs_scope": {"root": there}}}});
    handle_call(&stack.deps, message("go on", elsewhere))
        .await
        .unwrap();
    assert_eq!(stack.calls("acp-two::harness::turn")[0]["cwd"], there);
}

// Prevents: a chat handed over to run on a model that isn't there any more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_picked_model_that_is_gone_keeps_the_chat() {
    let mut ids = SWITCH_REGISTRY.to_vec();
    ids.push("acp-two::harness::models");
    let stack = switch_stack().await.with_registry(&ids).await;
    let models = |id: &str| json!({"providers": [], "models": [{"id": id, "provider": "acp-two"}]});
    {
        let mut data = stack.data.lock().unwrap();
        data.models = models("big");
        data.describe.insert(
            "acp-two".into(),
            json!({"id": "acp-two", "name": "Two", "worker": "two", "state": "ready",
                "capabilities": {"switch_from": true, "switch_to": true, "model": true}}),
        );
    }
    picked(&stack, "acp-two", json!({"model": "acp-two::big"})).await;
    stack.data.lock().unwrap().models = models("bigger");
    let error = handle_call(&stack.deps, message("go on", json!({}))).await;
    let refused = body(error.unwrap_err());
    assert_eq!(
        (&refused["code"], &refused["to"]),
        (&json!("unknown_model"), &json!("acp-two"))
    );
    nothing_moved(&stack, "go on");
}

// Prevents: a chat handed over to run with an effort its model doesn't have, on
// whatever the new agent makes of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_effort_the_model_does_not_have_is_refused_at_the_pick() {
    let mut ids = SWITCH_REGISTRY.to_vec();
    ids.push("acp-two::harness::models");
    let stack = switch_stack().await.with_registry(&ids).await;
    {
        let mut data = stack.data.lock().unwrap();
        data.models = json!({"providers": [], "models": [{"id": "big", "provider": "acp-two",
            "display_name": "Big", "reasoning_efforts": [{"effort": "low"}, {"effort": "high"}]}]});
        data.describe.insert(
            "acp-two".into(),
            json!({"id": "acp-two", "name": "Two", "worker": "two", "state": "ready",
                "capabilities": {"switch_from": true, "switch_to": true, "model": true}}),
        );
    }
    let on = |level: &str| json!({"model": "acp-two::big", "thinking_level": level});
    let refused = body(
        switch(&stack.deps, pick_of("acp-two", on("xhigh")))
            .await
            .unwrap_err(),
    );
    assert_eq!(refused["code"], "unknown_effort");
    assert_eq!(
        refused["message"],
        "Two has no effort \"xhigh\" for Big. Pick another one, then try again."
    );
    assert_eq!(stored_pick(&stack), Value::Null);
    assert!(stack.calls("acp-fake::harness::release").is_empty());
    picked(&stack, "acp-two", on("high")).await;
}

// Prevents: a message of before the pick, sent again as its answer was lost,
// that hands the chat over and reaches both agents.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_the_old_agent_has_does_not_go_to_the_new_one() {
    let stack = switch_stack().await;
    let first = handle_call(&stack.deps, message("hello", json!({})))
        .await
        .unwrap();
    // The harness died before it noted the key.
    let forget_key = || {
        let mut data = stack.data.lock().unwrap();
        data.state
            .retain(|(scope, _), _| scope != crate::state::IDEM_SCOPE);
    };
    forget_key();
    end(&stack, &first.turn_id).await;
    picked(&stack, "acp-two", json!({})).await;
    let again = handle_call(&stack.deps, message("hello", json!({})))
        .await
        .unwrap();
    assert_eq!(
        (again.deduplicated, &again.turn_id),
        (Some(true), &first.turn_id)
    );
    assert_eq!(harness_of(&stack), "acp-fake");
    // Nor once another message has handed it over.
    forget_key();
    handle_call(&stack.deps, message("go on", json!({})))
        .await
        .unwrap();
    let again = handle_call(&stack.deps, message("hello", json!({})))
        .await
        .unwrap();
    assert_eq!(again.deduplicated, Some(true));
    assert_eq!(written(&stack, "hello"), 1);
    assert_eq!(stack.calls("acp-two::harness::turn").len(), 1);
}

// Prevents: a chat that can't leave a worker that is gone, as the person's yes
// was given with the pick and the message has no place for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pick_keeps_the_yes_to_leave_a_worker_that_is_gone() {
    let without_fake: Vec<&str> = SWITCH_REGISTRY
        .into_iter()
        .filter(|id| !id.starts_with("acp-fake::"))
        .collect();
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    let stack = stack.with_registry(&without_fake).await;
    let refused = switch(&stack.deps, pick_of("acp-two", json!({}))).await;
    assert_eq!(body(refused.unwrap_err())["worker_gone"], true);
    picked(&stack, "acp-two", json!({"anyway": true})).await;
    // Nobody can say how much the agent asked whose worker is gone.
    let id = stored_pick(&stack)["needs_yes"]["id"].clone();
    let yes = json!({"anyway": true, "confirmed": id});
    picked(&stack, "acp-two", yes).await;
    assert_eq!(own_row(&stack)["anyway"], true);
    assert_eq!(stored_pick(&stack)["anyway"], Value::Null);
    handle_call(&stack.deps, message("go on", json!({})))
        .await
        .unwrap();
    assert_eq!(harness_of(&stack), "acp-two");
}

// Prevents: a pick that hands a chat over after it already moved, or back to an
// agent the person left.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_ends_the_pick() {
    let stack = switch_stack().await;
    picked(&stack, "acp-two", json!({"model": "acp-two::big"})).await;
    let stale = stored_pick(&stack);
    let now = json!({"session_id": "s1", "harness": "acp-two"});
    switch(&stack.deps, serde_json::from_value(now).unwrap())
        .await
        .unwrap();
    let metadata = stack.data.lock().unwrap().metadata.clone();
    assert_eq!(
        (&metadata[PENDING_KEY], &metadata["model"]),
        (&Value::Null, &Value::Null)
    );
    assert_eq!(own_row(&stack), Value::Null);
    // Written back by a client with an old copy of the metadata.
    stack.data.lock().unwrap().metadata[PENDING_KEY] = stale;
    handle_call(&stack.deps, message("go on", json!({})))
        .await
        .unwrap();
    assert_eq!(stack.calls("session::set-harness").len(), 1);
}

// Prevents: a chat handed over because something else wrote into its metadata,
// or by a record whose pick no client shows any more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pick_counts_only_where_the_harness_and_the_chat_agree() {
    let shown = json!({"harness": "acp-two", "name": "Two", "picked_at": 1});
    let leave_only = |stack: &Stack, metadata: bool| {
        let mut data = stack.data.lock().unwrap();
        if metadata {
            data.state.retain(|(scope, _), _| scope != SCOPE);
        } else {
            data.metadata = json!({});
        }
    };
    for case in ["metadata alone", "record alone", "not the same"] {
        let stack = switch_stack().await;
        finished_turn(&stack).await;
        picked(&stack, "acp-two", json!({})).await;
        match case {
            "metadata alone" => leave_only(&stack, true),
            "record alone" => leave_only(&stack, false),
            _ => stack.data.lock().unwrap().metadata[PENDING_KEY] = shown.clone(),
        }
        handle_call(&stack.deps, message("go on", json!({})))
            .await
            .unwrap();
        assert_eq!(harness_of(&stack), "acp-fake", "{case}");
        assert_eq!(stack.calls("acp-fake::harness::turn").len(), 2, "{case}");
        // What is left of it is tidied up.
        assert_eq!(stored_pick(&stack), Value::Null, "{case}");
        assert_eq!(own_row(&stack), Value::Null, "{case}");
    }
}

// Prevents: a chat of iii's own that only the switch itself can hand over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_hands_over_a_chat_of_iiis_own() {
    let stack = iii_stack(json!({})).await;
    picked(&stack, "acp-two", big()).await;
    handle_call(&stack.deps, from_a_phone("go on"))
        .await
        .unwrap();
    assert_eq!(harness_of(&stack), "acp-two");
    assert_eq!(runs_on(&stack), on_big());
    assert_eq!(moved_line(&stack)["from"], "iii");
    assert_eq!(written(&stack, "go on"), 1);
    let left = crate::state::get_turn(&stack.deps.iii, "s1", 1000).await;
    assert!(left.unwrap().is_none(), "its turn is no longer the chat's");
}

// Prevents: an answer to iii's question that goes to an agent that never asked,
// or that is refused because of the question it answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_to_iiis_question_goes_to_iii_and_the_pick_stays() {
    let stack = iii_stack(json!({})).await;
    picked(&stack, "acp-two", big()).await;
    let ask = json!({"questions": [{"header": "Fix", "question": "How?",
        "options": [{"label": "Patch"}, {"label": "Rewrite"}]}]});
    let ask = serde_json::from_value(ask).unwrap();
    crate::ask_store::accept(&stack.deps, "s1", "t_iii", "q1", &ask)
        .await
        .unwrap();
    let mut from_console = big();
    from_console["harness"] = json!("acp-two");
    from_console["options"] = json!({"thinking_level": "high"});
    let answer = message("Fix: Patch", from_console);
    let met = send(&stack.deps, answer, "s1", Some(1)).await.unwrap();
    let Met::Goes(req, _) = met else {
        panic!("the answer handed the chat over");
    };
    // iii runs it as it ran the chat before.
    assert_eq!((&req.harness, &req.model), (&None, &None));
    assert_eq!(req.options.unwrap().thinking_level, None);
    assert_eq!(harness_of(&stack), "iii");
    assert_eq!(stored_pick(&stack)["harness"], "acp-two");
    // Said aloud it answers nothing, and the question holds the chat back.
    let spoken = message("Patch it", json!({"options": {"voice": {}}}));
    let refused = send(&stack.deps, spoken, "s1", Some(1)).await;
    assert_eq!(body(refused.err().unwrap())["reason"], "open_card");
}

// Prevents: a message written right after the pick that still goes to the old
// agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_sent_during_a_pick_meets_it() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    let held = stack.deps.locks.guard("s1").await;
    let before = asked(&stack);
    let deps = stack.deps.clone();
    let picking = tokio::spawn(async move { switch(&deps, pick_of("acp-two", big())).await });
    until("the target is looked at", || asked(&stack).0 > before.0).await;
    let gets = asked(&stack).1;
    let sent = sending(&stack, from_a_phone("go on"));
    until("the message waits", || asked(&stack).1 > gets).await;
    drop(held);
    picking.await.unwrap().unwrap();
    sent.await.unwrap().unwrap();
    assert_eq!(harness_of(&stack), "acp-two");
    assert_eq!(runs_on(&stack), on_big());
    assert_eq!(stack.calls("acp-fake::harness::turn").len(), 1);
}

// Prevents: two handovers by two windows, and the second one's message run on
// the model of the agent its writer still saw.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_messages_at_once_hand_the_chat_over_once() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    picked(&stack, "acp-two", big()).await;
    let held = stack.deps.locks.guard("s1").await;
    let before = asked(&stack);
    let first = sending(&stack, message("go on", json!({"harness": "acp-two"})));
    until("the target is looked at", || asked(&stack).0 > before.0).await;
    let gets = asked(&stack).1;
    let second = sending(&stack, from_a_phone("and this"));
    until("the second waits", || asked(&stack).1 > gets).await;
    drop(held);
    first.await.unwrap().unwrap();
    assert_eq!(second.await.unwrap().unwrap().queued, Some(true));
    assert_eq!(stack.calls("session::set-harness").len(), 1);
    assert_eq!(runs_on(&stack), on_big());
    let waiting = crate::state::list_queued(&stack.deps.iii, "s1", 1000)
        .await
        .unwrap();
    let opts = json!(waiting[0].turn_opts);
    let named = ["model", "provider", "thinking_level"].map(|key| opts[key].clone());
    assert_eq!(named, on_big());
}

fn send_stopped(error: HarnessError, has_it: &str) {
    let refused = body(error);
    assert_eq!(
        (&refused["code"], &refused["harness"]),
        (&json!("send_stopped"), &json!(has_it))
    );
}

// Prevents: a chat that moves although the person pressed Stop first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_before_the_move_leaves_the_chat_and_the_pick() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    picked(&stack, "acp-two", big()).await;
    let held = stack.deps.locks.guard("s1").await;
    let before = asked(&stack);
    let sent = sending(&stack, message("go on", json!({})));
    until("the target is looked at", || asked(&stack).0 > before.0).await;
    let deps = stack.deps.clone();
    let stop = StopRequest {
        session_id: "s1".into(),
        ..Default::default()
    };
    let stop = tokio::spawn(async move {
        crate::functions::stop::handle_call(&deps, stop)
            .await
            .unwrap()
    });
    let cancels = &stack.deps.cancels;
    until("the stop is noted", || {
        cancels.stopped_since("s1", Some(0)).is_some()
    })
    .await;
    drop(held);
    send_stopped(sent.await.unwrap().unwrap_err(), "acp-fake");
    stop.await.unwrap();
    nothing_moved(&stack, "go on");
    // Sent again, it is a new wish.
    handle_call(&stack.deps, message("go on", json!({})))
        .await
        .unwrap();
    assert_eq!(harness_of(&stack), "acp-two");
}

// Prevents: a message that starts a turn although the person pressed Stop while
// the chat moved.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_after_the_move_starts_no_turn() {
    let stops_during = |stack: &Stack, call: &'static str| {
        let cancels = stack.deps.cancels.clone();
        let stop = move || cancels.note_stop("s1", cancels.tick(None), None);
        stack.data.lock().unwrap().during = Some((call, Box::new(stop)));
    };
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    picked(&stack, "acp-two", big()).await;
    stops_during(&stack, "session::set-harness");
    let sent = handle_call(&stack.deps, from_a_phone("go on")).await;
    send_stopped(sent.unwrap_err(), "acp-two");
    assert_eq!(harness_of(&stack), "acp-two");
    assert_eq!(written(&stack, "go on"), 0);
    assert!(stack.calls("acp-two::harness::turn").is_empty());
    // The message comes again, and still knows only the old agent's model.
    handle_call(&stack.deps, from_a_phone("go on"))
        .await
        .unwrap();
    assert_eq!(runs_on(&stack), on_big());

    // One that came with the turn stops it.
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    picked(&stack, "acp-two", json!({})).await;
    stops_during(&stack, "acp-two::harness::turn");
    handle_call(&stack.deps, message("go on", json!({})))
        .await
        .unwrap();
    assert!(stack.record("s1").await.stopping);
}

/// A name, the call the harness stops at, and whether the call still did its
/// work.
type Place = (&'static str, fn(&str, &Value) -> bool, bool);

// Prevents: a chat with two agents or none, and a message that is lost, there
// twice, or with both, when the harness stops in the middle of a handover.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_handover_that_is_cut_off_anywhere_goes_on_with_the_same_message() {
    let places: [Place; 6] = [
        ("release", |f, _| f == "acp-fake::harness::release", true),
        ("before the move", |f, _| f == "session::set-harness", false),
        ("after the move", |f, _| f == "session::set-harness", true),
        ("before the message", is_message, false),
        ("after the message", is_message, true),
        ("turn", |f, _| f == "acp-two::harness::turn", true),
    ];
    // The same message again: as the console sends it, and as a client that
    // names no harness and still has the old agent's model.
    let console = message("go on", json!({"harness": "acp-two"}));
    for ((place, at, after), send) in places
        .into_iter()
        .flat_map(|place| [(place, console.clone()), (place, from_a_phone("go on"))])
    {
        let stack = switch_stack().await;
        // The call that gets no answer must not time out before the end comes.
        let patient = WorkerConfig {
            session_timeout_ms: 60_000,
            ..Default::default()
        };
        *stack.deps.config.write().await = std::sync::Arc::new(patient);
        finished_turn(&stack).await;
        picked(&stack, "acp-two", big()).await;
        stack.data.lock().unwrap().dies_at = Some(Death { at, after });
        let cut = sending(&stack, send.clone());
        until(place, || stack.data.lock().unwrap().died).await;
        cut.abort();
        assert!(cut.await.is_err(), "{place}: the send ended");

        handle_call(&stack.deps, send).await.unwrap();
        assert_eq!(harness_of(&stack), "acp-two", "{place}");
        assert_eq!(stored_pick(&stack), Value::Null, "{place}");
        assert_eq!(own_row(&stack), Value::Null, "{place}");
        assert_eq!(written(&stack, "go on"), 1, "{place}");
        assert_eq!(stack.calls("acp-two::harness::turn").len(), 1, "{place}");
        assert_eq!(stack.calls("acp-fake::harness::turn").len(), 1, "{place}");
        assert_eq!(runs_on(&stack), on_big(), "{place}");
        let metadata = stack.data.lock().unwrap().metadata.clone();
        assert_eq!(metadata["model"], "acp-two::big", "{place}");
        let past = metadata["earlier_harnesses"].as_array().map(Vec::len);
        assert_eq!(past, Some(1), "{place}: {metadata}");
    }
}
fn is_message(function: &str, p: &Value) -> bool {
    function == "session::append" && p["message"]["content"][0]["text"] == "go on"
}
