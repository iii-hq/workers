//! A session held to its folder (`fs_scope.boundary: "workspace"`): what it
//! keeps on every path that seeds a turn or runs a call for it, on a stack
//! whose own boundary is the worker's configured roots (no approval-gate).
use super::*;
use crate::filesystem_scope::BoundaryMode;
use crate::projects::repository::tests::waits_for_a_clone;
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
        ..Default::default()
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

/// A copy a person makes: `session::fork` copies the words of a conversation,
/// and no turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copy_of_a_held_session_is_held_as_well() {
    let stack = stack().await;
    let cfg = stack.deps.cfg().await;
    *stack.deps.config.write().await = Arc::new(WorkerConfig {
        default_filesystem_root: Some("/launched-in".into()),
        ..(*cfg).clone()
    });
    held(&stack, "s", TurnStatus::Completed, reads()).await;
    stack.reset("free", TurnStatus::Completed).await;
    {
        let mut data = stack.data.lock().unwrap();
        for (copy, of) in [
            ("side", "s"),
            ("again", "unwritten"),
            ("unwritten", "s"),
            ("own", "free"),
        ] {
            data.forked_from.insert(copy.into(), of.into());
        }
    }
    // The person picks a model for the copy; a client brings every function.
    let say = async |copy: &str| {
        let mut req = request(copy, "Thanks! Why, in one line?", None, None);
        req.model = Some("m".into());
        req.options.as_mut().unwrap().functions = Some(policy(&["*"], &[]));
        handle(&stack.deps, req).await.unwrap();
        stored(&stack, copy).await
    };
    for copy in ["side", "again"] {
        for _ in 0..2 {
            let turn = say(copy).await;
            assert!(may(&turn, READ) && !may(&turn, "shell::exec"), "{copy}");
            assert_eq!(
                turn.options.metadata.unwrap()["fs_scope"],
                json!({ "root": "/repo", "boundary": "workspace" }),
                "{copy}"
            );
            finish(&stack, copy).await;
        }
    }
    for other in ["own", "new"] {
        let turn = say(other).await;
        assert!(may(&turn, "shell::exec"), "{other}");
        assert!(!turn.options.keeps_to_folder(), "{other}");
    }
}

/// The session is gone, with its turn: `session::delete`.
async fn delete(stack: &Stack, session: &str) {
    crate::state::delete_turn(&stack.deps.iii, session, 1000)
        .await
        .unwrap();
    stack.data.lock().unwrap().patched.remove(session);
}

/// `session::fork`: the metadata goes along, and no turn does.
fn fork(stack: &Stack, copy: &str, of: &str) {
    let mut data = stack.data.lock().unwrap();
    let metadata = data.patched.get(of).cloned().unwrap_or_default();
    data.patched.insert(copy.into(), metadata);
    data.forked_from.insert(copy.into(), of.into());
}

/// The person deletes the investigation and goes on in a copy of it, or in a
/// copy of a copy: what holds them is written in each.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copy_stays_held_when_the_original_is_deleted() {
    let stack = stack().await;
    held(&stack, "copy-0", TurnStatus::Completed, reads()).await;
    say(&stack, "copy-0", None, None).await;
    finish(&stack, "copy-0").await;
    let mut names = vec!["copy-0".to_string()];
    for n in 1..=12 {
        let (copy, of) = (format!("copy-{n}"), names.last().unwrap().clone());
        fork(&stack, &copy, &of);
        names.push(copy);
    }
    for gone in &names[..12] {
        delete(&stack, gone).await;
    }
    let mut req = request("copy-12", "Thanks! Why, in one line?", None, None);
    req.model = Some("m".into());
    req.options.as_mut().unwrap().functions = Some(policy(&["*"], &[]));
    handle(&stack.deps, req).await.unwrap();
    let turn = stored(&stack, "copy-12").await;
    assert!(may(&turn, READ) && !may(&turn, "shell::exec"));
    assert_eq!(
        turn.options.metadata.unwrap()["fs_scope"],
        json!({ "root": "/repo", "boundary": "workspace" })
    );
}

