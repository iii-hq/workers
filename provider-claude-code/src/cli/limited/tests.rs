use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::*;
use crate::cli::hooks::{Abort, GATE, LIMITED};
use crate::cli::iii_hooks::CHAT;
use crate::cli::skip::tests::{
    UUID, eventually, failed, fake_worker, fake_worker_on, file, lines, turn, work,
};
use crate::cli::worker::tests_support::{calls, record_calls, reply, worker};

const ENGINE: Option<&str> = Some("ws://127.0.0.1:9");

fn event(hook: &str, tool: &str, input: Value) -> Value {
    json!({ "hook_event_name": hook, "session_id": "u1", "cwd": "/w/acme-web",
        "tool_use_id": "toolu_1", "tool_name": tool, "tool_input": input })
}

fn command(command: &str) -> Value {
    let mut event = event("PreToolUse", "Bash", json!({ "command": command }));
    event[GATE] = json!(true);
    event
}

/// A worker with the conversation `c1`, in Claude Code's session `u1`, whose
/// harness answers `harness::limits::check` as the test says.
fn held(root: &Path, said: impl Fn(&str) -> Value + Send + Sync + 'static) -> Arc<Worker> {
    let w = worker(root);
    record_calls(&w);
    w.mark_resumed();
    let mut s = crate::cli::sess::Sess::new("c1", "/w/acme-web");
    s.claude_session_id = Some("u1".into());
    s.limited = true;
    w.world().sessions.insert("c1".into(), s);
    reply(&w, CHECK_FN, move |payload| {
        assert_eq!(payload["session_id"], "c1");
        said(payload["command"].as_str().unwrap())
    });
    w
}

fn asked(w: &Worker) -> usize {
    calls(w).iter().filter(|(f, _)| f == CHECK_FN).count()
}

async fn gate(w: &Arc<Worker>, event: Value) -> Option<Value> {
    w.on_hook(event, Abort::default()).await
}

fn decision(answer: &Option<Value>) -> &str {
    let answer = answer.as_ref().map(|a| &a["hookSpecificOutput"]);
    answer.map_or("none", |a| a["permissionDecision"].as_str().unwrap())
}

#[test]
fn a_hook_can_refuse_what_it_failed_on_since_one_version() {
    for (version, can) in [
        ("2.1.294", Some(false)),
        ("2.1.295", Some(true)),
        ("2.1.358", Some(true)),
        ("2.2.0-rc.1", Some(true)),
        ("3.0.1", Some(true)),
        ("2.1", None),
        ("2.x.1", None),
        ("claude", None),
        ("", None),
    ] {
        assert_eq!(blocks(version), can, "{version:?}");
    }
}

#[test]
fn its_settings_say_so_to_the_gate_alone() {
    let whole = |blocks: bool| {
        let socket = Path::new("/s/hook.sock");
        let mut settings =
            crate::cli::hooks::settings(Path::new("/bin/w"), Some(socket), None, None);
        restrict(&mut settings, blocks);
        settings
    };
    let settings = whole(true);
    let pre = &settings["hooks"]["PreToolUse"];
    assert_eq!(pre[1]["matcher"], "*");
    let gate = "III_GATE_WAITS=1 '/bin/w' hook --socket '/s/hook.sock' --gate --limited";
    assert_eq!(pre[1]["hooks"][0]["command"], gate);
    assert_eq!(pre[1]["hooks"][0]["onFailure"], "block");
    let question = "'/bin/w' hook --socket '/s/hook.sock'";
    assert_eq!(pre[0]["hooks"][0]["command"], question);
    assert!(pre[0]["hooks"][0].get("onFailure").is_none());
    assert_eq!(settings["disableAllHooks"], false);
    let bypass = &settings["permissions"]["disableBypassPermissionsMode"];
    assert_eq!(bypass, "disable");
    // An older Claude Code gets no field it does not know.
    let older = whole(false);
    assert!(!older.to_string().contains("onFailure"));
    assert_eq!(older["hooks"]["PreToolUse"][1]["hooks"][0]["command"], gate);
}

