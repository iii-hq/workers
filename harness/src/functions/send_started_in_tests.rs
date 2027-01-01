//! Which chat started this one (`crate::started_in`): the origin each start
//! gets, the chain, and what never changes it.
use super::sender::{OWN, call_of};
use super::*;
use crate::started_in::{Records, SCOPE, SINCE_SCOPE};

/// Before and after the harness began to keep this.
const OLD: i64 = 500;
const NEW: i64 = 4_000_000_000_000;

/// A stack where every session is new but `other`, and where some workers
/// registered a function of their own.
async fn stack() -> Stack {
    let stack = super::sender::stack().await;
    let mut data = stack.data.lock().unwrap();
    data.made_at = Some(NEW);
    data.born.insert("other".into(), OLD);
    for (worker, function) in [
        ("cron-nightly", "cron::schedules::create"),
        ("flows", "workflow::start"),
        ("slack-support", "slack::events"),
        ("tg-family", "telegram-bot::webhook"),
        ("talk", "voice::call::start"),
        ("cc", "provider::claude-code::stream"),
    ] {
        data.registers.insert(worker.into(), function);
    }
    drop(data);
    stack
}

/// A call of the worker `worker` on the connection `worker_id`.
fn from(worker: &str, worker_id: &str) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        caller: Some(iii_sdk::Caller {
            worker_id: Some(worker_id.into()),
            worker_name: Some(worker.into()),
            ..Default::default()
        }),
        ..invocation_from(worker)
    }
}

fn browser() -> iii_sdk::InvocationCtx {
    from("browser:1", "c")
}

/// `ctx` with the baggage of a call made in `session`'s turn.
fn in_turn_of(session: &str, ctx: iii_sdk::InvocationCtx) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        baggage: Some(format!("iii.session.id={session},iii.message.id=t_1")),
        ..ctx
    }
}

async fn send_with(
    stack: &Stack,
    ctx: iii_sdk::InvocationCtx,
    extra: Value,
) -> Result<SendResponse, HarnessError> {
    let mut req = json!({ "message": "hello", "model": "m" });
    let fields = extra.as_object().unwrap().clone();
    req.as_object_mut().unwrap().extend(fields);
    let req = serde_json::from_value(req).unwrap();
    iii_sdk::scope(ctx, Box::pin(handle_call(&stack.deps, req))).await
}

async fn send_to(
    stack: &Stack,
    ctx: iii_sdk::InvocationCtx,
    chat: &str,
) -> Result<SendResponse, HarnessError> {
    send_with(stack, ctx, json!({ "session_id": chat })).await
}

/// How `chat` is recorded as started, for the session made when it was.
fn kept(stack: &Stack, chat: &str) -> Value {
    let data = stack.data.lock().unwrap();
    let mut row = data.get(SCOPE, chat);
    if let Some(row) = row.as_object_mut() {
        let made_at = data.born.get(chat).copied().unwrap_or(NEW);
        assert_eq!(row.remove("created_at"), Some(json!(made_at)));
    }
    row
}

/// What a send of `ctx` that makes `chat` records.
async fn start(stack: &Stack, ctx: iii_sdk::InvocationCtx, chat: &str) -> Value {
    stack.data.lock().unwrap().absent.insert(chat.into());
    send_to(stack, ctx, chat).await.unwrap();
    kept(stack, chat)
}

/// What a pre-call hook is told, by a harness that starts now or by this one.
async fn told(stack: &Stack, records: &Records, chat: &str) -> Value {
    json!(records.of(&stack.deps.iii, chat).await)
}

fn put(stack: &Stack, chat: &str, mut row: Value) {
    row["created_at"] = json!(NEW);
    let mut data = stack.data.lock().unwrap();
    data.state.insert((SCOPE.into(), chat.into()), row);
}

fn origin(origin: &str) -> Value {
    json!({ "origin": origin, "chain": [] })
}

