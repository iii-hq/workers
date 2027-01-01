//! An iii sub-agent in a git worktree of its own (`crate::spawn_worktree`), on
//! the mock of `send_delivery_tests.rs`.
use super::*;
use crate::chat_folders::{EXEC_FN, REMOVE_FN};
use crate::spawn_worktree::CREATE_FN;
use crate::types::turn::TurnRecord;

/// Beside the parent's folder `/repo`, as `shell::worktree::create` puts it.
const FOLDER: &str = "/repo.agent-1";
const COMMIT: &str = "c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00";

/// A parent held to `/repo`, in a git repository.
async fn held_parent() -> (Stack, TurnRecord) {
    let stack = Stack::new().await;
    stack.data.lock().unwrap().answers = BTreeMap::from([
        (EXEC_FN, git("", COMMIT)),
        (
            CREATE_FN,
            json!({ "path": FOLDER, "folder": FOLDER, "branch": "agent-1", "created": true }),
        ),
    ]);
    let mut parent = turn("parent", TurnStatus::Running, "/repo");
    parent.options.metadata =
        Some(json!({ "fs_scope": { "root": "/repo", "boundary": "workspace" } }));
    put(&stack, &parent).await;
    (stack, parent)
}

/// What git says in the parent's folder, which is `below` the top. `tree`: the
/// commit's id for that folder.
fn git(below: &str, tree: &str) -> Value {
    json!({ "exit_code": 0, "stdout": format!("{COMMIT}\n{tree}\n{below}\n") })
}

fn turn(session: &str, status: TurnStatus, root: &str) -> TurnRecord {
    let mut record = crate::types::turn::tests::record();
    record.session_id = session.into();
    record.turn_id = format!("t_{session}");
    record.status = status;
    record.options.metadata = Some(crate::types::turn::fs_scope_metadata(root));
    record
}

async fn put(stack: &Stack, record: &TurnRecord) {
    crate::state::put_turn(&stack.deps.iii, record, 1000)
        .await
        .unwrap();
}

/// The `fs_scope` the session's stored turn runs under.
async fn scope(stack: &Stack, session: &str) -> Value {
    let turn = crate::state::get_turn(&stack.deps.iii, session, 1000).await;
    turn.unwrap().unwrap().options.metadata.unwrap()["fs_scope"].clone()
}

fn answer(stack: &Stack, function: &'static str, value: Value) {
    let mut data = stack.data.lock().unwrap();
    data.answers.insert(function, value);
}

fn calls(stack: &Stack, function: &str) -> Vec<Value> {
    let data = stack.data.lock().unwrap();
    let of = data.calls.iter().filter(|(id, _)| id == function);
    of.map(|(_, payload)| payload.clone()).collect()
}

async fn spawn(
    stack: &Stack,
    parent: &TurnRecord,
    session: Option<&str>,
) -> crate::subagent::ChildIds {
    let args = json!({ "task": "fix it", "model": "m", "session_id": session,
        "options": { "isolation": "worktree" } });
    let spawned =
        crate::subagent::spawn_from_turn(&stack.deps, parent, "call-1", &args, false).await;
    match spawned {
        Ok(child) => child,
        Err(refused) => panic!("the spawn was refused: {refused:?}"),
    }
}

// Prevents: a held parent whose sub-agent gets more than the one folder made
// for it, or is refused that folder because it lies outside the parent's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_parents_child_is_held_to_its_worktree_and_nothing_else() {
    let (stack, parent) = held_parent().await;
    crate::filesystem_grants::grant(&stack.deps.iii, "parent", "/granted".into(), 1000)
        .await
        .unwrap();
    let child = spawn(&stack, &parent, None).await;

    let held = json!({ "root": FOLDER, "boundary": "workspace" });
    assert_eq!(scope(&stack, &child.session_id).await, held);
    let grants = crate::filesystem_grants::roots(&stack.deps.iii, &child.session_id, 1000).await;
    assert!(grants.unwrap().is_empty());
    let made = calls(&stack, CREATE_FN);
    assert_eq!(made.len(), 1);
    assert_eq!(made[0]["path"], "/repo");
    assert_eq!(made[0]["base"], COMMIT);
    let metadata = calls(&stack, "session::create")[0]["metadata"].clone();
    assert_eq!(metadata["fs_scope"]["root"], FOLDER);
    assert_eq!(metadata["worktree"]["branch"], "agent-1");
    assert_eq!(child.worktree.unwrap().branch, "agent-1");
}

