//! The daily clean-up, on the mock engine of `ext_turn_tests.rs`.
use super::*;
use crate::chat_folders::EXEC_FN;
use crate::functions::ext_turn::tests::Stack;

const NOW: i64 = 1_000 * HOUR_MS;
const LONG_AGO: i64 = NOW - 100 * HOUR_MS;

fn session(id: &str, folder: &str, more: Value) -> Value {
    let mut metadata = json!({ "fs_scope": { "root": folder } });
    if let (Some(metadata), Value::Object(more)) = (metadata.as_object_mut(), more) {
        metadata.extend(more);
    }
    json!({ "session_id": id, "metadata": metadata })
}

fn sessions(rows: Vec<Value>) -> Vec<SessionSummary> {
    serde_json::from_value(Value::Array(rows)).unwrap()
}

fn turn(session_id: &str, running: bool, folder: Option<&str>) -> LastTurn {
    LastTurn {
        session_id: session_id.into(),
        running,
        folder: folder.map(str::to_string),
    }
}

struct Yard {
    stack: Stack,
    /// Holds the projects file.
    _dir: tempfile::TempDir,
}

impl Yard {
    /// One project in one repository, whose clean-up removes one worktree and
    /// keeps two; one open chat.
    async fn new() -> Self {
        let stack = Stack::new().await;
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = (*stack.deps.cfg().await).clone();
        cfg.projects_file_path = dir.path().join("projects.json").to_string_lossy().into();
        cfg.worktrees.tidy_after_days = Some(14);
        crate::configuration::apply_config(&stack.deps.config, cfg).await;
        let yard = Self { stack, _dir: dir };
        yard.project("shop", &["/w/shop", "/w/shop/api"]).await;
        yard.git("/w/shop\n/w/shop/.git\n/w/shop/.git\n\n");
        yard.answer(
            "session::list",
            json!({ "sessions": [session("open", "/w/shop.chat-1", json!({}))] }),
        );
        yard.answer(REMOVE_FN, json!({ "path": "/w/shop.chat-2" }));
        let kept = |why: &str| json!({ "path": "/w/x", "why": why });
        yard.answer(
            SWEEP_FN,
            json!({ "removed": [{ "path": "/w/shop.chat-2", "branch": "chat-2" }],
                "kept": [kept("it is in use"), kept("it has untracked files")] }),
        );
        yard
    }

    async fn project(&self, name: &str, folders: &[&str]) {
        let new = crate::projects::NewProject {
            name: name.into(),
            color: "teal".into(),
            folders: folders.iter().map(|f| f.to_string()).collect(),
            account: None,
            autocompact: None,
            skip_permissions: None,
            worktree: None,
            scripts: None,
        };
        let path = self.stack.deps.cfg().await.projects_file_path.clone();
        let made = self.stack.deps.projects.create(&path, new, None).await;
        made.unwrap();
    }

    fn answer(&self, function: &str, value: Value) {
        let mut data = self.stack.data.lock().unwrap();
        data.answers.insert(function.into(), value);
    }

    fn git(&self, stdout: &str) {
        self.answer(EXEC_FN, json!({ "exit_code": 0, "stdout": stdout }));
    }

    async fn run(&self, now: i64) -> Report {
        run(&self.stack.deps, 14, now).await
    }

    /// The record of the turn of `open`, as it is stored.
    fn turn_row(&self, row: Value) {
        let key = (crate::state::TURN_SCOPE.to_string(), "open".to_string());
        self.stack.data.lock().unwrap().state.insert(key, row);
    }

    /// A turn of this harness that runs in `folder`.
    async fn running(&self, session_id: &str, folder: &str) {
        let mut turn = crate::types::turn::tests::record();
        turn.session_id = session_id.into();
        turn.status = crate::types::turn::TurnStatus::Running;
        turn.options.metadata = Some(crate::types::turn::fs_scope_metadata(folder));
        crate::state::put_turn(&self.stack.deps.iii, &turn, 1000)
            .await
            .unwrap();
    }

    fn swept(&self) -> Vec<Value> {
        self.stack.calls(SWEEP_FN)
    }
}