fn worker(name: &str) -> Value {
    json!({ "origin": "worker", "chain": [], "worker": name })
}

/// A schedule's or a workflow's start, in the worker `worker`.
fn by_kind(kind: &str, worker: &str) -> Value {
    json!({ "origin": kind, "chain": [], "worker": worker })
}

fn chat(chain: &[&str]) -> Value {
    json!({ "origin": "chat", "chain": chain })
}

/// By a client only its name speaks for, here or above.
fn name_only(mut started_in: Value) -> Value {
    started_in["name_only"] = json!(true);
    started_in
}

/// Started by `worker`, for the first of `chain`.
fn through(chain: &[&str], worker: &str) -> Value {
    json!({ "origin": "chat", "chain": chain, "worker": worker })
}

/// The calls about how chats were started.
fn asked(stack: &Stack) -> usize {
    let data = stack.data.lock().unwrap();
    let ours = |(_, p): &&(String, Value)| p["scope"] == SCOPE || p["scope"] == SINCE_SCOPE;
    data.calls.iter().filter(ours).count()
}

fn deleted(stack: &Stack) -> Vec<Value> {
    let data = stack.data.lock().unwrap();
    let calls = data.calls.iter().filter(|(id, _)| id == "session::delete");
    calls.map(|(_, p)| p["session_id"].clone()).collect()
}

fn has_turn(stack: &Stack, chat: &str) -> bool {
    let data = stack.data.lock().unwrap();
    !data.get(crate::state::TURN_SCOPE, chat).is_null()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_start_gets_its_origin() {
    let stack = stack().await;
    let activation = iii_sdk::InvocationCtx {
        activation: Some(iii_sdk::protocol::Activation {
            observer_id: "obs".into(),
            activation_id: None,
        }),
        ..from("reports", OWN)
    };
    // Made by the harness for a chat, but not by its agent.
    let on_behalf = iii_sdk::InvocationCtx {
        metadata: Some(crate::clients::engine::session_stamp("other")),
        ..from("harness", OWN)
    };
    let another_function = iii_sdk::InvocationCtx {
        function_id: "harness::function::call".into(),
        ..browser()
    };
    let nobody = iii_sdk::InvocationCtx {
        caller: None,
        ..from("", "")
    };
    stack.data.lock().unwrap().absent.insert("not-there".into());
    let cases = [
        (browser(), name_only(origin("person"))),
        (
            from("ide-apple-4F2A-0a1b2c3d", "c"),
            name_only(origin("person")),
        ),
        (
            from("iii-desktop-0a1b2c3d", "c"),
            name_only(origin("person")),
        ),
        (
            from("harness-tui-0a1b2c3d", "c"),
            name_only(origin("person")),
        ),
        // By what they registered, whatever they are called.
        (from("slack-support", OWN), origin("person")),
        (from("talk", OWN), origin("person")),
        (from("cc", OWN), origin("person")),
        (
            from("cron-nightly", OWN),
            by_kind("schedule", "cron-nightly"),
        ),
        (from("flows", OWN), by_kind("workflow", "flows")),
        // Its baggage names the chat it writes to, made or not.
        (
            in_turn_of("pending-7", from("tg-family", OWN)),
            origin("person"),
        ),
        // Another connection has that name here.
        (from("slack-support", "c"), worker("slack-support")),
        (from("cron-nightly", "c"), worker("cron-nightly")),
        (from("slack", OWN), worker("slack")),
        (from("reports", OWN), worker("reports")),
        (from("code-runner", OWN), worker("code-runner")),
        (call_of("other", OWN), chat(&["other"])),
        (in_turn_of("other", browser()), name_only(chat(&["other"]))),
        (
            in_turn_of("other", from("cron-nightly", OWN)),
            chat(&["other"]),
        ),
        (
            in_turn_of("other", from("code-runner", OWN)),
            through(&["other"], "code-runner"),
        ),
        (
            in_turn_of("not-there", from("reports", OWN)),
            origin("unknown"),
        ),
        // On another connection than this harness's.
        (call_of("other", "conn-other"), origin("unknown")),
        (from("iii-cli:call", "c"), origin("unknown")),
        (
            in_turn_of("other", from("iii-cli:call", "c")),
            origin("unknown"),
        ),
        (from("host:42", "c"), origin("unknown")),
        (activation, origin("unknown")),
        (on_behalf, origin("unknown")),
        (another_function, origin("unknown")),
        (nobody, origin("unknown")),
    ];
    for (n, (ctx, expected)) in cases.into_iter().enumerate() {
        let who = format!("{ctx:?}");
        let got = start(&stack, ctx, &format!("new-{n}")).await;
        assert_eq!(got, expected, "{who}");
    }
    // The engine cannot say what the caller registered.
    stack.data.lock().unwrap().connection = None;
    let late = start(&stack, from("flows", OWN), "late").await;
    assert_eq!(late, origin("unknown"));
}

/// Prevents: a chat a worker starts for another one reading as if the agent of
/// that one had started it itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_that_names_a_chat_is_named_with_it() {
    let stack = stack().await;
    put(&stack, "report", worker("reports"));
    let by = |name: &str| in_turn_of("report", from(name, OWN));
    assert_eq!(
        start(&stack, by("reports"), "same").await,
        through(&["report"], "reports")
    );
    let mut second = through(&["report"], "code-runner");
    second["chain_cut"] = json!(true);
    assert_eq!(start(&stack, by("code-runner"), "second").await, second);
    // Below it, too.
    let below = start(&stack, in_turn_of("same", browser()), "below").await;
    let through_both = through(&["same", "report"], "reports");
    assert_eq!(below, name_only(through_both));
}

