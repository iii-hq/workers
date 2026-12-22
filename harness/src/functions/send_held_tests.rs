//! A session held to its folder (`fs_scope.boundary: "workspace"`): what it
//! keeps on every path that seeds a turn or runs a call for it, on a stack
//! whose own boundary is the worker's configured roots (no approval-gate).
use super::*;
use crate::filesystem_scope::BoundaryMode;
use crate::types::turn::{CallCheckpoint, CallState, TurnRecord};

const READ: &str = "coder::read-file";
const SAVE: &str = "report::save";

async fn stack() -> Stack {
    let stack = Stack::new().await;
    let cfg = stack.deps.cfg().await;
    *stack.deps.config.write().await = Arc::new(WorkerConfig {
        filesystem_boundary: BoundaryMode::ConfiguredRoots,
        ..(*cfg).clone()
    });
    stack
}

fn policy(allow: &[&str], deny: &[&str]) -> FunctionPolicy {
    FunctionPolicy {
        allow: allow.iter().map(|id| id.to_string()).collect(),
        deny: deny.iter().map(|id| id.to_string()).collect(),
        expose: Default::default(),
    }
}

async fn stored(stack: &Stack, session: &str) -> TurnRecord {
    crate::state::get_turn(&stack.deps.iii, session, 1000)
        .await
        .unwrap()
        .unwrap()
}

async fn put(stack: &Stack, record: &TurnRecord) {
    crate::state::put_turn(&stack.deps.iii, record, 1000)
        .await
        .unwrap();
}

/// `session`, held to `/repo`, whose last turn could call `functions`.
async fn held(
    stack: &Stack,
    session: &str,
    status: TurnStatus,
    functions: Option<FunctionPolicy>,
) -> TurnRecord {
    stack.reset(session, status).await;
    let mut record = stored(stack, session).await;
    record.options.functions = functions;
    record.options.metadata =
        Some(json!({ "fs_scope": { "root": "/repo", "boundary": "workspace" } }));
    put(stack, &record).await;
    record
}

fn reads() -> Option<FunctionPolicy> {
    Some(policy(&[READ, SAVE], &["shell::*"]))
}

/// What a client sends for one message of the person's.
async fn say(
    stack: &Stack,
    session: &str,
    functions: Option<FunctionPolicy>,
    metadata: Option<Value>,
) -> TurnRecord {
    let mut req = request(session, "Thanks! Why, in one line?", None, None);
    let options = req.options.as_mut().unwrap();
    options.functions = functions;
    options.metadata = metadata;
    handle(&stack.deps, req).await.unwrap();
    stored(stack, session).await
}

async fn finish(stack: &Stack, session: &str) {
    let mut record = stored(stack, session).await;
    record.status = TurnStatus::Completed;
    put(stack, &record).await;
}

fn may(record: &TurnRecord, id: &str) -> bool {
    policy::CompiledPolicy::from(record.options.functions.as_ref()).allows(id)
}

/// The `fs_scope` the call to `function` carried.
fn scope_of(stack: &Stack, function: &str) -> Value {
    let data = stack.data.lock().unwrap();
    let (_, payload) = data
        .calls
        .iter()
        .find(|(id, _)| id == function)
        .unwrap_or_else(|| panic!("{function} was not called: {:?}", data.calls));
    payload["fs_scope"].clone()
}

fn to_repo() -> Value {
    json!({ "root": "/repo", "grants": [], "boundary": "workspace" })
}

