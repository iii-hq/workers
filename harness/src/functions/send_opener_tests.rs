//! Who opened a session that a client made before the first message (D-269).
use super::*;
use iii_activity::ExecutionContext;

const BROWSER: &str = "browser:5f0c";
const OPENED_BY: &str = crate::activity::context::METADATA_KEY;

fn from(origin: &str, by: Option<&str>) -> Value {
    json!(ExecutionContext::default().started_from(origin, by))
}

/// The key a client of the person's makes for a message.
fn a_clients_key() -> String {
    format!("msg-{}", uuid::Uuid::new_v4())
}

fn first_send(session: &str, key: Option<&str>) -> SendRequest {
    let mut req = request(session, "Publish my commits of site-loja", key, None);
    req.model = Some("m".into());
    req
}

/// A send of what the person types in the client `worker`.
async fn typed_in(stack: &Stack, worker: &str, session: &str) {
    let send = first_send(session, Some(&a_clients_key()));
    // On the heap: a test that sends several times would hold each on its stack.
    let call = Box::pin(handle_call(&stack.deps, send));
    iii_sdk::scope(invocation_from(worker), call).await.unwrap();
}

/// A send that comes in with where its work came from, as a channel's or a schedule's.
async fn comes_from(stack: &Stack, origin: &str, by: &str, session: &str) {
    let send = first_send(session, Some(&format!("{origin}-1")));
    let context = ExecutionContext::default().started_from(origin, Some(by));
    let call = Box::pin(handle_call(&stack.deps, send));
    let call = iii_sdk::scope(invocation_from(origin), call);
    iii_activity::with_context(&context, call).await.unwrap();
}

fn origin_of(stack: &Stack, session: &str) -> Value {
    let data = stack.data.lock().unwrap();
    let patched = data.patched.get(session);
    patched.map_or(Value::Null, |kept| {
        kept.get(OPENED_BY).cloned().unwrap_or_default()
    })
}

/// What session-manager holds of a message sent before, and the mark its send left.
fn said_before(stack: &Stack, session: &str, key: &str, person: bool) {
    let entry = crate::ids::idem_user_entry_id(key);
    let record = json!({
        "session_id": session, "turn_id": "t", "entry_id": entry, "ts": 1, "person": person,
    });
    let message = json!({ "role": "user", "content": [], "timestamp": 1 });
    let mut data = stack.data.lock().unwrap();
    data.state
        .insert((crate::state::IDEM_SCOPE.into(), key.into()), record);
    let messages = data.messages.entry(session.into()).or_default();
    messages.push(json!({ "entry_id": entry, "message": message }));
}

// Prevents: a chat the person begins in the Console, which makes its session
// first, being nobody's: its agent pushed their commits to production.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_first_message_of_a_session_says_who_opened_it() {
    let stack = Stack::new().await;
    typed_in(&stack, BROWSER, "console").await;
    assert_eq!(origin_of(&stack, "console"), from("chat", None));
    typed_in(&stack, "harness-tui-1", "terminal").await;
    assert_eq!(origin_of(&stack, "terminal"), from("terminal", None));
    comes_from(&stack, "slack", "thread", "slack").await;
    assert_eq!(origin_of(&stack, "slack"), from("slack", Some("thread")));
    // A worker that sends for somebody it does not name is named.
    typed_in(&stack, "mail-bridge", "bridge").await;
    assert_eq!(
        origin_of(&stack, "bridge"),
        from("chat", Some("mail-bridge"))
    );
    // As the turn begins, what it may do is told by who opened its session.
    let data = stack.data.lock().unwrap();
    let at = |is: &dyn Fn(&str, &Value) -> bool| {
        data.calls.iter().position(|(id, p)| is(id, p)).unwrap()
    };
    let said = at(&|id, p| id == "session::patch-meta" && p["session_id"] == "console");
    let begins = at(&|id, p| id == "state::set" && p["key"] == "console");
    assert!(said < begins, "{said} {begins}");
}

// Prevents: a session that a schedule keeps, or an agent makes, being the
// person's because they write in it later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_into_a_session_that_has_to_exist_says_it_too() {
    let stack = Stack::new().await;
    let mut send = first_send("s", Some("cron-1"));
    let options = send.options.as_mut().unwrap();
    options.require_existing_session = true;
    options.metadata = Some(json!({ "fs_scope": { "root": "/repo" } }));
    let context = ExecutionContext::default().started_from("cron", Some("nightly"));
    let call = Box::pin(handle_call(&stack.deps, send));
    let call = iii_sdk::scope(invocation_from("cron"), call);
    iii_activity::with_context(&context, call).await.unwrap();
    assert_eq!(origin_of(&stack, "s"), from("cron", Some("nightly")));
    typed_in(&stack, BROWSER, "s").await;
    assert_eq!(origin_of(&stack, "s"), from("cron", Some("nightly")));
}

