//! A sub-agent another harness runs, in a git worktree of its own
//! (`spawn_worktree`), on the mock of `delegation_tests.rs`.
use super::*;
use crate::chat_folders::EXEC_FN;
use crate::spawn_worktree::CREATE_FN;

/// Beside the parent's folder `/work`, as `shell::worktree::create` puts it.
const FOLDER: &str = "/work.agent-1/app";
const COMMIT: &str = "c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00";

fn isolated(extra: Value) -> Value {
    let mut args = task(extra);
    args["options"] = json!({ "isolation": "worktree" });
    args
}

async fn git_stack() -> Stack {
    let stack = stack().await;
    let head = json!({ "exit_code": 0, "stdout": format!("{COMMIT}\n{COMMIT}\napp/\n") });
    let made = json!({ "path": "/work.agent-1", "folder": FOLDER, "branch": "agent-1",
        "created": true, "base": COMMIT, "commit": COMMIT, "note": "A hook failed." });
    answer(&stack, EXEC_FN, head);
    answer(&stack, CREATE_FN, made);
    stack
}

fn answer(stack: &Stack, function: &str, value: Value) {
    let mut data = stack.data.lock().unwrap();
    data.answers.insert(function.into(), value);
}

// Prevents: a sub-agent that was to work apart writing into its parent's
// folder, one that starts from another commit than the parent's, and a parent
// that never learns which branch to merge.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_works_in_the_worktree_made_from_its_parents_commit() {
    let stack = git_stack().await;
    let child = started(spawn(&stack, isolated(json!({}))).await);

    let head = &stack.calls(EXEC_FN)[0];
    assert_eq!(head["cwd"], "/work");
    // The folder last: its name can have line breaks.
    let asked = ["rev-parse", "HEAD^{commit}", "HEAD:./", "--show-prefix"];
    assert_eq!(head["args"], json!(asked));
    let made = stack.calls(CREATE_FN);
    assert_eq!(made.len(), 1);
    assert_eq!(made[0]["path"], "/work");
    assert_eq!(made[0]["base"], COMMIT);
    assert_eq!(made[0]["from_remote"], false);
    assert!(made[0]["branch"].as_str().unwrap().starts_with("agent-"));

    assert_eq!(stack.calls("cc::harness::turn")[0]["cwd"], FOLDER);
    let metadata = stack.calls("session::create")[0]["metadata"].clone();
    assert_eq!(metadata["fs_scope"], json!({ "root": FOLDER }));
    let named = json!({ "branch": "agent-1", "folder": FOLDER });
    assert_eq!(metadata["worktree"], named);

    let answer = crate::subagent::spawned_result(&child);
    assert_eq!(answer.details["worktree"]["branch"], "agent-1");
    assert_eq!(answer.details["worktree"]["folder"], FOLDER);
    let text = crate::types::ContentBlock::join_text(&answer.content);
    assert!(text.contains(FOLDER) && text.contains("agent-1"), "{text}");
    assert!(text.contains("uncommitted changes are not in it"), "{text}");
    assert!(text.contains("A hook failed."), "{text}");

    let ending = crate::child_report::Ending::of(&crate::types::turn::tests::record());
    let report = crate::child_report::text(&binding(&stack).await, "s-new", &ending);
    assert!(
        report.contains(&format!("git worktree {FOLDER}, on branch agent-1")),
        "{report}"
    );
}

// Prevents: a sub-agent that quietly runs in its parent's folder because no
// worktree could be made.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_without_its_worktree_does_not_start() {
    let stack = git_stack().await;
    stack.data.lock().unwrap().answers.remove(CREATE_FN);
    let message = refusal(spawn(&stack, isolated(json!({}))).await);
    assert!(
        message.contains("No git worktree could be made"),
        "{message}"
    );

    // Not one the harness just made: somebody else's folder.
    let old = json!({ "path": "/elsewhere", "folder": "/elsewhere", "branch": "agent-1",
        "created": false });
    answer(&stack, CREATE_FN, old);
    let message = refusal(spawn(&stack, isolated(json!({}))).await);
    assert!(message.contains("made no new one"), "{message}");

    let made = stack.calls(CREATE_FN).len();
    answer(&stack, EXEC_FN, json!({ "exit_code": 128, "stdout": "" }));
    let message = refusal(spawn(&stack, isolated(json!({}))).await);
    assert!(
        message.contains("/work is not in a git repository"),
        "{message}"
    );
    assert_eq!(stack.calls(CREATE_FN).len(), made);
    nothing_started(&stack);
    assert!(report_binding(&stack).await.is_none());
}