/// The first message of a copy could name the folder it wanted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copy_of_a_held_session_goes_nowhere_else() {
    let stack = stack().await;
    let cfg = stack.deps.cfg().await;
    *stack.deps.config.write().await = Arc::new(WorkerConfig {
        default_filesystem_root: Some("/launched-in".into()),
        ..(*cfg).clone()
    });
    let first = async |copy: &str, root: Option<&str>| {
        let mut req = request(copy, "Look at this too", None, None);
        req.model = Some("m".into());
        req.options.as_mut().unwrap().metadata =
            root.map(|root| json!({ "fs_scope": { "root": root } }));
        handle(&stack.deps, req).await.map_err(|e| e.to_string())
    };
    let bound = Some(json!({ "fs_scope": { "boundary": "workspace" } }));
    for (of, metadata, why) in [
        ("s", None, "stays in /repo"),
        ("nowhere", bound, "has no folder"),
    ] {
        let mut turn = held(&stack, of, TurnStatus::Completed, reads()).await;
        if metadata.is_some() {
            turn.options.metadata = metadata;
            put(&stack, &turn).await;
        }
        // One of a turn's session, and one of a session that says it itself.
        say(&stack, of, None, None).await;
        finish(&stack, of).await;
        let copies = [format!("a copy of {of}"), format!("a late copy of {of}")];
        stack
            .data
            .lock()
            .unwrap()
            .forked_from
            .insert(copies[0].clone(), of.into());
        fork(&stack, &copies[1], of);
        for copy in &copies {
            for root in ["/", "/elsewhere"] {
                let refused = first(copy, Some(root)).await.err();
                let refused = refused.unwrap_or_else(|| panic!("{copy} went to {root}"));
                assert!(refused.contains(why), "{refused}");
                let data = stack.data.lock().unwrap();
                assert!(!data.messages.contains_key(copy.as_str()), "{copy}");
            }
            first(copy, None).await.unwrap();
            let own = stack_scope(&stack, copy).await;
            let stays = stack_scope(&stack, of).await;
            assert_eq!(own, stays, "{copy}");
        }
    }
}

async fn stack_scope(stack: &Stack, session: &str) -> Value {
    stored(stack, session).await.options.metadata.unwrap()["fs_scope"].clone()
}

/// A client shows "only reads" when the session's metadata names the session
/// itself, and a copy brings the name of the one it was made from.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copy_that_only_reads_says_so_of_itself() {
    let stack = stack().await;
    let says = |session: &str| stack.data.lock().unwrap().patched[session]["held_to_reads"].clone();
    held(&stack, "s", TurnStatus::Completed, reads()).await;
    stack.data.lock().unwrap().patched.insert(
        "s".into(),
        serde_json::from_value(json!({ "held_to_reads": "s" })).unwrap(),
    );
    say(&stack, "s", None, None).await;
    assert_eq!(says("s"), "s");
    fork(&stack, "copy", "s");
    assert_eq!(says("copy"), "s");
    let mut req = request("copy", "And the fix?", None, None);
    req.model = Some("m".into());
    handle(&stack.deps, req).await.unwrap();
    assert_eq!(says("copy"), "copy");
}

/// What holds a session is written once, and a session nothing holds is told
/// nothing about it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hold_is_written_when_it_changes() {
    let stack = stack().await;
    let written = || {
        let data = stack.data.lock().unwrap();
        let patches = data.calls.iter().filter(|(id, p)| {
            id == "session::patch-meta" && p["set"].get("held_to_folder").is_some()
        });
        patches.count()
    };
    stack.reset("free", TurnStatus::Completed).await;
    say(&stack, "free", Some(policy(&["*"], &[])), None).await;
    assert_eq!(written(), 0);
    held(&stack, "s", TurnStatus::Completed, reads()).await;
    for (deny, times) in [(None, 1), (None, 1), (Some(SAVE), 2)] {
        let deny: Vec<&str> = deny.into_iter().collect();
        say(&stack, "s", Some(policy(&["*"], &deny)), None).await;
        finish(&stack, "s").await;
        assert_eq!(written(), times, "{deny:?}");
    }
    let hold = stack.data.lock().unwrap().patched["s"]["held_to_folder"].clone();
    assert_eq!(hold["root"], "/repo");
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
        handle_from_invoke(&stack.deps, other, "s", true, None)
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

