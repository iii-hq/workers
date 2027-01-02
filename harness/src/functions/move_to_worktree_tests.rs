//! On the mock engine of `ext_turn_tests.rs`. That a running turn follows a
//! folder named to it is tested with `turn_loop::adopt_moved_root`.
use super::*;
use crate::functions::ext_turn::tests::Stack;
use crate::spawn_worktree::CREATE_FN;
use crate::types::turn::{TurnRecord, TurnStatus};

const COMMIT: &str = "c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00";

struct Yard {
    stack: Stack,
    turn: TurnRecord,
    /// Holds the projects file.
    _dir: tempfile::TempDir,
}

impl Yard {
    /// A chat whose agent works in `/w/shop`, a project's repository with
    /// nothing uncommitted.
    async fn new() -> Self {
        let stack = Stack::new().await;
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = (*stack.deps.cfg().await).clone();
        cfg.projects_file_path = dir.path().join("projects.json").to_string_lossy().into();
        let path = cfg.projects_file_path.clone();
        crate::configuration::apply_config(&stack.deps.config, cfg).await;
        let new = crate::projects::NewProject {
            name: "shop".into(),
            color: "teal".into(),
            folders: vec!["/w/shop".into()],
            account: None,
            autocompact: None,
            skip_permissions: None,
            worktree: None,
            scripts: None,
        };
        let made = stack.deps.projects.create(&path, new, None).await;
        made.unwrap();
        let mut turn = crate::types::turn::tests::record();
        turn.session_id = "s1".into();
        turn.status = TurnStatus::Running;
        turn.calls.clear();
        let asks = json!({ "state": "dispatched", "function_id": ID });
        let asks = serde_json::from_value(asks).unwrap();
        turn.calls.insert("moves".into(), asks);
        turn.options.metadata = Some(crate::types::turn::fs_scope_metadata("/w/shop"));
        let yard = Self {
            stack,
            turn,
            _dir: dir,
        };
        yard.store().await;
        yard.git("--git-dir", "/w/shop\n/w/shop/.git\n/w/shop/.git\n\n");
        yard.git("status", "");
        yard.git("HEAD^{commit}", &format!("{COMMIT}\n{COMMIT}\n\n"));
        yard.answer(
            CREATE_FN,
            json!({ "path": "/w/shop.fix", "folder": "/w/shop.fix", "branch": "fix",
                "created": true, "note": "It starts from this computer's last commit." }),
        );
        yard
    }

    async fn store(&self) {
        let stored = crate::state::put_turn(&self.stack.deps.iii, &self.turn, 1000);
        stored.await.unwrap();
    }

    fn answer(&self, function: &str, value: Value) {
        let mut data = self.stack.data.lock().unwrap();
        data.answers.insert(function.into(), value);
    }

    /// What the git call with `word` among its arguments says.
    fn git(&self, word: &str, stdout: &str) {
        let said = json!({ "exit_code": 0, "stdout": stdout, "stderr": "" });
        self.answer(&format!("{EXEC_FN} {word}"), said);
    }

    fn made(&self) -> Vec<Value> {
        self.stack.calls(CREATE_FN)
    }

    /// As the agent of the chat `s1`.
    async fn asks(&self, request: Value) -> Result<MoveResponse, HarnessError> {
        let request = serde_json::from_value(request).unwrap();
        handle(&self.stack.deps, request, "s1").await
    }

    /// The reason for a refusal, before which nothing may be made.
    async fn refused(&self, session_id: &str) -> String {
        let request = serde_json::from_value(json!({})).unwrap();
        let answer = handle(&self.stack.deps, request, session_id).await;
        let refused = answer.expect_err("the chat moved");
        assert_eq!(refused.rejected_code().as_deref(), Some("not_moved"));
        assert!(self.made().is_empty(), "{refused}");
        refused.to_string()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_gets_a_worktree_from_its_own_commit() {
    let yard = Yard::new().await;
    let moved = yard.asks(json!({ "branch": "fix" }));
    let moved = moved.await.unwrap();
    assert_eq!(moved.folder, "/w/shop.fix");
    assert_eq!(moved.branch, "fix");
    assert!(!moved.after_this_turn);
    // The turn loop takes the chat along (`folder_of`).
    assert!(yard.stack.calls("session::patch-meta").is_empty());
    assert!(moved.note.unwrap().contains("last commit"));
    assert_eq!((moved.left_behind.len(), moved.left_behind_count), (0, 0));
    let asked = json!({ "path": "/w/shop", "base": COMMIT, "from_remote": false,
        "branch": "fix" });
    assert_eq!(yard.made(), [asked]);
}

// Prevents: a branch called null, or one the IDE worker never got to name.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_branch_the_ide_worker_names_it() {
    let yard = Yard::new().await;
    yard.asks(json!({})).await.unwrap();
    assert!(yard.made()[0].get("branch").is_none());
}

// Prevents: an agent that looks for its changes in a folder that never had
// them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_not_committed_is_named() {
    let yard = Yard::new().await;
    yard.git("status", " M src/a b.rs\0?? new\nline.txt\0");
    let moved = yard.asks(json!({})).await.unwrap();
    assert_eq!(moved.left_behind, ["src/a b.rs", "new\nline.txt"]);