// Prevents: an agent that reaches another folder by asking for a worktree and
// naming a path with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_spawn_with_a_worktree_names_no_folder() {
    let stack = git_stack().await;
    let mut args = isolated(json!({}));
    args["options"]["filesystem_root"] = json!("/work/app");
    assert_eq!(code_of(spawn(&stack, args).await), "isolation_names_folder");
    // The folder of a worktree is let in only when the harness makes it.
    let args = task(json!({ "options": { "filesystem_root": FOLDER } }));
    assert_eq!(code_of(spawn(&stack, args).await), "outside_caller_root");
    assert!(stack.calls(CREATE_FN).is_empty());
    nothing_started(&stack);
}

// Prevents: a worktree left behind by a spawn that is refused for its
// arguments anyway.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_spawn_makes_no_worktree() {
    let stack = git_stack().await;
    let args = isolated(json!({ "model": "no-such-model" }));
    assert_eq!(code_of(spawn(&stack, args).await), "unknown_model");
    assert!(stack.calls(CREATE_FN).is_empty());
}

// Prevents: a second task that finds its sub-agent back in the parent's
// folder, or in another new worktree, away from what it wrote, and one that is
// started in a worktree somebody removed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_re_tasked_child_stays_in_its_worktree() {
    let stack = git_stack().await;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().canonicalize().unwrap().join("app");
    std::fs::create_dir(&folder).unwrap();
    let folder = folder.to_str().unwrap();
    let made = json!({ "path": dir.path(), "folder": folder, "branch": "agent-1",
        "created": true, "base": COMMIT, "commit": COMMIT });
    answer(&stack, CREATE_FN, made);
    let first = started(spawn(&stack, isolated(json!({}))).await);
    end(&stack, &first, ReportStatus::Completed, None).await;
    let again = started(respawn(&stack, "p").await);
    assert!(again.reused);
    assert_eq!(again.worktree.as_ref().unwrap().folder, folder);
    end(&stack, &again, ReportStatus::Completed, None).await;

    // Asking for the worktree again is asking for the one it has.
    let mut next = parent("/work");
    next.turn_id = "t_p3".into();
    let args = isolated(json!({ "session_id": "s-new" }));
    let third = crate::subagent::spawn_from_turn(&stack.deps, &next, "call-3", &args, true).await;
    let third = started(third);
    let turns = stack.calls("cc::harness::turn");
    assert_eq!(turns.len(), 3);
    assert!(turns.iter().all(|turn| turn["cwd"] == folder), "{turns:?}");
    assert_eq!(stack.calls(CREATE_FN).len(), 1);
    end(&stack, &third, ReportStatus::Completed, None).await;

    std::fs::remove_dir(folder).unwrap();
    let mut last = parent("/work");
    last.turn_id = "t_p4".into();
    let gone = crate::subagent::spawn_from_turn(&stack.deps, &last, "call-4", &args, true).await;
    assert_eq!(code_of(gone), "no_worktree");
    assert_eq!(stack.calls("cc::harness::turn").len(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_that_shares_its_parents_folder_gets_no_worktree_later() {
    let stack = git_stack().await;
    let first = started(spawn(&stack, task(json!({}))).await);
    assert!(first.worktree.is_none());
    end(&stack, &first, ReportStatus::Completed, None).await;
    let mut next = parent("/work");
    next.turn_id = "t_p2".into();
    let args = isolated(json!({ "session_id": "s-new" }));
    let message =
        refusal(crate::subagent::spawn_from_turn(&stack.deps, &next, "call-2", &args, true).await);
    assert!(
        message.contains("keeps the folder it started in"),
        "{message}"
    );
    assert!(stack.calls(CREATE_FN).is_empty());
    assert_eq!(stack.calls("cc::harness::turn").len(), 1);
}

// Prevents: a stop that waits for a checkout of minutes, or a sub-agent that
// starts after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_while_the_worktree_is_made_starts_nothing() {
    let stack = git_stack().await;
    let stop = (CREATE_FN.into(), stack.deps.cancels.clone(), "t_p".into());
    stack.data.lock().unwrap().stop_during = Some(stop);
    let stopped = spawn(&stack, isolated(json!({}))).await;
    assert_eq!(code_of(stopped), "parent_stopping");
    nothing_started(&stack);
}
