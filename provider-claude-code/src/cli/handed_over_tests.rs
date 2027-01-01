use std::path::Path;

use super::*;
use crate::cli::chat_mode::{
    ChatMode,
    tests::{picked, transcript},
};
use crate::cli::hooks::Abort;
use crate::cli::sess::{Launch, Sess, Turn};
use crate::cli::skip::tests::{UUID, eventually, failed, fake_worker, file, lines, turn, work};
use crate::cli::worker::tests_support::{calls, record_calls, reply, worker};

/// The gate says that the chat is on `mode`; null: it is not there.
fn on(w: &Worker, mode: Value) {
    reply(w, MODE_FN, move |payload| {
        assert_eq!(payload["session_id"], "c1");
        match mode.is_null() {
            true => json!({ "__error": "function_not_found: Function approval::get-settings" }),
            false => json!({ "settings": { "mode": mode } }),
        }
    });
}

/// A worker with the conversation `c1` in Claude Code's session `u1`.
fn conversation(root: &Path, follows: Option<Follows>) -> Arc<Worker> {
    let w = worker(root);
    record_calls(&w);
    w.mark_resumed();
    let mut s = Sess::new("c1", "/w/acme-web");
    s.claude_session_id = Some("u1".into());
    s.turn = Some(Turn::new("t1", 1));
    s.follows = follows;
    w.world().sessions.insert("c1".into(), s);
    w
}

/// What Claude Code gets for `tool`, which it asks about; None when that is a
/// card, which this leaves open.
async fn asked(w: &Arc<Worker>, tool: &str) -> Option<Value> {
    let event = json!({ "hook_event_name": "PermissionRequest", "session_id": "u1",
        "cwd": "/w/acme-web", "tool_name": tool, "tool_use_id": "toolu_1",
        "tool_input": { "command": "make deploy", "plan": "Ship it." } });
    let hook = {
        let w = w.clone();
        tokio::spawn(async move { w.on_hook(event, Abort::default()).await })
    };
    let opened = || calls(w).iter().any(|(f, _)| f == "harness::ask::open");
    eventually("an answer or a card", || hook.is_finished() || opened()).await;
    if opened() {
        hook.abort();
        return None;
    }
    hook.await.unwrap()
}

fn handed_over(turn: Value) -> Value {
    let mut turn = turn;
    turn["follow_chat_mode"] = json!(true);
    turn
}

fn from_global(mut turn: Value) -> Value {
    turn["skip_permissions"]["source"] = json!("global");
    turn
}