/// Prevents: a chat that an agent starts in a schedule's chat reading as if a
/// person were above it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_below_a_schedules_names_its_worker() {
    let stack = stack().await;
    let nightly = start(&stack, from("cron-nightly", OWN), "nightly").await;
    assert_eq!(nightly, by_kind("schedule", "cron-nightly"));
    let below = start(&stack, in_turn_of("nightly", browser()), "below").await;
    let named = through(&["nightly"], "cron-nightly");
    assert_eq!(below, name_only(named));
}

/// The turn that calls spawns; a request can name any parent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_spawn_is_the_turns_that_calls_it_and_a_direct_one_the_callers() {
    let stack = stack().await;
    let task = json!({ "task": "say hi", "model": "m" });
    spawn_in_a_turn(&stack, &task).await.unwrap();
    assert_eq!(kept(&stack, "created-child"), chat(&["other"]));
    let named = json!({ "task": "say hi", "model": "m", "parent_session_id": "other",
        "session_id": "direct" });
    spawn_directly(&stack, browser(), named).await.unwrap();
    assert_eq!(kept(&stack, "direct"), name_only(origin("person")));
}

async fn spawn_in_a_turn(
    stack: &Stack,
    task: &Value,
) -> Result<crate::subagent::ChildIds, crate::call::ResultData> {
    stack.reset("other", TurnStatus::Running).await;
    let mut parent = crate::state::get_turn(&stack.deps.iii, "other", 1000)
        .await
        .unwrap()
        .unwrap();
    parent.options.functions = Some(FunctionPolicy {
        allow: vec!["*".into()],
        ..Default::default()
    });
    let deps = &stack.deps;
    Box::pin(crate::subagent::spawn_from_turn(
        deps, &parent, "call-1", task, false,
    ))
    .await
}

