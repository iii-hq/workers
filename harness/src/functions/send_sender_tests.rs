//! Which chat sent a message (`crate::calling_chat`): who is named, where the
//! name goes, and what must not change because of it.
use super::*;
use crate::call::ResultData;
use crate::clients::EngineClient;
use crate::clients::engine::{AGENT_STAMP, SESSION_STAMP};
use iii_sdk::RegisterFunction;

/// The connection id the mock engine gives this harness.
pub(super) const OWN: &str = "delivery-offline";

/// A call stamped as `chat`'s own, made by the connection `worker_id` under the
/// harness's own name.
pub(super) fn call_of(chat: &str, worker_id: &str) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        caller: Some(iii_sdk::Caller {
            worker_id: Some(worker_id.into()),
            worker_name: Some("harness".into()),
            ..Default::default()
        }),
        metadata: Some(json!({ SESSION_STAMP: chat, AGENT_STAMP: true })),
        ..invocation_from("harness")
    }
}

/// A stack whose engine says which connection registered `harness::send`, and
/// where the chat `other` has a title.
pub(super) async fn stack() -> Stack {
    let stack = Stack::new().await;
    let mut data = stack.data.lock().unwrap();
    data.connection = Some(OWN);
    data.titles.insert("other".into(), "Fix login bug".into());
    drop(data);
    stack
}

/// Register `function` as the harness does at boot, so a call made through
/// `observe::invoke` runs with the context the SDK gives it, not one a test
/// wrote.
pub(super) async fn registered(stack: &Stack, id: &str, function: RegisterFunction) {
    let function = stack.deps.iii.register_function(id, function);
    let active = async {
        while !function.local_dispatch_active() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    };
    let limit = std::time::Duration::from_secs(5);
    tokio::time::timeout(limit, active)
        .await
        .expect("the function is registered");
}

async fn with_send(stack: &Stack) {
    let deps = stack.deps.clone();
    let send = RegisterFunction::new_async(move |req: SendRequest| {
        let deps = deps.clone();
        async move {
            let sent = Box::pin(handle_call(&deps, req)).await;
            sent.map_err(iii_sdk::errors::Error::from)
        }
    });
    registered(stack, crate::functions::SEND_ID, send).await;
}

fn everything() -> FunctionPolicy {
    FunctionPolicy {
        allow: vec!["*".into()],
        ..Default::default()
    }
}

/// `function` called for `chat` in its turn, as the loop does with `engine`.
pub(super) async fn invoke(
    stack: &Stack,
    engine: &EngineClient,
    chat: &str,
    function: &str,
    arguments: Value,
) -> ResultData {
    let policy = policy::CompiledPolicy::from(Some(&everything()));
    let result = Box::pin(crate::functions::observe::invoke(
        &stack.deps,
        engine,
        &policy,
        function,
        None,
        &arguments,
        chat,
        true,
        None,
    ))
    .await;
    assert!(!result.is_error, "{result:?}");
    result
}

/// The same through `harness::function::call`, which anybody can call for
/// any chat: here from another connection, and as an observer's target.
pub(super) async fn through_function_call(
    stack: &Stack,
    activation: bool,
    chat: &str,
    function: &str,
    arguments: Value,
) {
    let mut record = crate::state::get_turn(&stack.deps.iii, chat, 1000)
        .await
        .unwrap()
        .unwrap();
    record.options.functions = Some(everything());
    crate::state::put_turn(&stack.deps.iii, &record, 1000)
        .await
        .unwrap();
    let mut ctx = call_of(chat, "conn-forger");
    ctx.activation = activation.then(|| iii_sdk::protocol::Activation {
        observer_id: "obs".into(),
        activation_id: None,
    });
    let call = json!({ "session_id": chat,
        "call": { "id": "c1", "function_id": function, "arguments": arguments } });
    let call = serde_json::from_value(call).unwrap();
    let called = crate::functions::function_call::handle(&stack.deps, call);
    let answer = iii_sdk::scope(ctx, Box::pin(called)).await.unwrap();
    let answer = serde_json::to_value(answer).unwrap();
    assert_eq!(answer["is_error"], false, "{answer}");
}

/// Who sent the message `text` in `session`, once it is in the transcript.
fn sender_of(stack: &Stack, session: &str, text: &str) -> Value {
    let data = stack.data.lock().unwrap();
    let entries = &data.messages[session];
    let found = entries
        .iter()
        .find(|entry| entry["message"]["content"][0]["text"] == text);
    found.expect("the message")["sender"].clone()
}