// Prevents: the person's own settings loosening a conversation with limits.
#[tokio::test]
async fn it_asks_whatever_mode_the_arguments_the_settings_and_the_turn_want() {
    let root = tempfile::tempdir().unwrap();
    let cwd = work(root.path());
    std::fs::create_dir_all(cwd.join(".claude")).unwrap();
    let theirs = r#"{"permissions":{"defaultMode":"acceptEdits"}}"#;
    std::fs::write(cwd.join(".claude/settings.json"), theirs).unwrap();
    for args in [
        &[][..],
        &["--permission-mode", "auto"],
        &["--permission-mode=bypassPermissions"],
        &[
            "--dangerously-skip-permissions",
            "--settings",
            "/theirs.json",
        ],
        &["--allow-dangerously-skip-permissions"],
    ] {
        let w = fake_worker(root.path(), args);
        for delegated in [false, true] {
            let mut s = crate::cli::sess::Sess::new("c1", &cwd.to_string_lossy());
            s.limited = true;
            s.delegated = delegated;
            w.world().sessions.insert("c1".into(), s);
            let flags = w.permission_flags("c1", &w.config, &cwd, true);
            assert_eq!(flags[2..], ["--permission-mode", "default"], "{args:?}");
        }
        assert_eq!(w.mode_of("c1"), "default", "{args:?}");
        assert_eq!(w.permissions_list("c1").unwrap()["mode"], "default");
    }
}

#[tokio::test]
async fn the_gate_answers_what_the_harness_says_of_a_command() {
    let root = tempfile::tempdir().unwrap();
    let w = held(root.path(), |command| match command {
        "ls" => json!({ "calls_iii": false, "decision": "ask" }),
        "iii call home::look" => json!({ "calls_iii": true, "decision": "allow" }),
        "iii call home::import" => {
            json!({ "calls_iii": true, "decision": "deny", "reason": "Not here." })
        }
        "iii call shell::exec" => json!({ "calls_iii": true, "decision": "ask" }),
        "refused" => json!({ "__error": "not_limited" }),
        // An answer it does not know is no yes.
        "odd" => json!({ "decision": "run" }),
        _ => Value::Null,
    });
    for (runs, answered) in [
        ("ls", "none"),
        ("iii call home::look", "allow"),
        ("iii call home::import", "deny"),
        ("iii call shell::exec", "ask"),
        ("refused", "ask"),
        ("odd", "ask"),
        ("nothing said", "ask"),
    ] {
        let answer = gate(&w, command(runs)).await;
        assert_eq!(decision(&answer), answered, "{runs}");
    }
    let refused = gate(&w, command("iii call home::import")).await.unwrap();
    let reason = &refused["hookSpecificOutput"]["permissionDecisionReason"];
    assert_eq!(reason, "Not here.");

    // A Monitor runs a shell command too; the other tools run none.
    let before = asked(&w);
    let mut monitor = command("iii call home::import");
    monitor["tool_name"] = json!("Monitor");
    assert_eq!(decision(&gate(&w, monitor).await), "deny");
    assert_eq!(asked(&w), before + 1);
    let mut read = event(
        "PreToolUse",
        "Read",
        json!({ "file_path": "/w/acme-web/a" }),
    );
    read[GATE] = json!(true);
    assert_eq!(gate(&w, read).await, None);
    assert_eq!(asked(&w), before + 1);

    // A conversation without limits asks the harness nothing.
    w.with("c1", |s| s.limited = false);
    assert_eq!(gate(&w, command("iii call home::import")).await, None);
    assert_eq!(asked(&w), before + 1);
    w.stop();
}

// Prevents: the harness's allow running what a rule the person took away
// would, or the rule's question standing in the way of a refusal.
#[tokio::test]
async fn of_the_gates_two_answers_the_stricter_counts() {
    let root = tempfile::tempdir().unwrap();
    let w = held(
        root.path(),
        |command| json!({ "calls_iii": true, "decision": command }),
    );
    let ask = json!({ "hookSpecificOutput": { "permissionDecision": "ask" } });
    let stop = json!({ "continue": false, "hookSpecificOutput": { "permissionDecision": "deny" } });
    for (own, says, counts) in [
        (None, "allow", "allow"),
        (Some(ask.clone()), "allow", "ask"),
        (Some(ask.clone()), "deny", "deny"),
    ] {
        let answer = w.limits_gate("c1", &command(says), own).await;
        assert_eq!(decision(&answer), counts);
    }
    let allowed = command("allow");
    let answer = w.limits_gate("c1", &allowed, Some(stop.clone())).await;
    assert_eq!(answer, Some(stop));
    w.stop();
}