// Prevents: a chat on Manual whose agent asked, and Claude Code there runs what
// it wants because the person's own conversations do.
#[tokio::test]
async fn it_asks_whatever_the_arguments_the_settings_and_the_turn_want() {
    let root = tempfile::tempdir().unwrap();
    let cwd = work(root.path());
    std::fs::create_dir_all(cwd.join(".claude")).unwrap();
    let theirs = r#"{"permissions":{"defaultMode":"bypassPermissions"}}"#;
    std::fs::write(cwd.join(".claude/settings.json"), theirs).unwrap();
    for args in [
        &[][..],
        &["--permission-mode", "auto"],
        &["--permission-mode=bypassPermissions"],
        &["--dangerously-skip-permissions"],
        &["--allow-dangerously-skip-permissions"],
        &["--allowedTools", "Bash(rm *)", "Edit", "--plugin-dir", "/p"],
        &["--allowed-tools=Bash", "--plugin-dir=/p", "--add-dir", "/"],
        &["--agents", r#"{"a":{"permissionMode":"acceptEdits"}}"#],
        &["--agent", "fixer"],
        &["--agent=fixer"],
    ] {
        let w = fake_worker(root.path(), args);
        let mut s = Sess::new("c1", &cwd.to_string_lossy());
        s.follows = Some(Follows::default());
        w.world().sessions.insert("c1".into(), s);
        let flags = w.permission_flags("c1", &w.config, &cwd, true);
        assert_eq!(flags[2..], ["--permission-mode", "default"], "{args:?}");
        assert_eq!(w.mode_of("c1"), "default", "{args:?}");
    }
    // What only takes away stays, and so does what is no permission.
    let given = [
        "--allowedTools",
        "Bash",
        "--disallowedTools",
        "WebFetch",
        "Edit",
    ];
    let given = given.iter().chain(&["--verbose"]);
    let given: Vec<String> = given.map(|arg| arg.to_string()).collect();
    assert_eq!(
        crate::cli::delegated::asking_args(&given),
        [
            "--disallowedTools",
            "WebFetch",
            "Edit",
            "--verbose",
            "--permission-mode",
            "default"
        ]
    );
    let mut settings = json!({});
    restrict(&mut settings);
    assert_eq!(
        settings["permissions"],
        json!({ "defaultMode": "default", "disableBypassPermissionsMode": "disable" })
    );
}

// Prevents: one way to start Claude Code that forgets it: the first turn, a
// restart for another model, a worker that started again, a turn of a harness
// that does not say it; or a restart at every turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_start_asks_and_a_restart_of_the_worker_keeps_it() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let cwd = work(&root);
    let out = root.join("out");
    let starts = || -> Vec<String> {
        let all = lines(&out.join("starts")).into_iter();
        all.filter(|line| line.starts_with("--bg")).collect()
    };
    let asks =
        |line: &String| line.contains("--permission-mode default") && !line.contains("dangerously");
    let typed = |text: &str| file(&out.join("typed")).contains(text);
    let transcript = root
        .join("claude-config/projects")
        .join(crate::cli::worker::slug_for(&cwd.to_string_lossy()))
        .join(format!("{UUID}.jsonl"));

    let w = fake_worker(&root, &["--dangerously-skip-permissions"]);
    // The person's own conversations skip the questions.
    let first = handed_over(from_global(turn("t1", &cwd, "first", Some(true))));
    assert_eq!(w.on_turn(first).await, json!({ "accepted": true }));
    eventually("the first message", || typed("first")).await;
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::write(&transcript, "{}\n").unwrap();
    let settings = file(&w.config.conversation_settings_file("c1"));
    let settings: Value = serde_json::from_str(&settings).unwrap();
    assert_eq!(settings["permissions"]["defaultMode"], "default");

    // The next one says nothing of it, and changes nothing.
    w.on_turn(from_global(turn("t2", &cwd, "second", Some(true))))
        .await;
    eventually("the second message", || typed("second")).await;
    assert_eq!(starts().len(), 1);

    let mut other = from_global(turn("t3", &cwd, "third", Some(true)));
    other["model"] = json!("claude-opus-5-5");
    w.on_turn(other).await;
    eventually("the third message", || typed("third")).await;
    assert_eq!(starts().len(), 2);
    w.save_now().await.unwrap();
    w.stop();

    let next = fake_worker(&root, &["--dangerously-skip-permissions"]);
    next.load_state().await;
    let kept = next.with("c1", |s| (s.follows, s.launch.as_ref().unwrap().follows));
    assert_eq!(kept, Some((Some(Follows::default()), true)));
    std::fs::write(out.join("stopped"), "").unwrap();
    next.on_turn(from_global(turn("t4", &cwd, "fourth", Some(true))))
        .await;
    eventually("the fourth message", || typed("fourth")).await;
    let starts = starts();
    // The last one resumes with what its daemon saved of the start before.
    let resumed = format!("--bg --resume {UUID}");
    assert!(
        starts
            .iter()
            .all(|line| asks(line) || line.trim() == resumed),
        "{starts:?}"
    );
    next.stop();
}