    let many: String = (0..30).map(|n| format!("?? {n}\0")).collect();
    yard.git("status", &many);
    let moved = yard.asks(json!({})).await.unwrap();
    assert_eq!((moved.left_behind.len(), moved.left_behind_count), (20, 30));

    // Nobody knows what stays behind: nothing is made.
    yard.answer(&format!("{EXEC_FN} status"), json!({ "exit_code": 128 }));
    let before = yard.made().len();
    let answer = yard.asks(json!({})).await;
    assert!(
        answer
            .unwrap_err()
            .to_string()
            .contains("git could not say")
    );
    assert_eq!(yard.made().len(), before);
}

// Prevents: a list that ends in half a name, with a count that is too low.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_list_of_changes_that_is_cut_off_moves_nothing() {
    let yard = Yard::new().await;
    let cut = json!({ "exit_code": 0, "stdout": " M a\0 M b", "stdout_truncated": true });
    yard.answer(&format!("{EXEC_FN} status"), cut);
    assert!(yard.refused("s1").await.contains("cut off"));
}

// Prevents: a worktree nobody works in, because the cap on results took the
// folder out of the answer.
#[test]
fn the_folder_is_in_the_answer_however_little_room_there_is() {
    let moved = |names: usize| MoveResponse {
        folder: "/w/shop.fix".into(),
        branch: "fix".into(),
        after_this_turn: false,
        left_behind: (0..names).map(|n| format!("{n:0>80}")).collect(),
        left_behind_count: names,
        note: None,
    };
    for (max, all) in [(1, false), (1024, false), (262_144, true), (0, true)] {
        let result = fitting(moved(20), max);
        let kept = crate::call::cap_result(result.clone(), max);
        let folder = Some("/w/shop.fix".to_string());
        assert_eq!(folder_of(ID, true, &kept), folder, "{max}");
        assert_eq!(kept.details["left_behind_count"], 20);
        let names = kept.details["left_behind"].as_array().unwrap().len();
        assert_eq!(names == 20, all, "{max}: {names}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_stays_where_a_worktree_makes_no_sense() {
    let mut yard = Yard::new().await;
    let worktree = "/w/shop.x\n/w/shop/.git\n/w/shop/.git/worktrees/shop.x\n\n";
    yard.git("--git-dir", worktree);
    assert!(
        yard.refused("s1")
            .await
            .contains("in a git worktree already")
    );

    let none = json!({ "exit_code": 128, "stderr": "fatal: not a git repository" });
    yard.answer(&format!("{EXEC_FN} --git-dir"), none);
    assert!(yard.refused("s1").await.contains("in no git repository"));

    for (folder, why) in [
        (Some("/w/other"), "in no project's folder"),
        (None, "in no folder"),
    ] {
        yard.turn.options.metadata = folder.map(crate::types::turn::fs_scope_metadata);
        yard.store().await;
        assert!(yard.refused("s1").await.contains(why), "{why}");
    }
}

// Prevents: a worktree nobody works in, because the turn cannot follow while a
// person decides about another of its calls.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_that_waits_for_a_yes_keeps_the_chat_where_it_is() {
    let mut yard = Yard::new().await;
    let waits = json!({ "state": "pending", "function_id": "shell::exec", "held_by": "gate" });
    let waits = serde_json::from_value(waits).unwrap();
    yard.turn.calls.insert("other".into(), waits);
    yard.store().await;
    assert!(yard.refused("s1").await.contains("waits for approval"));
}

// Prevents: a call from outside that moves a chat no agent is working in, and
// a sub-agent that leaves the folder its parent gave it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_running_agent_of_a_chat_moves_it() {
    let mut yard = Yard::new().await;
    yard.turn.status = TurnStatus::Completed;
    yard.store().await;
    assert!(yard.refused("s1").await.contains("no turn"));
    yard.turn.status = TurnStatus::Running;
    // The agent runs, but it isn't the one that calls.
    let asks = yard.turn.calls.remove("moves").unwrap();
    yard.store().await;
    assert!(yard.refused("s1").await.contains("its own agent"));
    yard.turn.calls.insert("moves".into(), asks);
    yard.store().await;
    for key in ["parent_session_id", "side_chat_of"] {
        yard.stack.data.lock().unwrap().metadata = json!({ key: "s0" });
        assert!(yard.refused("s1").await.contains("where they were started"));
    }
}