// Prevents: a session that outlived the worker's record of it running
// anything.
#[tokio::test]
async fn a_session_the_worker_lost_asks_where_it_had_limits() {
    let root = tempfile::tempdir().unwrap();
    let w = held(root.path(), |_| Value::Null);
    let limited = |line: &str| {
        let mut limited = command(line);
        limited[LIMITED] = json!(true);
        limited
    };
    // The conversation is there, and what it was held to is not.
    w.with("c1", |s| s.limited = false);
    assert_eq!(gate(&w, command("ls")).await, None);
    assert_eq!(decision(&gate(&w, limited("ls")).await), "ask");
    w.world().sessions.clear();
    let of_c9 = |mut event: Value| {
        event[CHAT] = json!("c9");
        event
    };
    // Whether a hook of iii has to agree there comes first, then the limits.
    let mut nobodys = limited("ls");
    nobodys["session_id"] = Value::Null;
    for unknown in [command("ls"), limited("ls"), nobodys.clone()] {
        assert_eq!(decision(&gate(&w, unknown.clone()).await), "deny");
        assert_eq!(decision(&gate(&w, of_c9(unknown)).await), "deny");
    }
    w.known.set("c9", false);
    assert_eq!(gate(&w, of_c9(command("ls"))).await, None);
    let call = of_c9(limited("iii call home::look"));
    assert_eq!(decision(&gate(&w, call.clone()).await), "ask");
    // Nor when the file of the removed rules names the session: none of them
    // covers the call.
    let removed = json!({ "u1": [{ "text": "Bash(rm *)", "entries": [{ "type": "addRules",
        "behavior": "allow", "destination": "session",
        "rules": [{ "toolName": "Bash", "ruleContent": "rm *" }] }] }] });
    let file = crate::cli::rules::gate_file(&w.config.hook_socket());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, removed.to_string()).unwrap();
    assert_eq!(gate(&w, of_c9(command("ls"))).await, None);
    assert_eq!(decision(&gate(&w, call).await), "ask");
    assert_eq!(decision(&gate(&w, of_c9(nobodys)).await), "ask");
    w.stop();
}