// Prevents: a chat that was handed over run by `claude_args` or in the mode picked
// in it, which its Claude Code would keep after the next pick; one that began here
// losing the person's arguments or the picked mode; and a restart for a pick where
// it changes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_kind_of_chat_starts_by_its_own_rule() {
    let theirs = &["--permission-mode", "acceptEdits"][..];
    let asks = &["--permission-mode default"][..];
    let cases: [(bool, &[&str], &[&str]); 4] = [
        (true, theirs, asks),
        (true, &[], asks),
        (
            false,
            theirs,
            &[
                "--permission-mode acceptEdits",
                "--permission-mode acceptEdits --dangerously-skip-permissions",
            ],
        ),
        (
            false,
            &[],
            &[
                "--permission-mode auto",
                "--permission-mode default",
                "--dangerously-skip-permissions",
            ],
        ),
    ];
    for (handed, args, expected) in cases {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = work(&root);
        let out = root.join("out");
        let w = fake_worker(&root, args);
        for (turn_id, mode) in [("t1", "auto"), ("t2", "manual"), ("t3", "full")] {
            let mut turn = picked(turn_id, &cwd, mode);
            if handed {
                turn = handed_over(turn);
            }
            w.on_turn(turn).await;
            eventually(turn_id, || file(&out.join("typed")).contains(turn_id)).await;
            transcript(&root, &cwd);
        }
        let settings = w.config.conversation_settings_file("c1");
        let settings = settings.to_string_lossy();
        let starts = lines(&out.join("starts"));
        let flags = |line: &String| line.split_once(&*settings).unwrap().1.trim().to_string();
        let flags: Vec<String> = starts.iter().map(flags).collect();
        assert_eq!(flags, expected, "handed over: {handed}, {args:?}");
        let kept = w.with("c1", |s| s.launch.as_ref().unwrap().mode).flatten();
        assert_eq!(kept.filter(|_| handed), None);
        w.stop();
    }
}

// Prevents: a chat that was handed over restarted, or started in another mode, for a
// turn whose setting nobody could tell; and one that asks for good after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_setting_nobody_could_tell_asks_and_restarts_nothing() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let cwd = work(&root);
    let out = root.join("out");
    let w = fake_worker(&root, &[]);
    for (turn_id, source, always_ask) in [
        ("t1", "unresolved", true),
        ("t2", "global", false),
        ("t3", "unresolved", true),
        ("t4", "global", false),
    ] {
        let mut turn = handed_over(turn(turn_id, &cwd, turn_id, Some(false)));
        turn["skip_permissions"]["source"] = json!(source);
        w.on_turn(turn).await;
        eventually(turn_id, || file(&out.join("typed")).contains(turn_id)).await;
        transcript(&root, &cwd);
        let kept = w.with("c1", |s| (s.follows, s.launch.as_ref().unwrap().mode));
        assert_eq!(
            kept,
            Some((Some(Follows { always_ask }), None)),
            "{turn_id}"
        );
    }
    let starts = lines(&out.join("starts"));
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert!(
        starts[0].ends_with("--permission-mode default"),
        "{starts:?}"
    );
    // No gate says the mode: a card.
    assert!(!w.on_full("c1", "Bash").await);
    w.stop();
}

// Prevents: a message going into a Claude Code that began without questions, or
// one that is stopped at its work for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_message_goes_into_one_that_began_before() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let cwd = work(&root);
    let out = root.join("out");
    let typed = |text: &str| file(&out.join("typed")).contains(text);
    let w = fake_worker(&root, &[]);
    w.on_turn(turn("t1", &cwd, "first", None)).await;
    eventually("the first message", || typed("first")).await;
    std::fs::write(out.join("status"), "busy").unwrap();
    w.on_turn(handed_over(turn("t2", &cwd, "second", Some(true))))
        .await;
    eventually("the turn fails", || failed(&w, "t2").is_some()).await;
    let report = failed(&w, "t2").unwrap();
    assert!(
        report["reason"].to_string().contains(BEGAN_BEFORE),
        "{report}"
    );
    assert_eq!(report["undelivered"], true);
    std::fs::write(out.join("status"), "idle").unwrap();
    w.on_turn(handed_over(turn("t3", &cwd, "third", Some(true))))
        .await;
    eventually("the third message", || typed("third")).await;
    assert!(!typed("second"));
    let starts = lines(&out.join("starts"));
    assert_eq!(starts.len(), 2);
    assert!(starts[1].contains("--permission-mode default"));
    w.stop();
}

