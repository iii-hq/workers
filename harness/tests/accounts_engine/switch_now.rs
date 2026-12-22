//! "Switch now" and `set_default { now }` (harness-hub D393–D395), with a
//! stand-in Chat harness `acme` on Claude Code's accounts: it answers its
//! describe, its `accounts::switch-now`, `accounts::stop-holders` and
//! `sessions::list` as provider-claude-code does.

use super::*;

/// What the stand-in Chat harness answers and was asked.
#[derive(Default)]
struct Chat {
    calls: Vec<(String, Value)>,
    /// What `acme::accounts::switch-now` answers: `Ok` or a refusal object.
    switch: Option<Result<Value, Value>>,
    /// The rows tmux lists once a stop is done: work that began after it.
    after_stop: Vec<Value>,
    /// How long `acme::sessions::list` takes.
    list_late: Option<Duration>,
}

/// The background session of each of the stand-in's conversations.
const CONVERSATIONS: [(&str, &str); 2] = [("bg1", "s_1"), ("bg2", "s_2")];

/// The stand-in Chat harness `acme`, and `beta`, one too old for "Switch
/// now" (no `accounts::*`).
async fn chat(stack: &Stack) -> Arc<Mutex<Chat>> {
    let chat = Arc::new(Mutex::new(Chat::default()));
    for harness in ["acme", "beta"] {
        stack.tmux.iii.register_function(
            format!("{harness}::harness::describe"),
            RegisterFunction::new(move |_: Value| {
                Ok::<Value, Error>(json!({ "id": harness, "name": harness, "state": "ready",
                    "capabilities": { "accounts": true } }))
            }),
        );
    }
    let seen = chat.clone();
    stack.tmux.iii.register_function(
        "acme::accounts::switch-now",
        RegisterFunction::new(move |mut payload: Value| {
            payload.as_object_mut().unwrap().remove("_caller_worker_id");
            let mut chat = seen.lock().unwrap();
            chat.calls.push(("switch-now".into(), payload));
            match chat.switch.clone() {
                Some(Err(refusal)) => Err(Error::Handler(refusal.to_string())),
                Some(Ok(answer)) => Ok(answer),
                None => Ok(json!({ "state": "moved", "account": "personal",
                    "stopped": { "answer": true, "sub_agents": 1, "commands": 2 } })),
            }
        }),
    );
    let (seen, world) = (chat.clone(), stack.tmux.world.clone());
    stack.tmux.iii.register_function(
        "acme::accounts::stop-holders",
        RegisterFunction::new(move |mut payload: Value| {
            payload.as_object_mut().unwrap().remove("_caller_worker_id");
            let named: Vec<String> =
                serde_json::from_value(payload["conversations"].clone()).unwrap_or_default();
            let mut chat = seen.lock().unwrap();
            chat.calls.push(("stop-holders".into(), payload));
            // The conversations named stopped what held the switch; what
            // else holds it still does, and work that began after it too.
            let mut world = world.lock().unwrap();
            let rows = world.waiting_sessions.as_array_mut().unwrap();
            rows.retain(|row| {
                !CONVERSATIONS
                    .iter()
                    .any(|(bg, id)| row["id"] == *bg && named.iter().any(|n| n == id))
            });
            rows.append(&mut chat.after_stop);
            world.busy = !rows.is_empty();
            let stopped: Vec<Value> = named
                .iter()
                .map(|id| {
                    json!({ "session_id": id,
                    "stopped": { "answer": true, "sub_agents": 0, "commands": 0 } })
                })
                .collect();
            Ok::<Value, Error>(json!({ "conversations": stopped }))
        }),
    );
    let seen = chat.clone();
    stack.tmux.iii.register_function(
        "acme::sessions::list",
        RegisterFunction::new_async(move |_: Value| {
            let late = {
                let mut chat = seen.lock().unwrap();
                chat.calls.push(("sessions::list".into(), json!({})));
                chat.list_late
            };
            async move {
                if let Some(late) = late {
                    tokio::time::sleep(late).await;
                }
                Ok::<Value, Error>(json!({ "sessions": [
                    { "session_id": "s_1", "cwd": "/w/acme", "background_id": "bg1",
                      "claude_session_id": "0b1c2d3e-0000", "running": true, "turn_id": "t_1",
                      "attach": "claude attach bg1", "sub_agents": 1, "commands": 2 },
                    { "session_id": "s_2", "cwd": "/w/studio", "background_id": "bg2",
                      "claude_session_id": "1c2d3e4f-0000", "running": true,
                      "attach": "claude attach bg2", "sub_agents": 0, "commands": 0 },
                ] }))
            }
        }),
    );
    let deps = &stack.harness;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        harness::discovery::refresh(&deps.iii, &deps.functions, 5_000).await;
        let runs = stack.family().await["runs"].clone();
        if runs == json!(["iii", "acme", "beta", "tmux"]) {
            break;
        }
        assert!(Instant::now() < deadline, "{runs}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    chat
}

fn called(chat: &Arc<Mutex<Chat>>, what: &str) -> Vec<Value> {
    chat.lock()
        .unwrap()
        .calls
        .iter()
        .filter(|(called, _)| called == what)
        .map(|(_, payload)| payload.clone())
        .collect()
}

/// tmux's row of the Chat's conversation `s_1` (`bg1`, Claude Code's
/// `0b1c2d3e-0000`) at work.
fn chats() -> Value {
    json!({ "id": "bg1", "session_id": "0b1c2d3e-0000", "cwd": "/w/acme", "state": "working" })
}

/// tmux's row of Claude Code at work in a terminal.
fn terminal() -> Value {
    json!({ "id": "pid-42", "cwd": "/w/notes", "state": "working" })
}

/// A session of the Chat's and one in a terminal hold the switch.
fn both_wait() -> Value {
    json!([chats(), terminal()])
}

/// [`chats`], as the harness names it.
fn chats_named() -> Value {
    let mut row = chats();
    for (field, value) in [
        ("conversation", json!("s_1")),
        ("answering", json!(true)),
        ("sub_agents", json!(1)),
        ("commands", json!(2)),
    ] {
        row[field] = value;
    }
    row
}

// Prevents: "Switch now" reaching a harness that can't do it, or a
// conversation of another family; an answer of the harness's that names
// no account the person knows; and what the harness said lost on the way.
#[tokio::test(flavor = "multi_thread")]
async fn switch_now_asks_the_chat_harness_that_runs_the_conversation() {
    let Some(stack) = stack().await else { return };
    let chat = chat(&stack).await;
    let now =
        |conversation: &str| json!({ "harness": "claude-code", "conversation": conversation });

    // iii's own conversation takes its account at each turn.
    let answer = stack.ok(facade::SWITCH_NOW_ID, now("s_1")).await;
    assert_eq!(answer["state"], "unchanged");
    assert_eq!(answer["account"], "default");
    assert!(called(&chat, "switch-now").is_empty());

    stack
        .tmux
        .world()
        .harness_of
        .insert("s_1".into(), "acme".into());
    let answer = stack.ok(facade::SWITCH_NOW_ID, now("s_1")).await;
    assert_eq!(
        answer,
        json!({ "state": "moved", "account": "personal",
            "stopped": { "answer": true, "sub_agents": 1, "commands": 2 } })
    );
    assert_eq!(
        called(&chat, "switch-now"),
        [json!({ "session_id": "s_1", "account": { "id": "default", "source": "global" } })]
    );
    // Its refusals, as the contract names them.
    for (refusal, code) in [
        (
            json!({ "code": "unknown_target", "message": "No such account." }),
            "unknown_account",
        ),
        (
            json!({ "code": "busy", "message": "A sign-in is under way.", "retry": true }),
            "busy",
        ),
        (
            json!({ "code": "not_signed_in", "message": "Personal is signed out." }),
            "not_signed_in",
        ),
    ] {
        chat.lock().unwrap().switch = Some(Err(refusal));
        let error = stack.err(facade::SWITCH_NOW_ID, now("s_1")).await;
        assert_eq!(error["code"], code, "{error}");
    }
    assert_eq!(
        stack.err(facade::SWITCH_NOW_ID, now("s_1")).await["code"],
        "not_signed_in"
    );

    // One too old for it.
    stack
        .tmux
        .world()
        .harness_of
        .insert("s_1".into(), "beta".into());
    let error = stack.err(facade::SWITCH_NOW_ID, now("s_1")).await;
    assert_eq!(error["code"], "not_supported", "{error}");
    // No such conversation, none named, another family.
    let error = stack.err(facade::SWITCH_NOW_ID, now("s_gone")).await;
    assert_eq!(error["code"], "unknown_target", "{error}");
    let error = stack.err(facade::SWITCH_NOW_ID, now(" ")).await;
    assert_eq!(error["code"], "invalid_input", "{error}");
    let error = stack
        .err(
            facade::SWITCH_NOW_ID,
            json!({ "harness": "codex", "conversation": "s_1" }),
        )
        .await;
    assert_eq!(error["code"], "not_supported", "{error}");
    stack.finish();
}

// Prevents: D394 stopping anything before tmux says the switch waits, or
// when it refuses; stopping the Chat's work while something else (a
// terminal, a window) holds the switch all the same; and a switch that
// still waits once nothing holds it.
#[tokio::test(flavor = "multi_thread")]
async fn set_default_now_stops_only_when_all_that_holds_it_is_the_chats() {
    let Some(stack) = stack().await else { return };
    let chat = chat(&stack).await;
    let set = |account: &str| json!({ "harness": "claude-code", "account": account, "now": true });

    // A refusal stops nothing.
    let error = stack.err(facade::SET_DEFAULT_ID, set("client")).await;
    assert_eq!(error["code"], "not_signed_in");
    assert!(called(&chat, "stop-holders").is_empty());

    // Only a terminal holds it: nothing to stop, and it still waits.
    {
        let mut world = stack.tmux.world();
        world.busy = true;
        world.waiting_panes = json!([]);
        world.waiting_sessions = json!([terminal()]);
    }
    let waiting = stack.ok(facade::SET_DEFAULT_ID, set("personal")).await;
    assert_eq!(waiting["state"], "waiting");
    assert_eq!(
        waiting["waiting_for_sessions"],
        json!([terminal()]),
        "not the Chat's: as tmux gave it"
    );

    // The Chat's conversation and a terminal: stopping the Chat's would
    // move nothing, so nothing stops, and the answer says what holds it.
    stack.tmux.world().waiting_sessions = both_wait();
    let waiting = stack.ok(facade::SET_DEFAULT_ID, set("personal")).await;
    assert_eq!(waiting["state"], "waiting");
    assert_eq!(
        waiting["waiting_for_sessions"],
        json!([chats_named(), terminal()])
    );
    // The Chat's alone, and a window.
    {
        let mut world = stack.tmux.world();
        world.waiting_sessions = json!([chats()]);
        world.waiting_panes = json!(["%7"]);
    }
    let waiting = stack.ok(facade::SET_DEFAULT_ID, set("personal")).await;
    assert_eq!(waiting["state"], "waiting");
    assert_eq!(waiting["waiting_for"], json!(["%7"]));
    assert!(called(&chat, "stop-holders").is_empty());

    // Only the Chat's: that conversation's work stops, tmux is asked again,
    // and the switch goes through.
    stack.tmux.world().waiting_panes = json!([]);
    let asked = stack.tmux.calls("tmux::accounts::global").len();
    let switched = stack.ok(facade::SET_DEFAULT_ID, set("personal")).await;
    assert_eq!(switched["state"], "switched", "{switched}");
    assert_eq!(switched["default"], "personal");
    assert_eq!(
        called(&chat, "stop-holders"),
        [json!({ "account": "personal", "conversations": ["s_1"] })]
    );
    assert_eq!(stack.tmux.calls("tmux::accounts::global").len(), asked + 2);

    // A switch that doesn't wait stops nothing.
    stack.tmux.world().waiting_sessions = both_wait();
    stack.tmux.world().busy = false;
    let switched = stack.ok(facade::SET_DEFAULT_ID, set("default")).await;
    assert_eq!(switched["state"], "switched");
    assert_eq!(called(&chat, "stop-holders").len(), 1);
    stack.finish();
}

// Prevents: `set_default { now }` stopping a conversation the person was
// not shown: one that went to work after the stop holds the switch, and
// the answer is `waiting` with it at once, not after asking tmux again and
// again.
#[tokio::test(flavor = "multi_thread")]
async fn work_that_began_after_the_stop_is_not_stopped() {
    let Some(stack) = stack().await else { return };
    let chat = chat(&stack).await;
    {
        let mut world = stack.tmux.world();
        world.busy = true;
        world.waiting_panes = json!([]);
        world.waiting_sessions = json!([chats()]);
    }
    let studio = json!({ "id": "bg2", "session_id": "1c2d3e4f-0000", "cwd": "/w/studio",
        "state": "working" });
    chat.lock().unwrap().after_stop = vec![studio.clone()];
    let waiting = stack
        .ok(
            facade::SET_DEFAULT_ID,
            json!({ "harness": "claude-code", "account": "personal", "now": true }),
        )
        .await;
    assert_eq!(
        called(&chat, "stop-holders"),
        [json!({ "account": "personal", "conversations": ["s_1"] })]
    );
    assert_eq!(waiting["state"], "waiting");
    let mut named = studio;
    for (field, value) in [
        ("conversation", json!("s_2")),
        ("answering", json!(false)),
        ("sub_agents", json!(0)),
        ("commands", json!(0)),
    ] {
        named[field] = value;
    }
    assert_eq!(waiting["waiting_for_sessions"], json!([named]));
    assert_eq!(
        stack.tmux.calls("tmux::accounts::global").len(),
        2,
        "asked again once: something new holds it"
    );
    stack.finish();
}

// Prevents: the "Switch now" confirmation (D395) unable to say which of
// the sessions a switch waits for are the Chat's, and what a stop would
// end in each: named in the answer and in the family's `switch.pending`;
// and `list` waiting on a slow Chat harness, or asking it with no switch
// pending.
#[tokio::test(flavor = "multi_thread")]
async fn the_chats_conversations_are_named_among_what_a_switch_waits_for() {
    let Some(stack) = stack().await else { return };
    let chat = chat(&stack).await;
    stack.family().await;
    assert!(
        called(&chat, "sessions::list").is_empty(),
        "no switch is pending"
    );
    {
        let mut world = stack.tmux.world();
        world.busy = true;
        world.waiting_sessions = both_wait();
    }
    let waiting = stack
        .ok(
            facade::SET_DEFAULT_ID,
            json!({ "harness": "claude-code", "account": "personal" }),
        )
        .await;
    assert_eq!(waiting["state"], "waiting");
    let named = json!([chats_named(), terminal()]);
    assert_eq!(waiting["waiting_for_sessions"], named);
    let family = stack.family().await;
    assert_eq!(family["switch"]["pending"]["waiting_for_sessions"], named);
    // A Chat harness that doesn't list in time: the rows as tmux gave them.
    chat.lock().unwrap().list_late = Some(Duration::from_secs(4));
    let asked = Instant::now();
    let family = stack.family().await;
    assert!(
        asked.elapsed() < Duration::from_millis(3_500),
        "{:?}",
        asked.elapsed()
    );
    assert_eq!(
        family["switch"]["pending"]["waiting_for_sessions"],
        both_wait()
    );
    stack.finish();
}