// Prevents: a repository swept once for each folder a project has in it, a
// clean-up that runs with every cron run, and one that never runs again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_repository_is_swept_once_a_day() {
    let yard = Yard::new().await;
    yard.running("gone", "/w/shop.chat-9").await;
    let report = yard.run(NOW).await;
    assert_eq!(
        yard.swept(),
        [
            // The project's own folders too: one can be a worktree.
            json!({ "path": "/w/shop", "dry_run": true, "unused_days": 14,
                "in_use": ["/w/shop", "/w/shop.chat-1", "/w/shop.chat-9", "/w/shop/api"] })
        ]
    );
    let removed = yard.stack.calls(REMOVE_FN);
    assert_eq!(removed, [json!({ "path": "/w/shop.chat-2" })]);
    let kept = BTreeMap::from([("in use", 1), ("with untracked files", 1)]);
    let expected = Report {
        repositories: 1,
        removed: 1,
        freed_bytes: 0,
        kept,
        error: None,
    };
    assert_eq!(report, expected);
    // The IDE worker said of none that nobody uses it any more.
    assert!(yard.stack.calls(FREE_FN).is_empty());

    // The next cron run, or a second harness on the same projects.
    assert_eq!(yard.run(NOW + HOUR_MS).await, Report::default());
    assert_eq!(yard.swept().len(), 1);
    yard.run(NOW + 24 * HOUR_MS).await;
    assert_eq!(yard.swept().len(), 2);
}

// Prevents: packages taken from under a chat that came back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_has_to_stay_gives_back_its_packages() {
    let yard = Yard::new().await;
    let archived = json!({ "archived_at": LONG_AGO });
    let sessions = [
        session("back", "/w/shop.chat-3/web", json!({})),
        session("rests", "/w/shop.chat-5", archived),
    ];
    yard.answer("session::list", json!({ "sessions": sessions }));
    let kept = |path: &str, unused: bool| json!({ "path": path, "why": "it has untracked files", "unused": unused });
    let all = [
        kept("/w/shop.chat-3", true),
        kept("/w/shop.chat-4", false),
        kept("/w/shop.chat-5", true),
    ];
    yard.answer(SWEEP_FN, json!({ "removed": [], "kept": all }));
    yard.answer(
        FREE_FN,
        json!({ "path": "/w/shop.chat-5", "folders": ["node_modules"],
        "freed_bytes": 90 << 20 }),
    );
    let report = yard.run(NOW).await;
    assert_eq!((report.freed_bytes, &report.error), (90 << 20, &None));
    assert_eq!(report.kept, BTreeMap::from([("with untracked files", 3)]));
    let asked = json!({ "path": "/w/shop.chat-5", "at_least_bytes": 50 << 20 });
    assert_eq!(yard.stack.calls(FREE_FN), [asked]);

    // It is said when it goes wrong, and the rest of the clean-up counts.
    yard.stack.data.lock().unwrap().answers.remove(FREE_FN);
    let report = yard.run(NOW + 24 * HOUR_MS).await;
    assert!(report.error.is_some());
    assert_eq!((report.repositories, report.freed_bytes), (1, 0));
}

// Prevents: a chat's folder taken away because the list it was missing from
// was short.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_swept_when_the_chats_cannot_be_read() {
    let yard = Yard::new().await;
    yard.answer("session::list", json!({ "sessions": "none" }));
    assert!(yard.run(NOW).await.error.is_some());
    assert!(yard.swept().is_empty());

    // A turn another version wrote, which says where it works.
    let yard = Yard::new().await;
    let mut row = json!({ "session_id": "open", "status": "from-tomorrow",
        "options": { "metadata": { "fs_scope": { "root": "/w/shop.chat-9" } } } });
    yard.turn_row(row.clone());
    assert_eq!(yard.run(NOW).await.error, None);
    let swept = yard.swept();
    let used = swept[0]["in_use"].as_array().unwrap();
    assert!(used.contains(&json!("/w/shop.chat-9")), "{used:?}");
    // And one that does not.
    let yard = Yard::new().await;
    row["options"] = Value::Null;
    yard.turn_row(row);
    let error = yard.run(NOW).await.error.unwrap();
    assert!(error.contains("the turn of open can't be read"), "{error}");
    assert!(yard.swept().is_empty());
}