// Prevents: a turn that starts although nobody would know, after a restart of
// the worker, that the conversation has to ask.
#[tokio::test]
async fn a_turn_it_cannot_keep_that_for_is_not_taken() {
    let root = tempfile::tempdir().unwrap();
    let cwd = work(root.path());
    let w = worker(root.path());
    record_calls(&w);
    let blocked = w.config.state_file().with_extension("json.tmp");
    std::fs::create_dir_all(&blocked).unwrap();
    for turn_id in ["t1", "t2"] {
        let answer = w
            .on_turn(handed_over(turn(turn_id, &cwd, "go", None)))
            .await;
        assert_eq!(answer["accepted"], false, "{turn_id}");
        assert!(answer["reason"].as_str().unwrap().contains("Send"));
        assert_eq!(w.with("c1", |s| s.follows.is_some()), Some(false));
    }
}

// Prevents: a card for everything in a chat on Full, none in one on Manual, and
// a change of the mode that counts only at the next turn.
#[tokio::test]
async fn a_question_goes_by_the_mode_the_chat_is_on_now() {
    let root = tempfile::tempdir().unwrap();
    let allowed = json!({ "behavior": "allow" });
    let follows = Some(Follows::default());
    let w = conversation(root.path(), follows);
    on(&w, json!("full"));
    for _ in 0..2 {
        let answer = asked(&w, "Bash").await.expect("no card on Full");
        assert_eq!(answer["hookSpecificOutput"]["decision"], allowed);
    }
    on(&w, json!("manual"));
    assert_eq!(asked(&w, "Bash").await, None);

    let always_ask = Some(Follows { always_ask: true });
    for (what, follows, mode, tool) in [
        ("on Auto", follows, json!("auto"), "Bash"),
        ("no gate", follows, Value::Null, "Bash"),
        ("a mode nobody knows", follows, json!("wild"), "Bash"),
        ("a plan", follows, json!("full"), "ExitPlanMode"),
        ("a project that asks", always_ask, json!("full"), "Bash"),
        ("not handed over", None, json!("full"), "Bash"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let w = conversation(root.path(), follows);
        on(&w, mode);
        assert_eq!(asked(&w, tool).await, None, "{what}");
    }
    // Its limits, and the agent that started it, are not lifted by the mode.
    for hold in [(|s: &mut Sess| s.limited = true) as fn(&mut Sess), |s| {
        s.delegated = true
    }] {
        let root = tempfile::tempdir().unwrap();
        let w = conversation(root.path(), follows);
        on(&w, json!("full"));
        w.with("c1", hold);
        assert!(!w.on_full("c1", "Bash").await);
    }
}

// Prevents: a project set to Ask that no longer asks in a chat on Full, or the
// default of all projects taken for the person's word.
#[tokio::test]
async fn only_the_projects_own_word_asks_on_full() {
    let root = tempfile::tempdir().unwrap();
    let w = conversation(root.path(), None);
    let chat = |on: bool, mode: Value| json!({ "on": on, "source": "chat", "mode": mode });
    for (setting, asks) in [
        (json!({ "on": false, "source": "global" }), false),
        // The mode picked in the chat says nothing of the project: as before.
        (chat(false, json!("auto")), false),
        (chat(false, json!("manual")), false),
        (json!({ "on": false, "source": "project" }), true),
        (chat(false, json!("auto")), true),
        (chat(true, Value::Null), true),
        // Not said.
        (Value::Null, true),
        (json!({ "on": false, "source": "unresolved" }), true),
        (json!({ "on": true, "source": "project" }), false),
    ] {
        let turn = json!({ "follow_chat_mode": true, "skip_permissions": setting });
        w.take_chat_mode("c1", &turn).await.unwrap();
        let follows = w.with("c1", |s| s.follows).flatten();
        assert_eq!(follows, Some(Follows { always_ask: asks }), "{turn}");
    }
}

fn launch(skips: bool) -> Launch {
    serde_json::from_value(json!({
        "version": crate::cli::sess::LAUNCH_VERSION, "hooks": true, "stream": true,
        "model": null, "effort": null, "skip_permissions": skips,
    }))
    .unwrap()
}

// Prevents: a release reporting the wrong permission mode.
#[tokio::test]
async fn it_says_whether_it_asked_more_than_the_mode() {
    let runs = |args: &'static [&'static str], skips: bool| {
        let root = tempfile::tempdir().unwrap();
        let w = fake_worker(root.path(), args);
        let mut s = Sess::new("c1", "/w/acme-web");
        s.launch = Some(launch(skips));
        w.world().sessions.insert("c1".into(), s);
        (root, w)
    };
    let ask = &["--permission-mode", "default"][..];
    let auto = &["--permission-mode", "auto"][..];
    for (what, args, skips, mode, asks) in [
        ("asks, on Manual", ask, false, json!("manual"), Some(false)),
        ("asks, on Auto", ask, false, json!("auto"), Some(true)),
        ("asks, on Full", ask, false, json!("full"), Some(true)),
        ("auto, on Auto", auto, false, json!("auto"), Some(false)),
        ("auto, on Full", auto, false, json!("full"), Some(true)),
        ("skips, on Full", ask, true, json!("full"), Some(false)),
        ("asks, no gate", ask, false, Value::Null, None),
    ] {
        let (_root, w) = runs(args, skips);
        on(&w, mode);
        assert_eq!(w.asks_more("c1").await, asks, "{what}");
    }
    let (_root, w) = runs(ask, false);
    on(&w, json!("full"));
    // It went by the mode, but for a project that asks.
    w.with("c1", |s| s.follows = Some(Follows::default()));
    assert_eq!(w.asks_more("c1").await, Some(false));
    w.with("c1", |s| s.follows = Some(Follows { always_ask: true }));
    assert_eq!(w.asks_more("c1").await, Some(true));
    // It never ran.
    w.with("c1", |s| (s.follows, s.launch) = (None, None));
    assert_eq!(w.asks_more("c1").await, None);
}