// Prevents: a sub-agent that sees the whole repository because the folder its
// parent is held to is not in the commit, so the worktree's top stands in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_parent_gets_no_child_that_sees_more_than_itself() {
    let (stack, parent) = held_parent().await;
    let args = json!({ "task": "fix it", "model": "m",
        "options": { "isolation": "worktree" } });
    let refused = async || {
        let spawned =
            crate::subagent::spawn_from_turn(&stack.deps, &parent, "call-1", &args, false);
        let Err(refused) = spawned.await else {
            panic!("the child would see all of the repository");
        };
        let text = refused.details["message"].as_str().unwrap();
        assert!(text.contains("\"code\":\"no_worktree\""), "{text}");
        assert!(text.contains("you are held to /repo"), "{text}");
        assert!(calls(&stack, "session::create").is_empty());
    };
    // Git says a name back that it does not know. Nothing is made then.
    answer(&stack, EXEC_FN, git("notes/", "HEAD:./"));
    refused().await;
    assert!(calls(&stack, CREATE_FN).is_empty());
    // Known, but in the worktree it leads elsewhere.
    answer(&stack, EXEC_FN, git("notes/", COMMIT));
    refused().await;
    assert_eq!(calls(&stack, REMOVE_FN)[0]["path"], FOLDER);

    // The child is held to that folder of the worktree.
    let made = json!({ "path": FOLDER, "folder": format!("{FOLDER}/notes"),
        "branch": "agent-1", "created": true });
    answer(&stack, CREATE_FN, made);
    let child = spawn(&stack, &parent, None).await;
    let held = json!({ "root": format!("{FOLDER}/notes"), "boundary": "workspace" });
    assert_eq!(scope(&stack, &child.session_id).await, held);
}

// Prevents: a worktree refused, or a child in its top, because the name of the
// parent's folder has a line break, which git prints as it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_whose_name_has_a_line_break_gets_a_worktree() {
    let (stack, parent) = held_parent().await;
    answer(&stack, EXEC_FN, git("two\nlines/", COMMIT));
    let made = json!({ "path": FOLDER, "folder": format!("{FOLDER}/two\nlines"),
        "branch": "agent-1", "created": true });
    answer(&stack, CREATE_FN, made);
    let child = spawn(&stack, &parent, None).await;
    let held = json!({ "root": format!("{FOLDER}/two\nlines"), "boundary": "workspace" });
    assert_eq!(scope(&stack, &child.session_id).await, held);
}

// Prevents: a second task refused because the child's own worktree lies
// outside the parent's folder, or run in the parent's folder: after a first
// spawn that failed before the child had a turn, and after a task that sent the
// child there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_re_tasked_child_keeps_its_worktree() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().to_str().unwrap();
    for ran_in in [Some(folder), Some("/repo"), None] {
        let (stack, parent) = held_parent().await;
        let own = json!({ "parent_session_id": "parent",
            "worktree": { "branch": "agent-1", "folder": folder } });
        let ensured = json!({ "created": false,
            "meta": { "session_id": "child", "metadata": own } });
        answer(&stack, "session::ensure", ensured);
        if let Some(ran_in) = ran_in {
            put(&stack, &turn("child", TurnStatus::Completed, ran_in)).await;
        }
        let child = spawn(&stack, &parent, Some("child")).await;
        assert!(child.reused);
        assert_eq!(child.worktree.unwrap().folder, folder);
        let held = json!({ "root": folder, "boundary": "workspace" });
        assert_eq!(scope(&stack, "child").await, held, "{ran_in:?}");
        assert!(calls(&stack, CREATE_FN).is_empty());
        let moved = |call: &Value| call["metadata"]["fs_scope"]["root"] == "/repo";
        let named = calls(&stack, "session::set-meta");
        assert!(!named.iter().any(moved));
        // The chat shows the folder it works in, whatever its session said.
        let own = |call: &Value| call["metadata"]["fs_scope"]["root"] == folder;
        assert!(named.iter().any(own), "{ran_in:?}: {named:?}");
    }
}