// Prevents: the folder of a chat that came back, or began to work, while the
// clean-up was under way. Here the sweep has not heard of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worktree_that_is_used_by_now_stays() {
    let yard = Yard::new().await;
    let archived = json!({ "archived_at": LONG_AGO });
    let sessions = [
        session("back", "/w/shop.chat-3/web", json!({})),
        session("works", "/w/shop.chat-4", archived.clone()),
        session("rests", "/w/shop.chat-5", archived),
        // Its turn works elsewhere than its session says.
        session("moved", "/w/shop", json!({})),
    ];
    yard.answer("session::list", json!({ "sessions": sessions }));
    yard.running("works", "/w/shop.chat-4").await;
    yard.running("moved", "/w/shop.chat-6").await;
    let unused = [
        "/w/Shop.chat-3",
        "/w/shop.chat-4",
        "/w/shop.chat-5",
        "/w/shop.chat-6",
    ];
    let unused = unused.map(|path| json!({ "path": path }));
    yard.answer(SWEEP_FN, json!({ "removed": unused, "kept": [] }));

    let report = yard.run(NOW).await;
    assert_eq!(report.error, None);
    assert_eq!(report.removed, 1);
    assert_eq!(report.kept, BTreeMap::from([("in use", 3)]));
    let removed = yard.stack.calls(REMOVE_FN);
    assert_eq!(removed, [json!({ "path": "/w/shop.chat-5" })]);
}

// Prevents: a turn that began after the clean-up had read them all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_began_after_the_first_look_counts() {
    let yard = Yard::new().await;
    let deps = &yard.stack.deps;
    let list = |updated_at: i64| {
        let away = || json!({ "archived_at": LONG_AGO });
        let mut moved = session("moved", "/w/shop", json!({}));
        let mut used = session("used-again", "/w/shop.chat-4", away());
        moved["updated_at"] = json!(updated_at);
        used["updated_at"] = json!(updated_at);
        let back = session("back", "/w/shop.chat-3", away());
        let foreign = session("foreign", "/w/shop.chat-5", away());
        json!({ "sessions": [moved, used, back, foreign] })
    };
    yard.answer("session::list", list(1));
    let mut turns = LocalTurns::read(deps).await.unwrap();
    yard.running("moved", "/w/shop.chat-6").await;
    yard.running("back", "/w/shop.chat-3").await;
    let row = json!({ "session_id": "foreign", "status": "running", "cwd": "/w/shop.chat-5" });
    {
        let mut data = yard.stack.data.lock().unwrap();
        data.state
            .insert((ext_turn::SCOPE.into(), "foreign".into()), row);
    }

    // A message came: its turn is read again, wherever its session says it is.
    yard.answer("session::list", list(2));
    let used = in_use(deps, &mut turns, NOW, None).await.unwrap().folders;
    assert!(used.contains("/w/shop.chat-6"), "{used:?}");
    // One came here too, and its turn is not stored yet.
    assert!(used.contains("/w/shop.chat-4"), "{used:?}");
    // Another harness runs this one.
    assert!(used.contains("/w/shop.chat-5"), "{used:?}");
    // The chats in a worktree are asked in any case, right before it goes.
    let worktree = Some("/w/shop.chat-3");
    let used = in_use(deps, &mut turns, NOW, worktree)
        .await
        .unwrap()
        .folders;
    assert!(used.contains("/w/shop.chat-3"), "{used:?}");
}