async fn spawn_directly(
    stack: &Stack,
    ctx: iii_sdk::InvocationCtx,
    request: Value,
) -> Result<crate::functions::spawn::SpawnResponse, HarnessError> {
    let ctx = iii_sdk::InvocationCtx {
        function_id: crate::functions::SPAWN_ID.into(),
        ..ctx
    };
    let request = serde_json::from_value(request).unwrap();
    let spawned = crate::functions::spawn::handle(&stack.deps, request);
    iii_sdk::scope(ctx, Box::pin(spawned)).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chain_names_every_chat_above_and_outlives_them() {
    let stack = stack().await;
    start(&stack, browser(), "a").await;
    let below = start(&stack, call_of("a", OWN), "b").await;
    assert_eq!(below, name_only(chat(&["a"])));
    start(&stack, call_of("b", OWN), "c").await;
    let whole = name_only(chat(&["c", "b", "a"]));
    assert_eq!(start(&stack, call_of("c", OWN), "d").await, whole);
    {
        let mut data = stack.data.lock().unwrap();
        for gone in ["a", "b", "c"] {
            data.state.remove(&(SCOPE.into(), gone.into()));
            data.absent.insert(gone.into());
        }
    }
    assert_eq!(told(&stack, &Records::default(), "d").await, whole);
}

/// Prevents: a chat below one a worker started no longer saying so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chain_says_which_worker_started_its_last_chat() {
    let stack = stack().await;
    start(&stack, from("reports", OWN), "a").await;
    let below = json!({ "origin": "chat", "chain": ["a"], "worker": "reports" });
    assert_eq!(start(&stack, call_of("a", OWN), "b").await, below);
    let further = json!({ "origin": "chat", "chain": ["b", "a"], "worker": "reports" });
    assert_eq!(start(&stack, call_of("b", OWN), "c").await, further);
}

/// Prevents: a client that borrows a name losing that mark with the first
/// agent below it, or where the chain is cut.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_only_a_name_speaks_for_shows_all_the_way_down() {
    let stack = stack().await;
    start(&stack, from("cc", OWN), "bridge").await;
    let below = start(&stack, call_of("bridge", OWN), "known").await;
    assert_eq!(below, chat(&["bridge"]));
    let named = start(&stack, in_turn_of("bridge", browser()), "named").await;
    assert_eq!(named, name_only(chat(&["bridge"])));
    let worker = start(&stack, in_turn_of("named", from("reports", OWN)), "by").await;
    assert_eq!(worker, name_only(through(&["named", "bridge"], "reports")));

    let above: Vec<String> = (0..32).map(|n| format!("up-{n}")).collect();
    let deep = json!({ "origin": "chat", "chain": above, "name_only": true });
    put(&stack, "deep", deep);
    let cut = start(&stack, call_of("deep", OWN), "deeper").await;
    assert_eq!(
        (&cut["chain_cut"], &cut["name_only"]),
        (&json!(true), &json!(true))
    );
}