// Prevents: a call the gate can't read running by Claude Code's own rules.
#[tokio::test]
async fn a_shell_call_that_does_not_say_its_command_asks() {
    let root = tempfile::tempdir().unwrap();
    let w = held(
        root.path(),
        |_| json!({ "calls_iii": false, "decision": "ask" }),
    );
    for input in [json!({}), json!({ "command": ["iii", "ps"] })] {
        let mut odd = event("PreToolUse", "Bash", input);
        odd[GATE] = json!(true);
        assert_eq!(decision(&gate(&w, odd).await), "ask");
    }
    assert_eq!(asked(&w), 0);
    for (event, reads) in [
        ("", false),
        ("{", false),
        ("[]", false),
        ("{}", false),
        (r#"{"tool_name": "Read"}"#, true),
    ] {
        let answer = unread(event);
        let expected = if reads { "none" } else { "deny" };
        assert_eq!(decision(&answer), expected, "{event}");
    }
    w.stop();
}

// Prevents: a notification, or another agent's message, run as a command of
// Claude Code's, which asks nothing; and one refused that the person typed.
#[tokio::test]
async fn only_the_persons_message_is_a_command() {
    let root = tempfile::tempdir().unwrap();
    let w = held(root.path(), |_| Value::Null);
    let said = |text: &str, person: bool| {
        let mut said = turn("t1", Path::new("/w/acme-web"), text, None);
        said["user_entry_id"] = json!("e_1");
        if person {
            said["person"] = json!(true);
        }
        said
    };
    for text in [
        "!ls",
        " /login",
        "#keep",
        "&run",
        "\u{200b}!ls",
        "a\u{1b}[B",
    ] {
        let answer = w.on_turn(said(text, false)).await;
        assert_eq!(answer["accepted"], false, "{text:?}");
        let why = answer["reason"].as_str().unwrap();
        assert!(why.starts_with("A message no person wrote cannot"), "{why}");
        assert_eq!(w.limited_refusal("c1", &said(text, true)), None);
    }
    assert_eq!(
        w.limited_refusal("c1", &said("[notification]", false)),
        None
    );
    // Typed in Claude Code's terminal, and running there already.
    w.with("c1", |s| s.external.push_back("k1".into()));
    let mut typed = said("!ls", false);
    typed["user_entry_id"] = json!(crate::cli::turns::marker_entry_id("k1"));
    assert_eq!(w.limited_refusal("c1", &typed), None);
    // Without limits nothing changes.
    w.with("c1", |s| s.limited = false);
    assert_eq!(w.limited_refusal("c1", &said("!ls", false)), None);
    let mut first = said("!ls", false);
    first["limited"] = json!(true);
    first["session_id"] = json!("c2");
    let answer = w.on_turn(first).await;
    assert_eq!(answer["accepted"], false, "{answer}");
    let why = answer["reason"].as_str().unwrap();
    assert!(why.starts_with("A message no person wrote cannot"), "{why}");
    assert!(w.with("c2", |_| ()).is_none());
    w.stop();
}

// Prevents: another agent saying "Allow once" for the person.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_persons_message_answers_a_card() {
    let root = tempfile::tempdir().unwrap();
    let w = held(
        root.path(),
        |_| json!({ "calls_iii": false, "decision": "ask" }),
    );
    w.with("c1", |s| {
        s.turn = Some(crate::cli::sess::Turn::new("t1", 1));
    });
    let asks = event("PermissionRequest", "Bash", json!({ "command": "ls" }));
    let hook = {
        let w = w.clone();
        tokio::spawn(async move { w.on_hook(asks, Abort::default()).await })
    };
    let count = |function: &str| calls(&w).iter().filter(|(f, _)| f == function).count();
    eventually("the card", || count("harness::ask::open") == 1).await;
    let idle = || w.with("c1", |s| s.turn.is_none()) == Some(true);
    eventually("the asking turn ends", idle).await;
    let says = |turn_id: &str, person: bool| {
        let mut says = turn(turn_id, Path::new("/w/acme-web"), "Allow once", None);
        says["user_entry_id"] = json!(format!("e_{turn_id}"));
        if person {
            says["person"] = json!(true);
        }
        says
    };
    assert_eq!(w.on_turn(says("t2", false)).await["accepted"], true);
    eventually("its turn ends", idle).await;
    assert_eq!(count("harness::ask::answer"), 0);
    assert_eq!(
        w.with("c1", |s| (s.asks.len(), s.behind.len())),
        Some((1, 1))
    );
    assert!(!hook.is_finished());
    w.on_turn(says("t3", true)).await;
    eventually("the answer", || count("harness::ask::answer") == 1).await;
    let answered = calls(&w).into_iter();
    let mut answered = answered.filter(|(f, _)| f == "harness::ask::answer");
    let (_, answer) = answered.next().unwrap();
    assert_eq!(answer["answers"][0]["choice"], "Allow once");
    hook.abort();
    w.stop();
}

// Prevents: a conversation with limits whose iii calls go to whatever engine
// the folder names, or in a Claude Code nobody knows the gate of.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_starts_only_where_something_holds_it() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    work(root);
    let on = |engine: Option<&str>| {
        let w = fake_worker_on(root, &[], engine);
        w.hooks_on.store(true, Ordering::SeqCst);
        w
    };
    let w = on(None);
    assert_eq!(w.limits_unheld().await, Some(NO_ENGINE));
    w.hooks_on.store(false, Ordering::SeqCst);
    assert_eq!(w.limits_unheld().await, Some(NO_GATE));
    w.stop();
    let w = on(ENGINE);
    let version = root.join("out/version");
    std::fs::write(&version, "Claude Code\n").unwrap();
    assert_eq!(w.limits_unheld().await, Some(NO_VERSION));
    std::fs::write(&version, "2.1.200 (Claude Code)\n").unwrap();
    assert_eq!(w.limits_unheld().await, None);
    assert_eq!(w.version_known().as_deref(), Some("2.1.200"));
    w.stop();
}