// Prevents: a worktree that goes while a message is on its way into it. The
// message is there, its turn is not stored, and its session names another folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_goes_while_a_message_waits_for_its_turn() {
    let yard = Yard::new().await;
    let list = |updated_at: i64| {
        let mut asked = session("open", "/w/shop.chat-1", json!({}));
        asked["updated_at"] = json!(updated_at);
        json!({ "sessions": [asked] })
    };
    yard.answer("session::list", list(AgentMessage::now_ms()));
    let report = yard.run(NOW).await;
    assert_eq!((report.removed, report.error), (0, None));
    assert_eq!(report.kept.get("in use"), Some(&2));
    assert!(yard.stack.calls(REMOVE_FN).is_empty());
    // One look to begin with, one before the sweep, and the last one, which is
    // taken again.
    let looks = yard.stack.calls("session::list").len();
    assert_eq!(looks, 2 + 1 + WAITS);

    // Its turn is stored by now, and says where it works.
    yard.running("open", "/w/shop.chat-1").await;
    assert_eq!(yard.run(NOW + EVERY_MS).await.removed, 1);
}

// Prevents: a worktree that goes while a message moves a running turn into it.
// The stored turn and its session both still name the old folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worktree_that_a_running_turn_is_sent_to_stays() {
    use crate::functions::send;
    use crate::types::turn::{self, TurnStatus};

    let yard = Yard::new().await;
    let deps = &yard.stack.deps;
    let mut asked = session("open", "/w/shop", json!({}));
    asked["updated_at"] = json!(AgentMessage::now_ms());
    yard.answer("session::list", json!({ "sessions": [asked] }));
    let mut active = turn::tests::record();
    active.session_id = "open".into();
    active.status = TurnStatus::AwaitingFunctions;
    active.options.metadata = Some(turn::fs_scope_metadata("/w/shop"));
    crate::state::put_turn(&deps.iii, &active, 1000)
        .await
        .unwrap();

    let step = deps.locks.guard("open").await;
    let sending = tokio::spawn({
        let deps = deps.clone();
        let mut options = active.options.clone();
        options.metadata = Some(turn::fs_scope_metadata("/w/shop.chat-2"));
        async move {
            let cfg = deps.cfg().await;
            let text = send::MessageInput::Text("go on there".into());
            let message = send::normalize_message(text).unwrap();
            let delivery = send::Delivery {
                channel: send::DeliveryChannel::Direct,
                continuation_entry_id: None,
                message: &message,
                entry_id: None,
                origin: None,
                sender: None,
                lineage: &Default::default(),
                caller_holds_session_lock: false,
                skills_explicit: false,
                written_at: None,
                keyed: false,
                inherits_prompt: false,
                budget_ledger: None,
                voice: None,
            };
            send::deliver(&deps, &cfg, "open", options, delivery).await
        }
    });
    let waits = async {
        while deps.arriving.look().folders().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let waits = tokio::time::timeout(Duration::from_secs(5), waits).await;
    waits.expect("the message is on its way");
    let report = yard.run(NOW).await;
    assert_eq!((report.removed, report.error), (0, None));
    assert_eq!(report.kept.get("in use"), Some(&2));
    assert!(yard.stack.calls(REMOVE_FN).is_empty());

    // The turn has it by now, and names the worktree itself.
    drop(step);
    let (outcome, _) = sending.await.unwrap().unwrap();
    assert!(outcome.merged);
    assert!(deps.arriving.look().folders().is_empty());
    let mut turns = LocalTurns::read(deps).await.unwrap();
    let used = in_use(deps, &mut turns, NOW, None).await.unwrap();
    assert!(used.folders.contains("/w/shop.chat-2"));
    assert!(!used.unknown);
}

// Prevents: a message missed because it came and was taken in during one look.
#[test]
fn a_look_sees_what_came_and_went_meanwhile() {
    let arriving = Arriving::default();
    let folders = |look: &Look| look.folders().into_iter().collect::<Vec<_>>();
    drop(arriving.enter("/w/before"));
    let there = arriving.enter("/w/there");
    let look = arriving.look();
    drop(there);
    drop(arriving.enter("/w/brief"));
    assert_eq!(folders(&look), ["/w/brief", "/w/there"]);
    drop(look);
    assert!(folders(&arriving.look()).is_empty());
}