/// Prevents: the mark going when the chat's place below another decides.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_in_a_chat_below_another_keeps_the_mark() {
    let stack = stack().await;
    let below = vec!["node".to_string()];
    stack
        .data
        .lock()
        .unwrap()
        .children
        .insert("other".into(), below);
    send_to(&stack, browser(), "node").await.unwrap();
    assert_eq!(kept(&stack, "node"), name_only(chat(&["other"])));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chain_that_may_go_on_says_so() {
    let stack = stack().await;
    let above: Vec<String> = (0..32).map(|n| format!("up-{n}")).collect();
    let deep = json!({ "origin": "chat", "chain": above, "worker": "reports" });
    put(&stack, "deep", deep);
    let cut = start(&stack, call_of("deep", OWN), "deeper").await;
    let chain = cut["chain"].as_array().unwrap();
    assert_eq!((chain.len(), &cut["chain_cut"]), (32, &json!(true)));
    assert_eq!((&chain[0], &chain[31]), (&json!("deep"), &json!("up-30")));
    assert_eq!(cut["worker"], Value::Null, "of the one that was cut off");

    start(&stack, from("iii-cli:call", "c"), "cli").await;
    let below = json!({ "origin": "chat", "chain": ["cli"], "chain_cut": true });
    assert_eq!(start(&stack, call_of("cli", OWN), "below").await, below);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_worker_that_has_the_workflows_names_a_chat_in_metadata() {
    let stack = stack().await;
    let says = async |ctx: iii_sdk::InvocationCtx, new: &str| {
        stack.data.lock().unwrap().absent.insert(new.into());
        let metadata = json!({
            "parent_session_id": "other",
            "started_by": { "kind": "session", "session_id": "other" },
            "started_in": { "origin": "chat", "chain": ["other"] },
        });
        let extra = json!({ "session_id": new, "session": { "metadata": metadata } });
        send_with(&stack, ctx, extra).await.unwrap();
        kept(&stack, new)
    };
    assert_eq!(says(browser(), "asked").await, name_only(origin("person")));
    let other = from("workflow", OWN);
    assert_eq!(says(other, "named").await, worker("workflow"));
    // The run's own chat, not the one whose turn happened to move the run on.
    let node = in_turn_of("another-node", from("flows", OWN));
    assert_eq!(says(node, "node").await, chat(&["other"]));
}

/// The first message of a chat that is there records it, whatever it holds;
/// a later one asks nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_first_message_records_and_a_later_one_changes_nothing() {
    let stack = stack().await;
    let messages = vec![json!({ "entry_id": "e_1" })];
    stack.reset("ran", TurnStatus::Failed).await;
    {
        let mut data = stack.data.lock().unwrap();
        data.messages.insert("ran".into(), messages);
        data.forked_from.insert("copy".into(), "other".into());
    }
    for there in ["empty", "ran", "copy"] {
        let existing = json!({ "session_id": there,
            "options": { "require_existing_session": true } });
        send_with(&stack, browser(), existing).await.unwrap();
        assert_eq!(kept(&stack, there), name_only(origin("person")), "{there}");
        let before = asked(&stack);
        send_to(&stack, call_of("other", OWN), there).await.unwrap();
        assert_eq!(kept(&stack, there), name_only(origin("person")), "{there}");
        let own = &stack.deps.hooks.started_in;
        assert_eq!(told(&stack, own, there).await, name_only(origin("person")));
        assert_eq!(asked(&stack), before, "{there}");
    }
    let task = json!({ "task": "say hi", "model": "m", "session_id": "tasked" });
    let spawned = spawn_directly(&stack, from("reports", OWN), task).await;
    assert!(spawned.unwrap().reused);
    assert_eq!(kept(&stack, "tasked"), worker("reports"));
}

/// Another first message is recorded while this one asks who sent it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn of_two_first_messages_the_first_record_stays() {
    let stack = stack().await;
    let recorded = |data: &mut Data| {
        let row = json!({ "created_at": NEW, "origin": "person", "chain": [] });
        data.state.insert((SCOPE.into(), "both".into()), row);
    };
    stack.data.lock().unwrap().meanwhile = Some(("engine::workers::info", Box::new(recorded)));
    send_to(&stack, from("reports", OWN), "both").await.unwrap();
    assert!(stack.data.lock().unwrap().meanwhile.is_none());
    assert_eq!(kept(&stack, "both"), origin("person"));
    let own = &stack.deps.hooks.started_in;
    assert_eq!(told(&stack, own, "both").await, origin("person"));
}