/// The permission object of the card a PermissionRequest for `event` opens,
/// and the hook's answer once the person chose `label`.
async fn card(w: &Arc<Worker>, event: Value, label: &'static str) -> (Value, Value) {
    let opened = || {
        let mut opened = calls(w).into_iter();
        opened.find(|(function, _)| function == "harness::ask::open")
    };
    let hook = {
        let w = w.clone();
        tokio::spawn(async move { w.on_hook(event, Abort::default()).await })
    };
    eventually("the card", || opened().is_some()).await;
    let (_, asked) = opened().unwrap();
    let answer = json!({ "session_id": "c1", "question_id": asked["question_id"],
        "answers": [{ "choice": label }] });
    w.on_answer(answer).await;
    let given = hook.await.unwrap().unwrap();
    (asked["request"]["permission"].clone(), given)
}

fn labels(permission: &Value) -> Vec<&str> {
    let choices = permission["choices"].as_array().unwrap();
    let labels = choices.iter().map(|c| c["label"].as_str().unwrap());
    labels.collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_card_of_an_iii_call_offers_the_harnesss_always_and_none_of_claude_codes() {
    const HERE: &str = "Always allow this here";
    let suggested = |command: &str| {
        let mut asks = event("PermissionRequest", "Bash", json!({ "command": command }));
        asks["permission_suggestions"] = json!([{ "type": "addRules", "behavior": "allow",
            "destination": "localSettings",
            "rules": [{ "toolName": "Bash", "ruleContent": "iii call *" }] }]);
        asks
    };
    for (command, choice, offered, kept) in [
        (
            "iii call slack::chat::post -n laptop",
            true,
            &["Allow once", HERE, "Deny"][..],
            true,
        ),
        (
            "iii call shell::exec command=ls",
            false,
            &["Allow once", "Deny"],
            false,
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        let w = held(root.path(), move |command| {
            let mut said = json!({ "calls_iii": true, "decision": "ask",
                "function_id": command.split(' ').nth(2), "namespace": "laptop" });
            if choice {
                said["choice"] = json!({ "id": "always_here", "label": HERE, "kind": "allow_always",
                    "scope": "session", "rule": { "text": "it", "plain": "every call of it" } });
            }
            said
        });
        w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new("t1", 1))
        });
        let (shown, given) = card(&w, suggested(command), offered[offered.len() - 2]).await;
        assert_eq!(labels(&shown), offered);
        // For Claude Code it is this once, and no rule of its own.
        let allowed = json!({ "behavior": "allow" });
        assert_eq!(given["hookSpecificOutput"]["decision"], allowed);
        let always: Vec<Value> = calls(&w)
            .into_iter()
            .filter(|(function, _)| function == ALWAYS_FN)
            .map(|(_, payload)| payload)
            .collect();
        let expected = json!({ "session_id": "c1", "function_id": "slack::chat::post", "namespace": "laptop" });
        assert_eq!(always, if kept { vec![expected] } else { vec![] });
        w.stop();
    }
    // A command that is not iii's keeps Claude Code's own.
    let root = tempfile::tempdir().unwrap();
    let w = held(
        root.path(),
        |_| json!({ "calls_iii": false, "decision": "ask" }),
    );
    w.with("c1", |s| {
        s.turn = Some(crate::cli::sess::Turn::new("t1", 1))
    });
    let (shown, _) = card(&w, suggested("npm test"), "Deny").await;
    assert_eq!(labels(&shown).len(), 4, "{shown}");
    assert!(!labels(&shown).contains(&HERE));
    w.stop();
}

fn with(mut turn: Value, limited: bool, instructions: Option<&str>) -> Value {
    if limited {
        turn["limited"] = json!(true);
    }
    if let Some(text) = instructions {
        turn["instructions"] = json!(text);
    }
    turn
}