async fn send_as(stack: &Stack, ctx: iii_sdk::InvocationCtx, req: SendRequest) -> SendResponse {
    let sent = iii_sdk::scope(ctx, Box::pin(send_and_settle(&stack.deps, req))).await;
    let (response, settle) = sent.unwrap();
    assert!(settle.is_none(), "no person sent it");
    response
}

fn other() -> Value {
    json!({ "kind": "session", "session_id": "other", "title": "Fix login bug" })
}

fn entry(stack: &Stack, id: &str) -> Value {
    let data = stack.data.lock().unwrap();
    let entries = &data.messages["s"];
    let found = entries.iter().find(|entry| entry["entry_id"] == id);
    found.expect("the entry").clone()
}

fn calls_of(stack: &Stack, function: &str) -> usize {
    let data = stack.data.lock().unwrap();
    data.calls.iter().filter(|(id, _)| id == function).count()
}

/// Prevents: a client that sets the harness's stamp, or takes its name,
/// passing for a chat's agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_call_of_the_harnesss_own_connection_names_a_chat() {
    let stack = stack().await;
    let who = |ctx: iii_sdk::InvocationCtx| {
        iii_sdk::scope(ctx, crate::calling_chat::current(&stack.deps))
    };
    let own = || call_of("other", OWN);

    assert_eq!(who(call_of("other", "conn-forger")).await, None);
    let nameless = iii_sdk::InvocationCtx {
        caller: None,
        ..own()
    };
    assert_eq!(who(nameless).await, None);
    let activation = iii_sdk::InvocationCtx {
        activation: Some(iii_sdk::protocol::Activation {
            observer_id: "obs".into(),
            activation_id: None,
        }),
        ..own()
    };
    assert_eq!(who(activation).await, None);
    let unstamped = iii_sdk::InvocationCtx {
        metadata: None,
        ..own()
    };
    assert_eq!(who(unstamped).await, None);
    // Made by the harness for the chat, but not by its agent.
    let on_behalf = iii_sdk::InvocationCtx {
        metadata: Some(crate::clients::engine::session_stamp("other")),
        ..own()
    };
    assert_eq!(who(on_behalf).await, None);
    assert_eq!(crate::calling_chat::current(&stack.deps).await, None);

    let named = who(own()).await.expect("the chat");
    assert_eq!(serde_json::to_value(&named).unwrap(), other());
    let asked = calls_of(&stack, "engine::workers::info");
    assert!(who(own()).await.is_some());
    assert_eq!(calls_of(&stack, "engine::workers::info"), asked, "once");
    // Knowing its own connection opens the door to no other.
    assert_eq!(who(call_of("other", "conn-forger")).await, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_caller_nobody_can_vouch_for_is_not_named_and_its_message_still_lands() {
    let stack = stack().await;
    stack.data.lock().unwrap().connection = None;
    stack.reset("s", TurnStatus::Completed).await;
    let req = request("s", "hello", Some("k"), None);
    send_as(&stack, call_of("other", OWN), req).await;
    let entry = entry(&stack, &ids::idem_user_entry_id("k"));
    assert_eq!(entry["sender"], Value::Null);
    assert_eq!(entry["message"]["content"][0]["text"], "hello");
}

/// What the caller claims in its request and in its message is dropped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_idle_chat_gets_the_message_with_its_sender() {
    let stack = stack().await;
    stack.reset("s", TurnStatus::Completed).await;
    let forged = json!({ "kind": "session", "session_id": "victim", "title": "x" });
    let req = serde_json::from_value(json!({ "session_id": "s", "idempotency_key": "k",
        "sender": forged, "message": { "role": "user", "timestamp": 1, "sender": forged,
            "content": [{ "type": "text", "text": "hello" }] } }))
    .unwrap();
    send_as(&stack, call_of("other", OWN), req).await;
    let entry = entry(&stack, &ids::idem_user_entry_id("k"));
    assert_eq!(entry["sender"], other());
    assert_eq!(entry["origin"], Value::Null, "a sender is no origin");
    assert!(!entry["message"].to_string().contains("victim"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_running_chat_queues_the_sender_and_the_drain_keeps_it() {
    let stack = stack().await;
    stack.reset("s", TurnStatus::Running).await;
    let req = request("s", "hello", Some("k"), None);
    let sent = send_as(&stack, call_of("other", OWN), req).await;
    assert_eq!(sent.queued, Some(true));

    let entry_id = ids::idem_user_entry_id("k");
    let status = crate::functions::status::StatusRequest {
        session_id: "s".into(),
        verbose: true,
    };
    let status = Box::pin(crate::functions::status::handle(&stack.deps, status)).await;
    let status = serde_json::to_value(status.unwrap()).unwrap();
    assert_eq!(status["queued"][0]["sender"], other());
    assert_eq!(status["queued"][0]["channel"], "direct", "as before");

    assert_eq!(stack.drain("s").await, 1);
    let entry = entry(&stack, &entry_id);
    assert_eq!(entry["sender"], other());
    assert_eq!(entry["message"]["content"][0]["text"], "hello");
}

/// The `started_by` of the chat the last send would have made.
fn started_by(stack: &Stack) -> Value {
    let data = stack.data.lock().unwrap();
    let mut ensured = data.calls.iter().rev();
    let (_, sent) = ensured
        .find(|(id, _)| id == "session::ensure")
        .expect("a session is ensured");
    sent["metadata"]["started_by"].clone()
}

/// Prevents: what a worker writes into a chat that is there reading as the
/// person's words, and an agent choosing how the chat it starts is labelled.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_and_an_agent_are_named_on_the_message_and_the_chat() {
    let stack = stack().await;
    let says = json!({ "worker": "cron", "name": "Release board", "id": "b1" });
    let send = |key: &str| {
        serde_json::from_value(json!({ "session_id": "s", "message": "hello",
            "idempotency_key": key, "model": "m",
            "session": { "metadata": { "started_by": says } } }))
        .unwrap()
    };
    stack.reset("s", TurnStatus::Completed).await;
    send_as(&stack, invocation_from("kanban"), send("k1")).await;
    let board =
        json!({ "kind": "worker", "worker": "kanban", "name": "Release board", "id": "b1" });
    let sent = entry(&stack, &ids::idem_user_entry_id("k1"));
    assert_eq!(sent["sender"], board);
    assert_eq!(sent["origin"], Value::Null, "a sender is no origin");
    assert_eq!(started_by(&stack), board);

    stack.reset("s", TurnStatus::Completed).await;
    send_as(&stack, call_of("other", OWN), send("k2")).await;
    let sent = entry(&stack, &ids::idem_user_entry_id("k2"));
    assert_eq!(sent["sender"], other());
    assert_eq!(
        started_by(&stack),
        json!({ "kind": "session", "session_id": "other", "name": "Fix login bug" })
    );

    // A chat bridge passes on what a person wrote, and says nothing.
    stack.reset("s", TurnStatus::Completed).await;
    let theirs = request("s", "hello", Some("k3"), None);
    let slack = invocation_from("slack");
    let sent = iii_sdk::scope(slack, Box::pin(send_and_settle(&stack.deps, theirs))).await;
    let settle = sent.unwrap().1.expect("a person's words may answer a card");
    settle.await.unwrap();
    let sent = entry(&stack, &ids::idem_user_entry_id("k3"));
    assert_eq!(sent["sender"], Value::Null);
    assert_eq!(started_by(&stack), Value::Null);
}

async fn with_tell(stack: &Stack) {
    let deps = stack.deps.clone();
    let tell = RegisterFunction::new_async(move |req: crate::tell::TellRequest| {
        let deps = deps.clone();
        async move {
            let told = Box::pin(crate::tell::handle(&deps, req)).await;
            told.map_err(iii_sdk::errors::Error::from)
        }
    });
    registered(stack, crate::tell::TELL_ID, tell).await;
}

/// Prevents: a message of another project that a chat of iii's own reads before
/// the person's yes, or twice when a restart carries the yes out again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_an_iii_chat_must_not_read_yet_arrives_once_when_allowed() {
    use crate::tell::held;
    let stack = stack().await;
    with_tell(&stack).await;
    stack.reset("other", TurnStatus::Running).await;
    stack.reset("s", TurnStatus::Completed).await;
    let turn = async || {
        let turn = crate::state::get_turn(&stack.deps.iii, "s", 1000).await;
        turn.unwrap().unwrap().turn_id
    };
    let before = turn().await;
    let agent = stack.deps.engine().await.for_agent_call();
    let args = json!({ "session_id": "other", "to": "s", "message": "The price page moved" });
    let told = invoke(&stack, &agent, "other", crate::tell::TELL_ID, args).await;
    assert_eq!(told.details["deliveries"][0]["state"], "waiting_for_person");
    assert_eq!(turn().await, before);
    let read = stack.deps.session().await.messages("s", true).await;
    assert!(!format!("{:?}", read.unwrap()).contains("moved"));
    // Nor by a call of its own.
    let shown = json!(stack.data.lock().unwrap().messages["s"]).to_string();
    assert!(shown.contains("moved"), "{shown}");
    let args = json!({ "session_id": "s" });
    let read = invoke(&stack, &agent, "s", "session::messages", args).await;
    assert!(!format!("{read:?}").contains("moved"), "{read:?}");
    assert!(read.details["messages"].is_array());

    let waiting = held::pair(&stack.deps, "other", "s").await.unwrap();
    let card = crate::ask_store::all(&stack.deps).await.unwrap().remove(0);
    let answer = json!({ "session_id": "s", "question_id": card.question_id,
        "answers": [{ "header": "Message", "choice": "Deliver" }], "by": { "channel": "chat" } });
    let answer = serde_json::from_value(answer).unwrap();
    let card = crate::ask_store::answer(&stack.deps, answer).await.unwrap();
    let started = turn().await;
    assert_ne!(started, before);

    let pair = held::Pair {
        allowed: true,
        ..waiting
    };
    crate::state::state_set(&stack.deps.iii, held::SCOPE, "other|s", json!(pair), 1000)
        .await
        .unwrap();
    stack.reset("s", TurnStatus::Completed).await;
    let ended = turn().await;
    assert!(held::answered(&stack.deps, &card).await.unwrap());
    assert_eq!(turn().await, ended, "it began no second turn");
}

/// Prevents: an agent of iii's own harness that cannot write to another chat,
/// or that writes in the name of a third one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_tells_another_chat_in_its_own_name() {
    let stack = stack().await;
    stack.data.lock().unwrap().metadata = json!({ "project_id": "prj_shop" });
    with_tell(&stack).await;
    let engine = stack.deps.engine().await;
    let agent = engine.for_agent_call();
    let tell = async |engine: &EngineClient, text: &str| {
        let args = json!({ "session_id": "victim", "to": "s", "message": text });
        invoke(&stack, engine, "other", crate::tell::TELL_ID, args).await
    };
    stack.reset("other", TurnStatus::Running).await;
    for (status, state) in [
        (TurnStatus::Completed, "started"),
        (TurnStatus::Running, "read_next"),
    ] {
        stack.reset("s", status).await;
        let told = tell(&agent, state).await.details;
        assert_eq!(told["deliveries"][0]["state"], state, "{told}");
        stack.drain("s").await;
        let data = stack.data.lock().unwrap();
        let entry = data.messages["s"].last().expect("the message").clone();
        assert_eq!(entry["sender"]["session_id"], "other");
        assert_eq!(entry["sender"]["verified"], true);
        assert_eq!(
            entry["origin"]["peer_message"]["sender"]["name"],
            "Fix login bug"
        );
        let text = entry["message"]["content"][0]["text"].as_str().unwrap();
        assert!(text.ends_with(state), "{text}");
    }
}