/// Prevents: a chat counting as started by what started an older one that had
/// its id, in the store or in memory.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_id_used_again_is_another_chat() {
    let stack = stack().await;
    stack
        .data
        .lock()
        .unwrap()
        .born
        .insert("again".into(), NEW - 1);
    assert_eq!(
        start(&stack, browser(), "again").await,
        name_only(origin("person"))
    );
    // Deleted and made again, and nobody told the harness.
    stack.data.lock().unwrap().born.insert("again".into(), NEW);
    let after_a_restart = Records::default();
    assert_eq!(
        told(&stack, &after_a_restart, "again").await,
        origin("unknown")
    );
    send_to(&stack, call_of("other", OWN), "again")
        .await
        .unwrap();
    assert_eq!(kept(&stack, "again"), chat(&["other"]));
    let own = &stack.deps.hooks.started_in;
    assert_eq!(told(&stack, own, "again").await, chat(&["other"]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_from_before_stays_unrecorded_and_a_newer_one_does_not() {
    let stack = stack().await;
    let since = (SINCE_SCOPE.to_string(), "since".to_string());
    {
        let mut data = stack.data.lock().unwrap();
        data.born.insert("old".into(), 999);
        data.born.insert("new".into(), 1_000);
        data.state.insert(since.clone(), json!(1_000));
        data.down_scope = Some(SINCE_SCOPE);
    }
    let own = &stack.deps.hooks.started_in;
    assert_eq!(told(&stack, own, "old").await, origin("unknown"));
    stack.data.lock().unwrap().down_scope = None;
    assert_eq!(told(&stack, own, "old").await, origin("unrecorded"));
    assert_eq!(told(&stack, own, "new").await, origin("unknown"));

    for chat in ["old", "new"] {
        send_to(&stack, from("reports", OWN), chat).await.unwrap();
    }
    assert_eq!(kept(&stack, "old"), Value::Null);
    assert_eq!(kept(&stack, "new"), worker("reports"));
    assert_eq!(told(&stack, own, "old").await, origin("unrecorded"));
    assert_eq!(told(&stack, own, "new").await, worker("reports"));
    assert_eq!(stack.data.lock().unwrap().state[&since], 1_000);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_record_that_cannot_be_read_is_unknown_until_it_can() {
    let stack = stack().await;
    start(&stack, browser(), "mine").await;
    let records = Records::default();
    stack.data.lock().unwrap().down_scope = Some(SCOPE);
    assert_eq!(told(&stack, &records, "mine").await, origin("unknown"));
    stack.data.lock().unwrap().down_scope = None;
    assert_eq!(
        told(&stack, &records, "mine").await,
        name_only(origin("person"))
    );
    let before = asked(&stack);
    assert_eq!(
        told(&stack, &records, "mine").await,
        name_only(origin("person"))
    );
    assert_eq!(asked(&stack), before, "read once");
    // Nobody says when it was made.
    stack.data.lock().unwrap().made_at = None;
    let undated = told(&stack, &Records::default(), "mine").await;
    assert_eq!(undated, origin("unknown"));
}

/// Prevents: a turn in a chat nobody recorded, and a chat somebody made or
/// tries again being deleted for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_that_cannot_be_recorded_is_refused() {
    let stack = stack().await;
    {
        let mut data = stack.data.lock().unwrap();
        data.absent.insert("ensured".into());
        data.down_scope = Some(SCOPE);
    }
    let task = json!({ "task": "say hi", "model": "m" });
    assert!(send_with(&stack, browser(), json!({})).await.is_err());
    assert!(spawn_in_a_turn(&stack, &task).await.is_err());
    // Only the ones `session::create` made for them go.
    assert_eq!(deleted(&stack), ["created-child", "created-child"]);

    let named = json!({ "task": "say hi", "model": "m", "session_id": "spawned" });
    assert!(spawn_directly(&stack, browser(), named).await.is_err());
    for chat in ["ensured", "there"] {
        assert!(send_to(&stack, browser(), chat).await.is_err(), "{chat}");
    }
    assert_eq!(deleted(&stack).len(), 2);
    for chat in ["created-child", "spawned", "ensured", "there"] {
        assert!(!has_turn(&stack, chat), "{chat}");
    }
    stack.data.lock().unwrap().down_scope = None;
    send_to(&stack, browser(), "ensured").await.unwrap();
    assert_eq!(kept(&stack, "ensured"), name_only(origin("person")));
}

/// Prevents: a machine's message to a chat an agent started making it a
/// person's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_is_there_below_another_is_that_ones() {
    let stack = stack().await;
    {
        let mut data = stack.data.lock().unwrap();
        let below = ["node", "terminal", "named", "copy"].map(String::from);
        data.children.insert("other".into(), below.to_vec());
        data.forked_from.insert("copy".into(), "node".into());
    }
    for (from_worker, there, expected) in [
        ("flows", "node", chat(&["other"])),
        ("cc", "terminal", chat(&["other"])),
        ("reports", "named", worker("reports")),
        // It has the parent of the chat it copies.
        ("cc", "copy", origin("person")),
    ] {
        let sent = send_to(&stack, from(from_worker, OWN), there).await;
        sent.unwrap();
        assert_eq!(kept(&stack, there), expected, "{there}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_beginning_later_than_this_process_moves_to_it() {
    let stack = stack().await;
    let since = (SINCE_SCOPE.to_string(), "since".to_string());
    {
        let mut data = stack.data.lock().unwrap();
        data.state.insert(since.clone(), json!(NEW + 1));
        data.born.insert("old".into(), OLD);
    }
    let own = &stack.deps.hooks.started_in;
    assert_eq!(told(&stack, own, "new").await, origin("unknown"));
    assert_eq!(told(&stack, own, "old").await, origin("unrecorded"));
    let moved = stack.data.lock().unwrap().state[&since].clone();
    assert!((OLD..NEW).contains(&moved.as_i64().unwrap()), "{moved}");
    // A later process leaves it.
    assert_eq!(
        told(&stack, &Records::default(), "new").await,
        origin("unknown")
    );
    assert_eq!(stack.data.lock().unwrap().state[&since], moved);
}

/// The store's clock may be behind the harness's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_this_send_makes_is_recorded_whatever_its_time() {
    let stack = stack().await;
    {
        let mut data = stack.data.lock().unwrap();
        for chat in ["ensured", "spawned", "created-child"] {
            data.born.insert(chat.into(), OLD);
        }
        data.absent.insert("spawned".into());
    }
    let ensured = start(&stack, browser(), "ensured").await;
    assert_eq!(ensured, name_only(origin("person")));
    let task = json!({ "task": "say hi", "model": "m", "session_id": "spawned" });
    let spawned = spawn_directly(&stack, from("reports", OWN), task).await;
    assert!(!spawned.unwrap().reused);
    assert_eq!(kept(&stack, "spawned"), worker("reports"));
    send_with(&stack, browser(), json!({})).await.unwrap();
    assert_eq!(kept(&stack, "created-child"), name_only(origin("person")));
    let read = told(&stack, &Records::default(), "ensured").await;
    assert_eq!(read, name_only(origin("person")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_record_of_a_later_chat_is_not_replaced() {
    let stack = stack().await;
    let key = (SCOPE.to_string(), "again".to_string());
    let later = json!({ "created_at": NEW + 1, "origin": "unknown", "chain": [] });
    let row = (key.clone(), later.clone());
    stack.data.lock().unwrap().state.extend([row]);
    assert!(send_to(&stack, browser(), "again").await.is_err());
    assert_eq!(stack.data.lock().unwrap().state[&key], later);
    assert!(!has_turn(&stack, "again"));
}

/// Its record may be one the store forgot.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_chat_is_unknown_where_the_store_forgets() {
    let stack = stack().await;
    stack.data.lock().unwrap().volatile = true;
    let own = &stack.deps.hooks.started_in;
    assert_eq!(told(&stack, own, "other").await, origin("unknown"));
    send_to(&stack, browser(), "other").await.unwrap();
    assert_eq!(
        told(&stack, own, "other").await,
        name_only(origin("person"))
    );
    assert_eq!(
        start(&stack, browser(), "new").await,
        name_only(origin("person"))
    );
}