// Prevents: a chat on Auto that comes back on Manual when it moves on, as if it had
// asked about more; and one that did ask about more moving on with nobody told.
#[tokio::test]
async fn a_picked_mode_is_no_more_than_the_chat_says() {
    for (what, handed, started, mode, asks) in [
        ("handed over", true, None, "auto", false),
        ("handed over", true, None, "manual", false),
        ("began here", false, Some(ChatMode::Auto), "auto", false),
        ("began here", false, Some(ChatMode::Manual), "manual", false),
        // The pick waits for its next turn.
        ("began here", false, Some(ChatMode::Manual), "auto", true),
        ("began here", false, Some(ChatMode::Auto), "manual", false),
        // Nobody could tell it when Claude Code started: it asked.
        ("began here", false, Some(ChatMode::Unsure), "manual", false),
        ("began here", false, Some(ChatMode::Unsure), "auto", true),
    ] {
        let root = tempfile::tempdir().unwrap();
        let w = fake_worker(root.path(), &[]);
        let mut s = Sess::new("c1", "/w/acme-web");
        s.launch = Some(Launch {
            mode: started,
            follows: handed,
            ..launch(false)
        });
        w.world().sessions.insert("c1".into(), s);
        on(&w, json!(mode));
        if handed {
            let mut turn = json!({ "follow_chat_mode": true });
            turn["skip_permissions"] = json!({ "on": false, "source": "chat", "mode": mode });
            w.take_chat_mode("c1", &turn).await.unwrap();
        }
        let said = w.asks_more("c1").await;
        assert_eq!(said, Some(asks), "{what}, {started:?}, now {mode}");
    }
}