// Prevents: a worktree that goes while a message for it waits behind a turn of
// another harness, which works elsewhere.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worktree_that_a_queued_message_names_stays() {
    let yard = Yard::new().await;
    let turn = json!({ "session_id": "open", "status": "running", "cwd": "/w/shop" });
    let row = json!({ "session_id": "open", "turn_opts": { "cwd": "/w/shop.chat-2" } });
    let keep = |scope: &str, key: &str, value: Value| {
        let mut data = yard.stack.data.lock().unwrap();
        data.state.insert((scope.into(), key.into()), value);
    };
    keep(ext_turn::SCOPE, "open", turn);
    keep(crate::state::QUEUE_SCOPE, "open:q_1", row);
    let report = yard.run(NOW).await;
    assert_eq!((report.removed, report.error), (0, None));
    assert!(yard.stack.calls(REMOVE_FN).is_empty());
}

// Prevents: a project's folder removed because it became one after the
// clean-up had read the projects.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worktree_that_became_a_projects_folder_stays() {
    let yard = Yard::new().await;
    let deps = &yard.stack.deps;
    let projects = deps.cfg().await.projects_file_path.clone();
    let mut turns = LocalTurns::read(deps).await.unwrap();
    let mut used = async |worktree: &str| {
        used_by_now(deps, &projects, &mut turns, NOW, worktree)
            .await
            .unwrap()
    };
    assert_eq!(used("/w/shop.chat-2").await, Used::No);
    yard.project("late", &["/w/shop.chat-2/web"]).await;
    assert_eq!(used("/w/shop.chat-2").await, Used::Yes);
    assert_eq!(used("/w/shop.chat-3").await, Used::No);
}

#[test]
fn a_worktree_with_something_to_lose_is_no_failure() {
    let answer = |code: &str| Error::Remote {
        code: code.into(),
        message: "/w/x stays: it has ignored files that are nowhere else, such as .env".into(),
        stacktrace: None,
    };
    let why = would_lose(&answer("S224")).map(label);
    assert_eq!(why, Some("with ignored files of their own"));
    assert_eq!(would_lose(&answer("S216")), None);
}

