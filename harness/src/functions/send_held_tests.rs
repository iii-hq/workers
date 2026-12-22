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