fn in_folder(session: &str, root: &str) -> SendRequest {
    let mut req = request(session, "Go on", None, None);
    let metadata = json!({ "fs_scope": { "root": root } });
    req.options.as_mut().unwrap().metadata = Some(metadata);
    req
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_into_a_folder_that_is_being_cloned_is_refused_before_it_is_stored() {
    let stack = stack().await;
    let _project = waits_for_a_clone(&stack.deps, "/repo").await;
    for session in ["s1", "s2"] {
        stack.reset(session, TurnStatus::Completed).await;
    }
    let refused = handle(&stack.deps, in_folder("s1", "/repo/src")).await;
    let code = refused.unwrap_err().rejected_code();
    assert_eq!(code.as_deref(), Some("clone_unfinished"));
    assert!(!stack.data.lock().unwrap().messages.contains_key("s1"));
    handle(&stack.deps, in_folder("s2", "/elsewhere"))
        .await
        .unwrap();

    // An observer's notice starts no turn there either. Nobody can send it
    // again, so it is kept for the next one.
    let mut record = stored(&stack, "s1").await;
    record.options.metadata = Some(json!({ "fs_scope": { "root": "/repo" } }));
    put(&stack, &record).await;
    let notice = || AgentMessage::user_text("done");
    let kept = inject(&stack.deps, "s1", notice(), Some("e_1"), None).await;
    let kept = kept.unwrap();
    assert_eq!((kept.turn_id, kept.queued), (record.turn_id.clone(), true));
    assert_eq!(stack.data.lock().unwrap().messages["s1"].len(), 1);
    assert_eq!(stored(&stack, "s1").await.turn_id, record.turn_id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notice_goes_on_in_a_chat_that_works_elsewhere() {
    let stack = stack().await;
    let (_dir, project) = waits_for_a_clone(&stack.deps, "/repo").await;
    stack.reset("s1", TurnStatus::Completed).await;
    let mut record = stored(&stack, "s1").await;
    record.options.metadata = Some(json!({ "fs_scope": { "root": "/work" } }));
    put(&stack, &record).await;
    // It was moved to the project meanwhile.
    stack.data.lock().unwrap().metadata = json!({ "project_id": project });
    let notice = AgentMessage::user_text("done");
    let started = inject(&stack.deps, "s1", notice, Some("e_1"), None).await;
    assert_ne!(started.unwrap().turn_id, record.turn_id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_sub_agent_starts_in_a_folder_that_is_being_cloned() {
    let stack = stack().await;
    let _project = waits_for_a_clone(&stack.deps, "/repo").await;
    stack.reset("parent", TurnStatus::Running).await;
    let mut parent = stored(&stack, "parent").await;
    parent.options.functions = Some(policy(&["*"], &[]));
    parent.options.metadata = Some(json!({ "fs_scope": { "root": "/work" } }));
    put(&stack, &parent).await;
    let arguments =
        json!({ "task": "read it", "model": "m", "options": { "filesystem_root": "/repo" } });
    let deps = &stack.deps;
    let refused =
        crate::subagent::spawn_from_turn(deps, &parent, "call-1", &arguments, false).await;
    let refused = refused.err().unwrap();
    let text = crate::types::ContentBlock::join_text(&refused.content);
    assert!(text.contains("clone_unfinished"), "{text}");
    let data = stack.data.lock().unwrap();
    assert!(!data.calls.iter().any(|(id, _)| id == "session::create"));
}