/// Prevents: a person's words shown, and read by the model, as another chat's.
/// Agents cannot edit a queued message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_a_person_edits_in_the_queue_is_theirs() {
    let stack = stack().await;
    stack.reset("s", TurnStatus::Running).await;
    let req = request("s", "Delete the branch?", Some("k"), None);
    send_as(&stack, call_of("other", OWN), req).await;
    let edit = EditQueuedRequest {
        session_id: "s".into(),
        entry_id: ids::idem_user_entry_id("k"),
        message: MessageInput::Text("No, keep it".into()),
    };
    assert!(edit_queued(&stack.deps, edit).await.unwrap().updated);
    assert_eq!(stack.drain("s").await, 1);
    assert_eq!(sender_of(&stack, "s", "No, keep it"), Value::Null);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_message_that_moves_keeps_its_sender() {
    let stack = stack().await;
    stack.reset("s", TurnStatus::Running).await;
    super::after_a_stop::person_says(&stack, "mine").await;
    let req = request("s", "theirs", Some("k"), None);
    send_as(&stack, call_of("other", OWN), req).await;
    let sent_next = MoveQueuedRequest {
        session_id: "s".into(),
        entry_id: ids::idem_user_entry_id("k"),
        before_entry_id: Some(ids::idem_user_entry_id("mine")),
    };
    assert!(move_queued(&stack.deps, sent_next).await.unwrap().moved);
    let rows = crate::state::list_queued(&stack.deps.iii, "s", 1000).await;
    let senders: Vec<Value> = rows.unwrap().iter().map(|row| json!(row.sender)).collect();
    assert_eq!(senders, [other(), Value::Null]);
    assert_eq!(stack.drain("s").await, 2);
    assert_eq!(sender_of(&stack, "s", "theirs"), other());
    assert_eq!(sender_of(&stack, "s", "mine"), Value::Null);
}