/// Claude Code's transcript of the conversation, so that it resumes.
fn transcript(root: &Path, cwd: &Path) {
    let file = root
        .join("claude-config/projects")
        .join(crate::cli::worker::slug_for(&cwd.to_string_lossy()))
        .join(format!("{UUID}.jsonl"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{}\n").unwrap();
}

// Prevents: a message with limits going into a Claude Code that runs without
// them, limits lost by a later turn or a restart of the worker, and a
// restart at every turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn claude_code_starts_again_for_the_first_limits_and_gets_no_message_before() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let cwd = work(&root);
    let w = fake_worker_on(&root, &["--permission-mode", "auto"], ENGINE);
    let out = root.join("out");
    let (starts, typed) = (out.join("starts"), out.join("typed"));
    // Without the note on iii, there only where the tool is on the PATH.
    let started = || -> Vec<String> {
        let starts = lines(&starts).into_iter();
        let starts = starts.filter(|line| line.starts_with("--bg"));
        let flags = starts.map(|line| line.split(" --append").next().unwrap().to_string());
        flags.collect()
    };
    let settings = w.config.conversation_settings_file("c1");
    let on_file = || -> Value { serde_json::from_str(&file(&settings)).unwrap() };
    let settings_flag = format!("--settings {}", settings.display());
    w.on_turn(turn("t1", &cwd, "first", Some(true))).await;
    eventually("the first message", || file(&typed).contains("first")).await;
    transcript(&root, &cwd);

    // Nothing would hold it: the worker has no hooks.
    w.on_turn(with(turn("t2", &cwd, "second", Some(true)), true, None))
        .await;
    eventually("the turn fails", || failed(&w, "t2").is_some()).await;
    let reason = failed(&w, "t2").unwrap()["reason"].to_string();
    assert!(reason.contains(NO_GATE), "{reason}");
    w.hooks_on.store(true, Ordering::SeqCst);
    let _ = w.settings.set(crate::cli::hooks::settings(
        Path::new("/bin/w"),
        Some(&w.config.hook_socket()),
        None,
        None,
    ));

    // Busy with what began without them.
    std::fs::write(out.join("status"), "busy").unwrap();
    w.on_turn(with(turn("t3", &cwd, "third", Some(true)), true, None))
        .await;
    eventually("the turn fails", || failed(&w, "t3").is_some()).await;
    let report = failed(&w, "t3").unwrap();
    assert!(
        report["reason"].to_string().contains(BEGAN_BEFORE),
        "{report}"
    );
    assert_eq!(report["undelivered"], true);
    assert_eq!(started().len(), 1);

    std::fs::write(out.join("status"), "idle").unwrap();
    w.on_turn(with(turn("t4", &cwd, "fourth", Some(true)), true, None))
        .await;
    eventually("the fourth message", || file(&typed).contains("fourth")).await;
    let limited = format!("--bg --resume {UUID} {settings_flag} --permission-mode default");
    assert_eq!(started()[1..], [limited]);
    let gate = on_file()["hooks"]["PreToolUse"][1]["hooks"][0].clone();
    assert!(
        gate["command"]
            .as_str()
            .unwrap()
            .ends_with(" --gate --limited")
    );
    for unsaid in ["second", "third"] {
        assert!(!file(&typed).contains(unsaid), "{unsaid}");
    }

    // A turn that does not say so (an older harness) changes nothing.
    w.on_turn(turn("t5", &cwd, "fifth", Some(true))).await;
    eventually("the fifth message", || file(&typed).contains("fifth")).await;
    assert_eq!(started().len(), 2);
    w.save_now().await.unwrap();
    w.stop();
    let next = fake_worker(&root, &[]);
    next.load_state().await;
    let kept = next.with("c1", |s| (s.limited, s.launch.as_ref().unwrap().limited));
    assert_eq!(kept, Some((true, true)));
    next.stop();
}

// Prevents: what the client says of the conversation lost when Claude Code
// starts again, or a restart for another text, which it would not read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn instructions_go_in_the_system_prompt_after_the_persons_own() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let cwd = work(&root);
    let w = fake_worker(&root, &["--append-system-prompt", "Be brief."]);
    let out = root.join("out");
    let (starts, typed) = (out.join("starts"), out.join("typed"));
    // The fake `claude` writes its arguments as they are, new lines and all.
    let started = || lines(&starts);
    for (turn_id, text) in [
        ("t1", Some("You run the shop's Home.")),
        ("t2", None),
        ("t3", Some("Look, never change.")),
    ] {
        w.on_turn(with(turn(turn_id, &cwd, turn_id, None), false, text))
            .await;
        eventually("the message", || file(&typed).contains(turn_id)).await;
        transcript(&root, &cwd);
    }
    assert!(started()[0].ends_with("--append-system-prompt Be brief."));
    assert_eq!(started()[1..], ["", "You run the shop's Home."]);
    let mut other = turn("t4", &cwd, "t4", None);
    other["thinking_level"] = json!("high");
    w.on_turn(other).await;
    eventually("the message", || file(&typed).contains("t4")).await;
    assert_eq!(started()[5], "Look, never change.");
    w.stop();
}