#[test]
fn a_folder_is_inside_its_own_worktree_only() {
    assert!(is_inside("/w/Shop.chat-1", "/w/shop.chat-1"));
    assert!(is_inside("/w/shop.chat-1/web", "/w/shop.chat-1"));
    assert!(!is_inside("/w/shop.chat-10", "/w/shop.chat-1"));
    assert!(!is_inside("/w", "/w/shop.chat-1"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_sweep_is_reported_and_not_tried_again_today() {
    let yard = Yard::new().await;
    yard.stack.data.lock().unwrap().answers.remove(SWEEP_FN);
    let report = yard.run(NOW).await;
    assert!(report.error.is_some());
    assert_eq!((report.repositories, report.removed), (0, 0));
    assert_eq!(yard.run(NOW + HOUR_MS).await, Report::default());
}

// Prevents: a day on which nothing was cleaned up and no line says why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_git_does_not_answer_for_is_reported() {
    let slow = json!({ "exit_code": null, "stdout": "", "stderr": "", "timed_out": true });
    let owned = "fatal: detected dubious ownership in repository at '/w/shop'\nTo add an exception";
    let owned = json!({ "exit_code": 128, "stdout": "", "stderr": owned });
    let cases = [
        (None, ""),
        (Some(slow), "/w/shop: it took too long"),
        (Some(owned), "dubious ownership"),
    ];
    for (answer, why) in cases {
        let yard = Yard::new().await;
        yard.stack.data.lock().unwrap().answers.remove(EXEC_FN);
        if let Some(answer) = answer {
            yard.answer(EXEC_FN, answer);
        }
        let report = yard.run(NOW).await;
        let error = report.error.unwrap();
        assert!(error.contains(why), "{error}");
        assert_eq!(report.repositories, 0);
        assert!(yard.swept().is_empty());
    }
    // In no repository: nothing to say.
    let yard = Yard::new().await;
    let none = "fatal: not a git repository (or any of the parent directories): .git";
    let none = json!({ "exit_code": 128, "stdout": "", "stderr": none });
    yard.answer(EXEC_FN, none);
    assert_eq!(yard.run(NOW).await, Report::default());
    let answer = |code: &str| Error::Remote {
        code: code.into(),
        message: "cwd not found: /w/shop".into(),
        stacktrace: None,
    };
    assert!(is_gone(&answer("S211")));
    assert!(!is_gone(&answer("S210")) && !is_gone(&answer("S215")));
}

/// Off, the cron run asks nobody anything.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_happens_until_the_person_turns_it_on() {
    let yard = Yard::new().await;
    let mut cfg = (*yard.stack.deps.cfg().await).clone();
    cfg.worktrees.tidy_after_days = None;
    crate::configuration::apply_config(&yard.stack.deps.config, cfg).await;
    assert!(!start(&yard.stack.deps).await);
    // Turned off while a clean-up was on its way: it ends.
    assert_eq!(yard.run(NOW).await, Report::default());
    assert!(yard.swept().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_turns_of_other_harnesses_name_their_folders() {
    let yard = Yard::new().await;
    for (id, status) in [("a", "running"), ("b", "completed"), ("c", "from-tomorrow")] {
        let row = json!({ "session_id": id, "status": status, "cwd": format!("/w/{id}") });
        let mut data = yard.stack.data.lock().unwrap();
        data.state.insert((ext_turn::SCOPE.into(), id.into()), row);
    }
    let turns = foreign_turns(&yard.stack.deps, 1000).await.unwrap();
    let expected = [
        turn("a", true, Some("/w/a")),
        turn("b", false, Some("/w/b")),
        turn("c", true, Some("/w/c")),
    ];
    assert_eq!(turns, expected);
}

// Prevents: the folder of a chat or a sub-agent missing among the ones in use,
// and archived chats that keep theirs for ever.
#[test]
fn archived_chats_let_their_folders_go() {
    let sessions = sessions(vec![
        session("open", "/open", json!({})),
        session(
            "open-sub",
            "/open-sub",
            json!({ "parent_session_id": "open",
            "worktree": { "branch": "agent-1", "folder": "/open-sub-first" } }),
        ),
        session("old", "/old", json!({ "archived_at": LONG_AGO })),
        session("old-sub", "/old-sub", json!({ "parent_session_id": "old" })),
        session(
            "old-side",
            "/old-side",
            json!({ "side_chat_of": "old-sub" }),
        ),
        session("old-runs", "/old-runs", json!({ "archived_at": LONG_AGO })),
        session(
            "just-now",
            "/just-now",
            json!({ "archived_at": NOW - HOUR_MS }),
        ),
        // Two that name each other: neither is archived.
        session(
            "loop-a",
            "/loop-a",
            json!({ "parent_session_id": "loop-b" }),
        ),
        session(
            "loop-b",
            "/loop-b",
            json!({ "parent_session_id": "loop-a" }),
        ),
    ]);
    let turns = [
        turn("open", false, Some("/open-moved")),
        turn("old", false, Some("/old-moved")),
        turn("old-runs", true, None),
        turn("deleted", true, Some("/deleted")),
    ];
    let turns: Vec<&LastTurn> = turns.iter().collect();
    let folders = folders_in_use(&sessions, &turns, NOW);
    let expected = [
        "/deleted",
        "/just-now",
        "/loop-a",
        "/loop-b",
        "/old-runs",
        "/open",
        "/open-moved",
        "/open-sub",
        "/open-sub-first",
    ];
    assert_eq!(folders.into_iter().collect::<Vec<_>>(), expected);
}

#[test]
fn the_reasons_name_no_path_and_no_file() {
    for (why, counted) in [
        ("it was used in the last 14 days", "used lately"),
        (
            "it has uncommitted changes and has untracked files",
            "with uncommitted changes",
        ),
        (
            "it has 2 commits that are neither on a remote nor on the default branch",
            "with commits of their own",
        ),
        (
            "it has another worktree inside it, /w/shop.x/y",
            "for another reason",
        ),
    ] {
        assert_eq!(label(why), counted);
    }
}