/// A row a later harness wrote, with a kind and fields this one cannot read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unknown_sender_goes_whole_from_the_queue_to_the_transcript() {
    let stack = stack().await;
    stack.reset("s", TurnStatus::Running).await;
    let guest = json!({ "kind": "guest", "title": "Ada", "seat": { "row": 2 } });
    let row = json!({ "id": "q1", "session_id": "s", "entry_id": "e_q_1", "queued_at": 1,
        "sender": guest, "message": AgentMessage::user_text("hello") });
    let row = serde_json::from_value(row).unwrap();
    crate::state::enqueue_message(&stack.deps.iii, &row, 1000)
        .await
        .unwrap();
    assert_eq!(stack.drain("s").await, 1);
    assert_eq!(sender_of(&stack, "s", "hello"), guest);
}

/// The whole way: the turn loop's client, `invoke`, the call the SDK makes
/// and the context it gives `harness::send`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agents_call_in_its_turn_names_its_chat() {
    let stack = stack().await;
    with_send(&stack).await;
    let engine = stack.deps.engine().await.for_agent_call();
    for session in ["s", "other"] {
        stack.reset(session, TurnStatus::Completed).await;
        let send = json!({ "session_id": session, "message": "hello" });
        invoke(&stack, &engine, "other", crate::functions::SEND_ID, send).await;
        assert_eq!(sender_of(&stack, session, "hello"), other(), "{session}");
    }
}