// Prevents: a second task refused because the child went further into its
// worktree and is held to that folder now.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_re_tasked_child_stays_where_it_went_inside_its_worktree() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().to_str().unwrap();
    let inside = format!("{folder}/src");
    std::fs::create_dir(&inside).unwrap();
    let (stack, parent) = held_parent().await;
    let own = json!({ "parent_session_id": "parent",
        "worktree": { "branch": "agent-1", "folder": folder } });
    let ensured = json!({ "created": false,
        "meta": { "session_id": "child", "metadata": own } });
    answer(&stack, "session::ensure", ensured);
    let held = json!({ "root": inside, "boundary": "workspace" });
    let mut before = turn("child", TurnStatus::Completed, &inside);
    before.options.metadata = Some(json!({ "fs_scope": held }));
    put(&stack, &before).await;
    let child = spawn(&stack, &parent, Some("child")).await;
    assert!(child.reused);
    assert_eq!(scope(&stack, "child").await, held);
    read_back_child_metadata(&stack);
    let session = stack.deps.session().await;
    let saved = session.metadata_of("child").await.unwrap().unwrap();
    assert_eq!(saved["fs_scope"]["root"], inside);
}

// The delivery fake records whole metadata writes. Give its next read the
// last one for the child, just as session-manager would.
fn read_back_child_metadata(stack: &Stack) {
    let written = calls(stack, "session::set-meta")
        .into_iter()
        .rev()
        .find(|call| call["session_id"] == "child")
        .unwrap();
    let metadata = written["metadata"].as_object().unwrap().clone();
    let mut data = stack.data.lock().unwrap();
    data.patched.insert("child".into(), metadata);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retry_of_a_second_task_stays_in_the_worktree_the_child_made() {
    let stack = Stack::new().await;
    let parent = turn("parent", TurnStatus::Running, "/repo");
    put(&stack, &parent).await;
    stack.data.lock().unwrap().children = BTreeMap::from([("parent".into(), vec!["child".into()])]);

    // The first task ran `git worktree add` itself, without spawn isolation.
    let mut first = turn("child", TurnStatus::Running, "/repo");
    let mut answer = crate::functions::observe::ok_result(&json!({}));
    let from = turn_loop::adopt_moved_root(&mut first, &mut answer, Some(FOLDER.into())).unwrap();
    first.status = TurnStatus::Completed;
    put(&stack, &first).await;
    let session = stack.deps.session().await;
    turn_loop::mirror_moved_root(&session, &first, &from).await;
    read_back_child_metadata(&stack);

    let task = json!({ "task": "check it", "model": "m", "session_id": "child" });
    let child = crate::subagent::spawn_from_turn(&stack.deps, &parent, "call-2", &task, false)
        .await
        .unwrap();
    assert!(child.reused && child.worktree.is_none());
    let mut second = crate::state::get_turn(&stack.deps.iii, "child", 1000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second.turn_id, child.turn_id);
    assert_eq!(second.options.filesystem_root(), Some(FOLDER));
    second.status = TurnStatus::Failed;
    put(&stack, &second).await;
    read_back_child_metadata(&stack);

    let retry = crate::accounts::RetryRequest {
        session_id: "child".into(),
        report_to_parent: None,
    };
    let again = crate::accounts::retry(&stack.deps, retry).await.unwrap();
    assert_ne!(again.turn_id, second.turn_id);
    let mut retried = crate::state::get_turn(&stack.deps.iii, "child", 1000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retried.turn_id, again.turn_id);
    assert_eq!(retried.options.filesystem_root(), Some(FOLDER));
    let saved = session.metadata_of("child").await.unwrap().unwrap();
    assert_eq!(saved["fs_scope"]["moved_from"], "/repo");

    retried.status = TurnStatus::Completed;
    put(&stack, &retried).await;
    handle(&stack.deps, request("child", "Continue", None, None))
        .await
        .unwrap();
    assert_eq!(scope(&stack, "child").await["root"], FOLDER);
}

// Prevents: a direct call that makes a worktree of a folder nobody named.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worktree_needs_the_turn_it_starts_from() {
    let (stack, _) = held_parent().await;
    let request = json!({ "task": "fix it", "model": "m", "parent_session_id": "parent",
        "options": { "isolation": "worktree" } });
    let request = serde_json::from_value(request).unwrap();
    let refused = crate::subagent::spawn_child(&stack.deps, &request, None).await;
    let code = refused.err().unwrap().rejected_code();
    assert_eq!(code.as_deref(), Some("isolation_outside_turn"));
    assert!(calls(&stack, CREATE_FN).is_empty());
}