// Prevents: a channel, a schedule or another agent taking a conversation of
// the person's for its own, and the person one of theirs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_later_message_does_not_change_who_opened_a_session() {
    let stack = Stack::new().await;
    let agent = async |session: &str| {
        let context = ExecutionContext {
            activity_id: Some("default:harness:agent.session:other".into()),
            ..Default::default()
        };
        let send = first_send(session, None);
        let send = Box::pin(handle_from_invoke(&stack.deps, send, "other", false));
        iii_activity::with_context(&context, send).await.unwrap();
    };
    typed_in(&stack, BROWSER, "theirs").await;
    comes_from(&stack, "slack", "thread", "theirs").await;
    comes_from(&stack, "cron", "nightly", "theirs").await;
    agent("theirs").await;
    typed_in(&stack, "harness-tui-1", "theirs").await;
    assert_eq!(origin_of(&stack, "theirs"), from("chat", None));

    agent("an-agents").await;
    typed_in(&stack, BROWSER, "an-agents").await;
    let of_the_agent = json!({ "activity_id": "default:harness:agent.session:other" });
    assert_eq!(origin_of(&stack, "an-agents"), of_the_agent);

    // A script says nothing of itself, and its session stays without it.
    let scripts = first_send("a-scripts", None);
    Box::pin(handle_call(&stack.deps, scripts)).await.unwrap();
    typed_in(&stack, BROWSER, "a-scripts").await;
    assert_eq!(origin_of(&stack, "a-scripts"), Value::Null);
}

// Prevents: of two messages sent at once into an empty session, the second
// one saying who opened it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn of_two_messages_at_once_the_one_that_got_in_first_says_it() {
    let stack = Stack::new().await;
    let lands = |data: &mut Data| {
        let message = json!({ "role": "user", "content": [], "timestamp": 1 });
        let entry = json!({ "entry_id": "e_1", "message": message });
        data.messages.insert("s".into(), vec![entry]);
    };
    stack.data.lock().unwrap().meanwhile = Some(("session::append", Box::new(lands)));
    typed_in(&stack, BROWSER, "s").await;
    assert_eq!(stack.data.lock().unwrap().messages["s"].len(), 2);
    assert_eq!(origin_of(&stack, "s"), Value::Null);

    // The other one says it between this one's look and its write.
    let says = |data: &mut Data| {
        let kept = data.patched.entry("t".into()).or_default();
        kept.insert(OPENED_BY.into(), from("slack", Some("thread")));
    };
    stack.data.lock().unwrap().meanwhile = Some(("session::messages", Box::new(says)));
    typed_in(&stack, BROWSER, "t").await;
    assert_eq!(origin_of(&stack, "t"), from("slack", Some("thread")));
}

// Prevents: the chats the person had before their first message said so never
// being theirs, or one that nobody can tell of being taken for theirs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_conversation_is_theirs_when_they_typed_its_first_message() {
    let stack = Stack::new().await;
    let key = a_clients_key();
    said_before(&stack, "theirs", &key, true);
    comes_from(&stack, "slack", "thread", "theirs").await;
    assert_eq!(origin_of(&stack, "theirs"), Value::Null, "not their send");
    typed_in(&stack, BROWSER, "theirs").await;
    assert_eq!(origin_of(&stack, "theirs"), from("chat", None));

    // In the turn that runs, it is said before the message waits for it.
    said_before(&stack, "busy", &a_clients_key(), true);
    stack.reset("busy", TurnStatus::Running).await;
    typed_in(&stack, BROWSER, "busy").await;
    assert_eq!(origin_of(&stack, "busy"), from("chat", None));

    // The mark of a message of Slack's says that a person wrote it, too.
    said_before(&stack, "a-channels", "slack-C1-17.2", true);
    said_before(&stack, "a-workers", &a_clients_key(), false);
    let copied = json!([{ "entry_id": "e_copy", "message": { "role": "user", "content": [], "timestamp": 1 } }]);
    let unmarked = crate::ids::idem_user_entry_id(&a_clients_key());
    let unmarked = json!([{ "entry_id": unmarked, "message": copied[0]["message"] }]);
    {
        let messages = &mut stack.data.lock().unwrap().messages;
        messages.insert("a-copy".into(), copied.as_array().cloned().unwrap());
        messages.insert("unmarked".into(), unmarked.as_array().cloned().unwrap());
    }
    for doubt in ["a-channels", "a-workers", "a-copy", "unmarked"] {
        typed_in(&stack, BROWSER, doubt).await;
        assert_eq!(origin_of(&stack, doubt), Value::Null, "{doubt}");
    }
}

// Prevents: a side chat or a sub-agent becoming a conversation of the person's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_and_a_sub_agent_stay_what_they_are() {
    let stack = Stack::new().await;
    for (session, of) in [
        ("side", json!({ "side_chat_of": "main" })),
        ("child", json!({ "parent_session_id": "main" })),
    ] {
        let kept = of.as_object().cloned().unwrap();
        let patched = &mut stack.data.lock().unwrap().patched;
        patched.insert(session.into(), kept);
    }
    for session in ["side", "child"] {
        typed_in(&stack, BROWSER, session).await;
        assert_eq!(origin_of(&stack, session), Value::Null, "{session}");
    }
}

// Prevents: a message lost because who opened its session could not be stored.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_goes_on_when_who_opened_its_session_cannot_be_stored() {
    let stack = Stack::new().await;
    for down in ["session::messages", "session::patch-meta"] {
        stack.data.lock().unwrap().down = Some(down);
        typed_in(&stack, BROWSER, down).await;
        assert_eq!(origin_of(&stack, down), Value::Null);
        let turn = crate::state::get_turn(&stack.deps.iii, down, 1000).await;
        assert_eq!(turn.unwrap().unwrap().status, TurnStatus::Running);
        // The next one says it.
        stack.data.lock().unwrap().down = None;
        typed_in(&stack, BROWSER, down).await;
        assert_eq!(origin_of(&stack, down), from("chat", None), "{down}");
    }
}