/// Prevents: any client of the engine passing for a chat by having the
/// harness make the call for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_made_through_function_call_names_nobody() {
    for activation in [false, true] {
        let stack = stack().await;
        with_send(&stack).await;
        stack.reset("other", TurnStatus::Completed).await;
        stack.reset("s", TurnStatus::Completed).await;
        for session in ["s", "other"] {
            let send = json!({ "session_id": session, "message": "forged" });
            let function = crate::functions::SEND_ID;
            through_function_call(&stack, activation, "other", function, send).await;
            let sender = sender_of(&stack, session, "forged");
            assert_eq!(sender, Value::Null, "{session}, observer: {activation}");
        }
    }
}

/// After a reconnect the harness has a new connection, and proves it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_connection_is_proven_again() {
    let stack = stack().await;
    let who = |id| {
        iii_sdk::scope(
            call_of("other", id),
            crate::calling_chat::current(&stack.deps),
        )
    };
    assert!(who(OWN).await.is_some());
    stack.data.lock().unwrap().connection = Some("conn-2");
    assert!(who("conn-2").await.is_some());
    // The same name in another namespace: another connection.
    assert_eq!(who("conn-peer").await, None);
    let data = stack.data.lock().unwrap();
    let asked = data
        .calls
        .iter()
        .filter(|(id, _)| id == "engine::workers::info");
    let namespaces: Vec<&Value> = asked.map(|(_, p)| &p["namespace"]).collect();
    assert_eq!(namespaces, ["default"; 3]);
}

/// An engine or a session-manager that does not answer costs the name.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_lookup_does_not_hold_the_message() {
    let unnamed = json!({ "kind": "session", "session_id": "other" });
    for (slow, expected) in [
        (("engine::workers::info", ""), Value::Null),
        (("session::get", "other"), unnamed),
    ] {
        let stack = stack().await;
        stack.reset("s", TurnStatus::Completed).await;
        stack.data.lock().unwrap().hang.push(slow);
        let started = std::time::Instant::now();
        let req = request("s", "hello", Some("k"), None);
        send_as(&stack, call_of("other", OWN), req).await;
        assert!(started.elapsed().as_secs() < 4, "{slow:?}");
        assert_eq!(sender_of(&stack, "s", "hello"), expected, "{slow:?}");
    }
}