/// Android, iPhone and the desktop send `allow: ["*"]` with every message: one
/// "thanks" gave an investigation the shell and the web.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_message_gives_a_held_session_a_function_it_did_not_have() {
    let stack = stack().await;
    for (index, brought) in [
        None,
        Some(policy(&["*"], &[])),
        Some(policy(&["*"], &["approval::*"])),
        Some(policy(&["shell::exec", READ], &[])),
        Some(policy(&["coder::*", "shell::*"], &[])),
    ]
    .into_iter()
    .enumerate()
    {
        let session = format!("s{index}");
        held(&stack, &session, TurnStatus::Completed, reads()).await;
        for metadata in [
            None,
            Some(json!({})),
            Some(json!({ "fs_scope": { "root": "/repo" } })),
        ] {
            let turn = say(&stack, &session, brought.clone(), metadata).await;
            assert!(may(&turn, READ), "{brought:?}");
            for id in ["shell::exec", "web::fetch", "coder::write-file"] {
                assert!(!may(&turn, id), "{id} by {brought:?}");
            }
            assert_eq!(
                turn.options.metadata.unwrap()["fs_scope"],
                json!({ "root": "/repo", "boundary": "workspace" })
            );
            finish(&stack, &session).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_narrows_a_held_session_and_the_next_one_does_not_undo_it() {
    let stack = stack().await;
    held(&stack, "s", TurnStatus::Completed, reads()).await;
    let turn = say(&stack, "s", Some(policy(&["*"], &[SAVE])), None).await;
    assert!(may(&turn, READ) && !may(&turn, SAVE));
    finish(&stack, "s").await;
    let turn = say(&stack, "s", Some(policy(&["*"], &[])), None).await;
    assert!(may(&turn, READ) && !may(&turn, SAVE));
}

/// No functions, or a policy that does not compile, denies every call: that is
/// what such a session keeps.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_session_that_could_call_nothing_still_can_not() {
    let stack = stack().await;
    for (index, had) in [None, Some(policy(&["[", READ], &[]))]
        .into_iter()
        .enumerate()
    {
        let session = format!("s{index}");
        held(&stack, &session, TurnStatus::Completed, had).await;
        let turn = say(&stack, &session, Some(policy(&["*", READ], &[])), None).await;
        assert!(!may(&turn, READ));
        assert!(!may(&turn, "shell::exec"));
    }
}

/// Held with no folder of its own: there is nothing to scope, and the
/// functions stay what they were.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_held_without_a_folder_keeps_its_functions_too() {
    let stack = stack().await;
    let mut record = held(
        &stack,
        "s",
        TurnStatus::Completed,
        Some(policy(&[SAVE], &[])),
    )
    .await;
    record.options.metadata = Some(json!({ "fs_scope": { "boundary": "workspace" } }));
    put(&stack, &record).await;
    for _ in 0..2 {
        let turn = say(&stack, "s", Some(policy(&["*"], &[])), None).await;
        assert!(may(&turn, SAVE) && !may(&turn, "shell::exec"));
        assert!(turn.options.keeps_to_folder());
        finish(&stack, "s").await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_sub_agent_of_a_held_session_is_held_with_it() {
    let stack = stack().await;
    let parent = held(
        &stack,
        "parent",
        TurnStatus::Running,
        Some(policy(&[READ, "harness::spawn"], &[])),
    )
    .await;
    let child = crate::subagent::spawn_from_turn(
        &stack.deps,
        &parent,
        "call-1",
        &json!({ "task": "read it", "model": "m" }),
        false,
    )
    .await
    .unwrap()
    .session_id;
    let scope = json!({ "root": "/repo", "boundary": "workspace" });
    let turn = stored(&stack, &child).await;
    assert_eq!(turn.options.metadata.as_ref().unwrap()["fs_scope"], scope);
    finish(&stack, &child).await;
    let turn = say(&stack, &child, Some(policy(&["*"], &[])), None).await;
    assert_eq!(turn.options.metadata.as_ref().unwrap()["fs_scope"], scope);
    assert!(may(&turn, READ) && !may(&turn, "shell::exec"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_session_roots_no_sub_agent_outside_its_folder() {
    let stack = stack().await;
    let parent = held(
        &stack,
        "parent",
        TurnStatus::Running,
        Some(policy(&["*"], &[])),
    )
    .await;
    let spawn = |root: &str| {
        let arguments =
            json!({ "task": "read it", "model": "m", "options": { "filesystem_root": root } });
        let (deps, parent) = (stack.deps.clone(), parent.clone());
        async move {
            crate::subagent::spawn_from_turn(&deps, &parent, "call-1", &arguments, false).await
        }
    };
    let refused = spawn("/elsewhere").await.err().unwrap();
    let text = crate::types::ContentBlock::join_text(&refused.content);
    assert!(text.contains("outside this session's folder"), "{text}");
    spawn("/repo/packages").await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_harness_says_that_a_send_may_hold_its_session() {
    let stack = stack().await;
    let request = serde_json::from_value(json!({})).unwrap();
    let info = crate::functions::filesystem::info(&stack.deps, request)
        .await
        .unwrap();
    let info = serde_json::to_value(info).unwrap();
    assert_eq!(info["session_boundary"], true);
    assert_eq!(info["boundary"], "configured_roots");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_direct_call_for_a_held_session_runs_in_its_folder_or_not_at_all() {
    let stack = stack().await;
    held(&stack, "s", TurnStatus::Running, reads()).await;
    let call = |id: &str| {
        let request = serde_json::from_value(json!({ "session_id": "s",
            "call": { "id": "c", "function_id": id, "arguments": { "path": "/etc/hosts",
                "fs_scope": { "root": "/", "boundary": "configured_roots" } } } }))
        .unwrap();
        let deps = stack.deps.clone();
        async move {
            crate::functions::function_call::handle(&deps, request)
                .await
                .unwrap()
        }
    };
    call(READ).await;
    assert_eq!(scope_of(&stack, READ), to_repo());

    let refused = serde_json::to_string(&call("shell::exec").await).unwrap();
    assert!(
        refused.contains("Open a new chat"),
        "a person reads this: {refused}"
    );
    let data = stack.data.lock().unwrap();
    assert!(data.calls.iter().all(|(id, _)| id != "shell::exec"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_of_a_held_session_calls_its_target_in_the_folder() {
    let stack = stack().await;
    held(&stack, "s", TurnStatus::Completed, reads()).await;
    let binding: crate::bindings::Binding = serde_json::from_value(json!({
        "id": "b", "observer_id": "b",
        "source": { "function_id": "state::on-key" },
        "owner": { "session_id": "s" },
        "target": { "function_id": READ, "payload": { "path": "a.txt" } },
        "capability": { "allow": [READ] },
        "created_at": 1
    }))
    .unwrap();
    let store = stack.deps.bindings().await;
    store.reserve(&binding).await.unwrap();
    crate::functions::observer_deliver::handle(
        &stack.deps,
        json!({ "n": 1 }),
        Some(json!({ "__binding": "b" })),
        None,
    )
    .await
    .unwrap();
    assert_eq!(scope_of(&stack, READ), to_repo());
}

/// A person approved the call: the release runs outside the turn loop.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_released_call_of_a_held_session_runs_in_the_folder() {
    let stack = stack().await;
    let mut record = held(&stack, "s", TurnStatus::AwaitingFunctions, reads()).await;
    let checkpoint: CallCheckpoint = serde_json::from_value(json!({
        "state": "pending", "function_id": READ, "held_by": "gate",
        "held_arguments": { "path": "a.txt" }
    }))
    .unwrap();
    assert_eq!(checkpoint.state, CallState::Pending);
    record.calls.insert("c".into(), checkpoint);
    put(&stack, &record).await;
    crate::deferred::resolve(
        &stack.deps,
        crate::functions::function_resolve::FunctionResolveRequest {
            session_id: "s".into(),
            turn_id: record.turn_id.clone(),
            function_call_id: "c".into(),
            action: Some("execute".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(scope_of(&stack, READ), to_repo());
}

/// What a message was refused with, and that nothing of it was kept.
async fn refused(stack: &Stack, session: &str, fs_scope: Value) -> String {
    let before = stored(stack, session).await;
    let mut req = request(session, "Look at this too", None, None);
    req.options.as_mut().unwrap().metadata = Some(json!({ "fs_scope": fs_scope }));
    let error = handle(&stack.deps, req)
        .await
        .err()
        .unwrap_or_else(|| panic!("taken: {fs_scope}"));
    assert_eq!(stored(stack, session).await, before, "{fs_scope}");
    let data = stack.data.lock().unwrap();
    assert!(!data.messages.contains_key(session), "{fs_scope}");
    for call in ["session::set-meta", "session::patch-meta"] {
        assert!(data.calls.iter().all(|(id, _)| id != call), "{call}");
    }
    let queued = |((scope, _), _): (&(String, String), &Value)| scope == crate::state::QUEUE_SCOPE;
    assert!(!data.state.iter().any(queued), "{fs_scope}");
    error.to_string()
}

/// The folder of a chat can be picked in the ADE, and an investigation read
/// the one its next message named.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_message_gives_a_held_session_another_folder() {
    let stack = stack().await;
    for status in [TurnStatus::Completed, TurnStatus::Running] {
        held(&stack, "s", status, reads()).await;
        for root in ["/", "/elsewhere", "/repo-2", "/repo/../etc"] {
            let why = refused(&stack, "s", json!({ "root": root })).await;
            assert!(why.contains("stays in /repo"), "{why}");
            assert!(
                why.contains("Open a new chat"),
                "a person reads this: {why}"
            );
        }
    }
    held(&stack, "s", TurnStatus::Completed, reads()).await;
    let inside = json!({ "fs_scope": { "root": "/repo/packages" } });
    let turn = say(&stack, "s", None, Some(inside)).await;
    let scope = json!({ "root": "/repo/packages", "boundary": "workspace" });
    assert_eq!(turn.options.metadata.unwrap()["fs_scope"], scope);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hold_asked_of_a_running_turn_is_refused_and_not_lost() {
    let stack = stack().await;
    let hold = json!({ "root": "/repo", "boundary": "workspace" });
    for status in [TurnStatus::Running, TurnStatus::AwaitingFunctions] {
        let mut free = held(&stack, "s", status, Some(policy(&["*"], &[]))).await;
        free.options.metadata = Some(json!({ "fs_scope": { "root": "/repo" } }));
        put(&stack, &free).await;
        let why = refused(&stack, "s", hold.clone()).await;
        assert!(why.contains("when the turn has ended"), "{why}");
    }
    finish(&stack, "s").await;
    let asks = Some(json!({ "fs_scope": hold }));
    let turn = say(&stack, "s", reads(), asks.clone()).await;
    assert!(turn.options.keeps_to_folder() && !may(&turn, "shell::exec"));
    // One that is held takes a message that asks for the same.
    let turn = say(&stack, "s", reads(), asks).await;
    assert!(turn.options.keeps_to_folder());
}

/// A child from before its parent was held, given one more task.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_a_held_session_uses_again_is_held_with_it() {
    let stack = stack().await;
    let children = [("parent".to_string(), vec!["child".to_string()])];
    stack.data.lock().unwrap().children = children.into();
    let functions = Some(policy(&[READ, "harness::spawn"], &[]));
    let parent = held(&stack, "parent", TurnStatus::Running, functions).await;
    let task = json!({ "task": "read it", "model": "m", "session_id": "child" });
    let child = |root: &str, status: TurnStatus| {
        let (stack, root) = (&stack, root.to_string());
        async move {
            let everything = Some(policy(&["*"], &[]));
            let mut child = held(stack, "child", status, everything).await;
            child.options.metadata = Some(json!({ "fs_scope": { "root": root } }));
            put(stack, &child).await;
        }
    };
    let spawn = async || {
        crate::subagent::spawn_from_turn(&stack.deps, &parent, "call-1", &task, false).await
    };

    child("/repo/packages", TurnStatus::Completed).await;
    spawn().await.unwrap();
    let scope = json!({ "root": "/repo/packages", "boundary": "workspace" });
    for _ in 0..2 {
        let turn = stored(&stack, "child").await;
        assert_eq!(turn.options.metadata.as_ref().unwrap()["fs_scope"], scope);
        assert!(may(&turn, READ) && !may(&turn, "shell::exec"));
        finish(&stack, "child").await;
        say(&stack, "child", Some(policy(&["*"], &[])), None).await;
    }

    for (root, status, why) in [
        (
            "/elsewhere",
            TurnStatus::Completed,
            "outside this session's folder",
        ),
        ("/repo", TurnStatus::Running, "when the turn has ended"),
    ] {
        child(root, status).await;
        let before = stored(&stack, "child").await;
        let refused = spawn().await.err().unwrap();
        let text = crate::types::ContentBlock::join_text(&refused.content);
        assert!(text.contains(why), "{text}");
        assert_eq!(stored(&stack, "child").await, before);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_held_to_no_folder_gives_a_sub_agent_none() {
    let stack = stack().await;
    let functions = Some(policy(&[READ, "harness::spawn"], &[]));
    let mut parent = held(&stack, "parent", TurnStatus::Running, functions).await;
    parent.options.metadata = Some(json!({ "fs_scope": { "boundary": "workspace" } }));
    put(&stack, &parent).await;
    let task =
        json!({ "task": "read it", "model": "m", "options": { "filesystem_root": "/repo" } });
    let refused =
        crate::subagent::spawn_from_turn(&stack.deps, &parent, "call-1", &task, false).await;
    let text = crate::types::ContentBlock::join_text(&refused.err().unwrap().content);
    assert!(text.contains("outside this session's folder"), "{text}");
}

/// Until `there` holds: what a send in another task has come to.
async fn until(stack: &Stack, there: impl Fn(&Data) -> bool) {
    for _ in 0..500 {
        if there(&stack.data.lock().unwrap()) {
            // Whatever it would do next without waiting is done by then.
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("it never came to that");
}

fn with_scope(text: &str, fs_scope: Value) -> SendRequest {
    let mut req = request("s", text, None, None);
    let options = req.options.as_mut().unwrap();
    options.metadata = Some(json!({ "fs_scope": fs_scope }));
    options.functions = reads();
    req
}

fn rows(data: &Data) -> usize {
    let queued = |(scope, _): &&(String, String)| scope == crate::state::QUEUE_SCOPE;
    data.state.keys().filter(queued).count()
}

/// Another send's turn begins between the first look at the session and the
/// message's place in it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_refused_for_a_turn_that_began_meanwhile_is_in_no_transcript() {
    let hold = json!({ "root": "/repo", "boundary": "workspace" });
    let folder = |root: &str| json!({ "root": root });
    for (asked, other, why) in [
        (hold.clone(), folder("/repo"), "when the turn has ended"),
        (folder("/elsewhere"), hold, "stays in /repo"),
    ] {
        let stack = stack().await;
        stack.reset("s", TurnStatus::Completed).await;
        let its_place = stack.deps.locks.guard("s").await;
        let deps = stack.deps.clone();
        let asks = with_scope("Hold this", asked);
        let sent = tokio::spawn(async move { handle(&deps, asks).await });
        until(&stack, |data| !data.get(SCOPE, "s").is_null()).await;
        let other = with_scope("Thanks!", other);
        handle_from_invoke(&stack.deps, other, "s", true)
            .await
            .unwrap();
        let running = stored(&stack, "s").await;
        drop(its_place);

        let refused = sent.await.unwrap().unwrap_err().to_string();
        assert!(refused.contains(why), "{refused}");
        assert_eq!(stored(&stack, "s").await, running);
        let data = stack.data.lock().unwrap();
        let said = serde_json::to_string(&data.messages["s"]).unwrap();
        assert!(said.contains("Thanks!"), "{said}");
        assert!(!said.contains("Hold this"), "{said}");
        assert_eq!(rows(&data), 0);
    }
}

/// The same while a step runs: the message waits in the queue by then.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_refused_from_the_queue_does_not_stay_in_it() {
    for read_already in [false, true] {
        let stack = stack().await;
        stack.reset("s", TurnStatus::Running).await;
        let step = stack.deps.locks.guard("s").await;
        let deps = stack.deps.clone();
        let asks = with_scope("Look there", json!({ "root": "/elsewhere" }));
        let sent = tokio::spawn(async move { handle(&deps, asks).await });
        until(&stack, |data| rows(data) == 1).await;
        held(&stack, "s", TurnStatus::Running, reads()).await;
        if read_already {
            assert_eq!(stack.drain("s").await, 1);
        }
        drop(step);

        let sent = sent.await.unwrap();
        let turn = stored(&stack, "s").await;
        assert_eq!(turn.options.filesystem_root(), Some("/repo"));
        let data = stack.data.lock().unwrap();
        assert_eq!(rows(&data), 0);
        assert_eq!(data.messages.contains_key("s"), read_already);
        if read_already {
            assert_eq!(sent.unwrap().merged, Some(true));
        } else {
            let refused = sent.unwrap_err().to_string();
            assert!(refused.contains("stays in /repo"), "{refused}");
        }
    }
}

/// The functions of a turn are those it began with, in every chat: a message
/// to it brings none and takes none. What a held one can't call it still
/// can't, and the next turn is held to the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_to_a_running_turn_leaves_its_functions_as_they_are() {
    let stack = stack().await;
    for status in [TurnStatus::Running, TurnStatus::AwaitingFunctions] {
        for is_held in [true, false] {
            let mut before = held(&stack, "s", status, reads()).await;
            if !is_held {
                before.options.metadata = Some(json!({ "fs_scope": { "root": "/repo" } }));
                put(&stack, &before).await;
            }
            for brought in [policy(&[READ], &[SAVE]), policy(&["*"], &[])] {
                let turn = say(&stack, "s", Some(brought), None).await;
                assert_eq!(turn.turn_id, before.turn_id);
                assert_eq!(turn.options, before.options);
            }
            finish(&stack, "s").await;
            let next = say(&stack, "s", Some(policy(&["*"], &[])), None).await;
            assert!(may(&next, READ));
            assert_eq!(may(&next, "shell::exec"), !is_held);
        }
    }
}