#[test]
fn only_this_functions_own_answer_names_the_folder() {
    let said = |is_error| ResultData {
        content: Vec::new(),
        details: json!({ "folder": "/w/shop.fix" }),
        is_error,
    };
    let folder = Some("/w/shop.fix".to_string());
    assert_eq!(folder_of(ID, true, &said(false)), folder);
    assert_eq!(folder_of(ID, true, &said(true)), None);
    // Another worker's function of that name, and another function.
    assert_eq!(folder_of(ID, false, &said(false)), None);
    assert_eq!(folder_of("shell::exec", true, &said(false)), None);
}

/// A running turn of another harness's chat in `/w/shop`, which can or cannot
/// go on in another folder.
async fn foreign(follows_folder: bool) -> Yard {
    let mut yard = Yard::new().await;
    yard.stack = yard.stack.with_fake_worker().await;
    {
        let mut data = yard.stack.data.lock().unwrap();
        data.harness = json!("acp-fake");
        data.patch_meta = true;
        data.describe.insert(
            "acp-fake".into(),
            json!({ "id": "acp-fake", "name": "Fake", "worker": "fake", "state": "ready",
                "capabilities": { "follows_folder": follows_folder } }),
        );
    }
    yard.stack.data.lock().unwrap().metadata = json!({ "fs_scope": { "root": "/w/shop" } });
    let send = json!({ "session_id": "s1", "message": "hello" });
    let send = serde_json::from_value(send).unwrap();
    crate::functions::send::handle(&yard.stack.deps, send)
        .await
        .unwrap();
    assert_eq!(
        yard.stack.record("s1").await.cwd.as_deref(),
        Some("/w/shop")
    );
    yard
}

// Prevents: Claude Code told that it works in the new folder already, and a chat
// whose next turn starts in the old one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_harnesss_chat_goes_there_with_its_next_message() {
    let yard = foreign(true).await;
    let moved = yard.asks(json!({})).await.unwrap();
    assert!(moved.after_this_turn);
    let named = yard.stack.calls("session::patch-meta").pop().unwrap();
    let scope = json!({ "root": "/w/shop.fix", "moved_from": "/w/shop" });
    assert_eq!(named["set"]["fs_scope"], scope);

    // A message that waits since before the move goes there too, and so does
    // what comes after it.
    let send = |text: &str| {
        let send = json!({ "session_id": "s1", "message": text });
        crate::functions::send::handle(&yard.stack.deps, serde_json::from_value(send).unwrap())
    };
    yard.stack.data.lock().unwrap().metadata = json!({ "fs_scope": { "root": "/w/shop" } });
    assert_eq!(send("it waits").await.unwrap().queued, Some(true));
    yard.stack.data.lock().unwrap().metadata = json!({ "fs_scope": scope });
    let turn = yard.stack.record("s1").await.turn_id;
    let ended = json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" });
    crate::functions::ext_turn::report(&yard.stack.deps, serde_json::from_value(ended).unwrap())
        .await
        .unwrap();
    let next = yard.stack.calls("acp-fake::harness::turn").pop().unwrap();
    assert_eq!(next["cwd"], "/w/shop.fix");
    assert_eq!(next["follow_folder"], true);
}

// Prevents: a chat that shows a folder its agent never works in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_whose_agent_stays_in_its_folder_does_not_move() {
    let yard = foreign(false).await;
    assert!(
        yard.refused("s1")
            .await
            .contains("Fake stays in the folder")
    );
}

// Prevents: a script or an agent that moves another chat by naming it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_chat_is_the_turns_own_whatever_a_call_says() {
    let yard = Yard::new().await;
    // As the engine hands a direct call on.
    let direct = json!({ "branch": "fix", "_caller_worker_id": "w1" });
    let direct = direct_handle(serde_json::from_value(direct).unwrap()).await;
    let why = direct.unwrap_err().to_string();
    assert!(why.contains("only works inside an agent's turn"), "{why}");
    let engine = yard.stack.deps.engine().await;
    let policy = crate::policy::CompiledPolicy::from(None);
    let call = async |arguments: Value| {
        let deps = &yard.stack.deps;
        super::super::observe::invoke(
            deps, &engine, &policy, ID, None, &arguments, "s1", false, None,
        )
        .await
    };
    let forged = call(json!({ "session_id": "s2" })).await;
    assert!(forged.is_error, "{forged:?}");
    assert!(yard.made().is_empty());
    let own = call(json!({ "branch": "fix" })).await;
    assert_eq!(folder_of(ID, true, &own).as_deref(), Some("/w/shop.fix"));
    assert!(yard.stack.calls(ID).is_empty(), "never sent to the engine");
}

// Prevents: a program of the repository's that the harness starts to look for
// changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_look_for_changes_starts_no_file_watcher() {
    let yard = Yard::new().await;
    yard.asks(json!({})).await.unwrap();
    let mut looks = yard.stack.calls(EXEC_FN).into_iter();
    let args = looks.find_map(|call| {
        let args = call["args"].as_array()?.clone();
        args.contains(&json!("status")).then_some(args)
    });
    assert!(args.unwrap().contains(&json!("core.fsmonitor=false")));
}