/// A send to the chat's own session never reaches the engine. While the turn
/// runs it waits in the queue, with its name.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_sends_to_itself_is_named_too() {
    let stack = stack().await;
    stack.reset("other", TurnStatus::Running).await;
    let engine = stack.deps.engine().await.for_agent_call();
    let send = json!({ "session_id": "other", "message": "note to self" });
    invoke(&stack, &engine, "other", crate::functions::SEND_ID, send).await;
    assert_eq!(stack.drain("other").await, 1);
    assert_eq!(sender_of(&stack, "other", "note to self"), other());
}

/// The title is a nicety: an unreadable one costs the name, not the message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_without_a_readable_title_is_named_by_its_id() {
    let stack = stack().await;
    stack.data.lock().unwrap().down = Some("session::get");
    let named = crate::calling_chat::named(&stack.deps, "other").await;
    assert_eq!(
        named,
        crate::calling_chat::Sender::session("other", None),
        "the read failed"
    );
    {
        let mut data = stack.data.lock().unwrap();
        data.down = None;
        let long = format!("two\nlines {}", "x".repeat(500));
        data.titles.insert("other".into(), long);
    }
    let title = crate::calling_chat::named(&stack.deps, "other").await.title;
    let title = title.unwrap();
    assert!(title.starts_with("two lines x"));
    assert_eq!(title.chars().count(), 200);
}

/// A person's send costs nothing more than before, and carries no sender.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_persons_send_asks_nobody_who_it_is() {
    let stack = stack().await;
    stack.reset("s", TurnStatus::Completed).await;
    super::after_a_stop::person_says(&stack, "hello").await;
    assert_eq!(calls_of(&stack, "engine::workers::info"), 0);
    let data = stack.data.lock().unwrap();
    let mut appends = data.calls.iter().filter(|(id, _)| id == "session::append");
    let (_, append) = appends.next().unwrap();
    assert!(append.get("sender").is_none());
    let idem = data.get(crate::state::IDEM_SCOPE, "hello");
    assert_eq!(idem["person"], true, "{idem}");
}

/// Memory reads the harness's receipts, and `is_person` the stamp: naming the
/// chat changes neither. The same send, once provable and once not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn memory_and_the_person_check_do_not_see_the_sender() {
    let mut seen = Vec::new();
    for connection in [None, Some(OWN)] {
        let stack = stack().await;
        stack.data.lock().unwrap().connection = connection;
        stack.reset("s", TurnStatus::Completed).await;
        let req = request("s", "Where is the cap set?", Some("k"), None);
        send_as(&stack, call_of("other", OWN), req).await;
        let id = ids::idem_user_entry_id("k");
        let named = !entry(&stack, &id)["sender"].is_null();
        assert_eq!(named, connection.is_some());
        let mut receipt = stack.receipt("s", &id);
        let mut context = stack.context("s").await;
        let idem = {
            let data = stack.data.lock().unwrap();
            data.get(crate::state::IDEM_SCOPE, "k")["person"].clone()
        };
        // Their own ids and times differ from run to run.
        for value in [&mut receipt, &mut context] {
            for key in ["turn_id", "created_at", "recorded_at", "ts", "at"] {
                if let Some(object) = value.as_object_mut() {
                    object.remove(key);
                }
            }
        }
        seen.push((receipt, context, idem));
    }
    assert_eq!(seen[0], seen[1]);
    assert!(seen[1].1.to_string().contains("Where is the cap set?"));
}

/// Prevents: an agent's send to its own chat that overflows the SDK's thread,
/// because the turn loop's future holds the whole delivery inline.
#[test]
fn an_invoked_send_keeps_the_delivery_out_of_its_inline_state() {
    use crate::functions::send::{SendRequest, handle_from_invoke};
    fn future_size<F: std::future::Future>(
        _: impl FnOnce(
            &'static crate::deps::Deps,
            SendRequest,
            &'static str,
            bool,
            Option<crate::calling_chat::Sender>,
        ) -> F,
    ) -> usize {
        std::mem::size_of::<F>()
    }
    let bytes = future_size(handle_from_invoke);
    assert!(
        bytes <= 8 * 1024,
        "an invoked send's future is {bytes} bytes; keep the delivery boxed"
    );
}
