use std::path::Path;

use super::*;
use crate::cli::folder::tests::{calls, ended_in, moving};
use crate::cli::permission::Decision;
use crate::cli::sess::Turn;
use crate::cli::worker::tests_support::{record_calls, reply};
use serde_json::{Value, json};

const LET_GO: ReleaseResponse = ReleaseResponse::Released { asks: None };
const IDLE: &str = r#"[{"id":"ab12cd34","pid":7,"cwd":"/home/dev/app","kind":"background","sessionId":"u1","status":"idle"}]"#;
const BUSY: &str = r#"[{"id":"ab12cd34","pid":7,"cwd":"/home/dev/app","kind":"background","sessionId":"u1","status":"busy"}]"#;
const SHELL: &str = r#"[{"id":"ab12cd34","pid":7,"cwd":"/home/dev/app","kind":"background","sessionId":"u1","status":"shell"}]"#;

fn session(w: &Worker) -> (Option<String>, Option<String>) {
    w.with("c1", |s| (s.bg.clone(), s.claude_session_id.clone()))
        .unwrap()
}

fn untouched(w: &Worker, root: &Path) {
    assert_eq!(session(w), (Some("ab12cd34".into()), Some("u1".into())));
    assert!(
        calls(root).iter().all(|call| call.contains("agents")),
        "{:?}",
        calls(root)
    );
}

#[tokio::test]
async fn a_released_conversation_starts_a_new_session_and_keeps_what_is_its_own() {
    let root = tempfile::tempdir().unwrap();
    // Ended already, so the daemon has nothing to stop.
    let w = moving(root.path(), "[]");
    ended_in(&root.path().join("slot"), "/home/dev/app");
    w.with("c1", |s| {
        s.offset = 9;
        s.children.push(("agent".into(), "child".into()));
        s.deleted_children.push("gone".into());
        s.delegated = true;
        s.limited = true;
        s.instructions = Some("Answer briefly.".into());
    });
    assert_eq!(w.on_release("c1", false).await, Ok(LET_GO));
    assert_eq!(session(&w), (None, None));
    let kept = w.with("c1", |s| {
        assert_eq!((s.offset, s.started), (0, false));
        (
            s.cwd.clone(),
            s.children.len(),
            s.deleted_children.len(),
            s.delegated,
            s.limited,
            s.instructions.clone(),
        )
    });
    let told = Some("Answer briefly.".to_string());
    assert_eq!(kept, Some(("/home/dev/app".into(), 1, 1, true, true, told)));
    // Claude Code's own transcript is still there.
    let projects = root.path().join("slot/projects");
    let folder = std::fs::read_dir(projects)
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    assert!(folder.path().join("u1.jsonl").exists());

    // Twice, and for a conversation it never ran, is fine.
    assert_eq!(w.on_release("c1", false).await, Ok(LET_GO));
    assert_eq!(w.on_release("other", false).await, Ok(LET_GO));
}

// Prevents: a message stopped in the old session looked for in the fresh one,
// by this worker or by one that starts again.
#[tokio::test]
async fn a_fresh_session_knows_no_message_that_may_be_put_back() {
    let root = tempfile::tempdir().unwrap();
    let w = moving(root.path(), "[]");
    w.with("c1", |s| {
        s.typed = Some(crate::cli::put_back::Typed::new("the old message"));
        s.earlier = Some(Default::default());
        s.pasted = Some(7);
        crate::cli::put_back::stopped(s);
    });
    w.save_now().await.unwrap();
    let saved = || std::fs::read_to_string(w.config.state_file()).unwrap();
    assert!(saved().contains("the old message"));
    assert_eq!(w.on_release("c1", false).await, Ok(LET_GO));
    let left = w.with("c1", |s| (s.typed.clone(), s.pasted, s.earlier.clone()));
    assert_eq!(left, Some((None, None, None)));
    assert!(!saved().contains("the old message"), "{}", saved());
}

#[tokio::test]
async fn what_still_needs_the_session_keeps_it() {
    let card = |s: &mut Sess| s.term_card = Some(("cc_term_1".into(), "dialog".into()));
    type Case = (&'static str, fn(&mut Sess), BusyReason);
    let cases: [Case; 4] = [
        ("a turn that starts", |s| s.busy = true, BusyReason::Turn),
        ("a card", card, BusyReason::Card),
        (
            "a copy without an id yet",
            |s| s.copy_pending = true,
            BusyReason::Turn,
        ),
        ("a wake on its way", |s| s.waking = true, BusyReason::Turn),
    ];
    for (what, hold, reason) in cases {
        let root = tempfile::tempdir().unwrap();
        let w = moving(root.path(), "[]");
        w.with("c1", hold);
        assert_eq!(w.on_release("c1", false).await, Ok(reason.into()), "{what}");
        untouched(&w, root.path());
    }
}

#[tokio::test]
async fn claude_code_at_work_or_out_of_reach_is_busy() {
    for (listing, reason) in [
        (BUSY, BusyReason::Turn),
        ("no list at all", BusyReason::Turn),
        // A command the worker itself knows nothing of.
        (SHELL, BusyReason::Background),
    ] {
        let root = tempfile::tempdir().unwrap();
        let w = moving(root.path(), listing);
        // Its job says that no sub-agent runs; without that it counts as at work.
        let job = root.path().join("slot/jobs/ab12cd34");
        std::fs::create_dir_all(&job).unwrap();
        let kinds = r#"{"inFlight":{"tasks":1,"kinds":["local_bash"]}}"#;
        std::fs::write(job.join("state.json"), kinds).unwrap();
        assert_eq!(
            w.on_release("c1", false).await,
            Ok(reason.into()),
            "{listing}"
        );
        untouched(&w, root.path());
    }
}

#[tokio::test]
async fn a_start_under_way_is_not_waited_for() {
    let root = tempfile::tempdir().unwrap();
    let w = moving(root.path(), "[]");
    let launching = w.with("c1", |s| s.launching.clone()).unwrap();
    let _started = launching.lock().await;
    let reason = BusyReason::Turn;
    assert_eq!(w.on_release("c1", false).await, Ok(reason.into()));
    untouched(&w, root.path());
}

#[tokio::test]
async fn a_session_the_chat_only_follows_stays_in_the_terminal() {
    let root = tempfile::tempdir().unwrap();
    let w = moving(root.path(), IDLE);
    w.with("c1", |s| s.outside = true);
    assert!(matches!(
        w.on_release("c1", true).await,
        Ok(ReleaseResponse::Released { .. })
    ));
    assert_eq!(session(&w), (None, None));
    assert!(
        calls(root.path())
            .iter()
            .all(|call| !call.contains("stop ") && !call.contains("rm "))
    );
}

#[tokio::test]
async fn a_session_that_does_not_end_stays_the_conversations() {
    let root = tempfile::tempdir().unwrap();
    // The daemon goes on listing it as running after the stop.
    let w = moving(root.path(), IDLE);
    let error = w.on_release("c1", false).await.unwrap_err();
    assert!(error.contains("still runs"), "{error}");
    assert_eq!(session(&w), (Some("ab12cd34".into()), Some("u1".into())));
    assert!(
        calls(root.path())
            .iter()
            .any(|call| call.ends_with("stop ab12cd34"))
    );
    assert!(!calls(root.path()).iter().any(|call| call.contains(" rm ")));
}

#[tokio::test]
async fn a_sub_agents_conversation_is_not_released() {
    let root = tempfile::tempdir().unwrap();
    let w = moving(root.path(), "[]");
    w.with("c1", |s| s.parent = Some("c0".into()));
    assert!(w.on_release("c1", false).await.is_err());
    untouched(&w, root.path());
}

/// The person always allowed `make deploy` in the conversation.
fn always_allowed(w: &Worker) -> impl Fn() -> bool + '_ {
    let rule = json!({ "type": "addRules", "behavior": "allow", "destination": "session",
        "rules": [{ "toolName": "Bash", "ruleContent": "make deploy" }] });
    let always = Decision::Always {
        scope: "session".into(),
        label: "Always".into(),
        updates: vec![rule.clone()],
        text: "Bash(make deploy)".into(),
        plain: String::new(),
    };
    w.record_rule("c1", &always, None, "cc_p_1", "Bash");
    move || {
        let asked = std::slice::from_ref(&rule);
        w.rearm_rule("c1", asked, "Bash", None).is_some()
    }
}

// Prevents: what the person allowed Claude Code for good still allowed when the
// conversation comes back from another agent, or its old model and folder used
// then; and a fresh session that has to ask for it all again.
#[tokio::test]
async fn a_conversation_that_moves_leaves_nothing_of_this_agent_behind() {
    for moves in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let w = moving(root.path(), "[]");
        ended_in(&root.path().join("slot"), "/home/dev/app");
        record_calls(&w);
        let full = json!({ "settings": { "mode": "full" } });
        reply(&w, "approval::get-settings", move |_| full.clone());
        let launch = json!({ "version": crate::cli::sess::LAUNCH_VERSION, "hooks": true,
            "stream": true, "model": "claude-opus-5-5", "effort": "high",
            "skip_permissions": false });
        w.with("c1", |s| {
            s.launch = serde_json::from_value(launch).unwrap();
            s.instructions = Some("Answer briefly.".into());
        });
        let allowed = always_allowed(&w);
        assert!(allowed());

        // Asked about, by default, while the chat was on Full.
        let asks = moves.then_some(true);
        let answer = w.on_release("c1", moves).await;
        assert_eq!(answer, Ok(ReleaseResponse::Released { asks }));
        assert_eq!(allowed(), !moves);
        let kept = w.with("c1", |s| (s.launch.is_some(), s.instructions.is_some()));
        assert_eq!(kept, Some((!moves, !moves)));

        // Again, as after a failure: nothing is left to let go of.
        assert_eq!(w.on_release("c1", moves).await, Ok(LET_GO));
        w.world().sessions.clear();
        assert_eq!(w.on_release("c1", moves).await, Ok(LET_GO));
    }
}

// Prevents: a card in another agent's chat from the old session, which the
// person opened again in the terminal; or a restart that brings it back.
#[tokio::test]
async fn the_old_session_says_nothing_more_in_the_conversation() {
    let root = tempfile::tempdir().unwrap();
    let w = moving(root.path(), "[]");
    ended_in(&root.path().join("slot"), "/home/dev/app");
    record_calls(&w);
    w.mark_resumed();
    let gone = w.on_release("c1", true).await;
    assert!(
        matches!(gone, Ok(ReleaseResponse::Released { .. })),
        "{gone:?}"
    );
    let before = crate::cli::worker::tests_support::calls(&w).len();
    for hook in ["PermissionRequest", "UserPromptSubmit"] {
        let event = json!({ "hook_event_name": hook, "session_id": "u1",
            "cwd": "/home/dev/app", "tool_name": "Bash", "prompt": "Go on.",
            "tool_input": { "command": "make deploy" } });
        let abort = crate::cli::hooks::Abort::default();
        assert_eq!(w.on_hook(event, abort).await, None, "{hook}");
    }
    assert!(!w.poll_session("c1").await);
    let after = crate::cli::worker::tests_support::calls(&w);
    assert_eq!(after.len(), before, "{after:?}");

    let next = moving(root.path(), "[]");
    next.world().sessions.clear();
    next.load_state().await;
    assert_eq!(session(&next), (None, None));
}

// Prevents: a person who has to guess which command keeps their chat here.
#[tokio::test]
async fn what_runs_in_the_background_is_named() {
    let root = tempfile::tempdir().unwrap();
    let w = moving(root.path(), "[]");
    let item = |n: u32, kind: &str, more: Value| {
        let mut item = json!({ "id": format!("bg_{n}"), "kind": kind, "n": n,
            "tool_call_id": format!("toolu_{n}"), "transcript_session_id": "u1",
            "state": "running", "started_at_ms": 1, "rev": 1 });
        item.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        serde_json::from_value(item).unwrap()
    };
    let busy = |what: &str| {
        Ok(ReleaseResponse::Busy {
            reason: BusyReason::Background,
            what: Some(what.to_string()),
        })
    };
    let dev = item(1, "shell", json!({ "command": "npm run dev" }));
    w.with("c1", |s| s.background.items.push(dev));
    assert_eq!(w.on_release("c1", true).await, busy("npm run dev"));
    for n in 2..=5 {
        let watch = json!({ "description": format!("Watch {n}") });
        let watch = item(n, "monitor", watch);
        w.with("c1", |s| s.background.items.push(watch));
    }
    let what = "npm run dev, Watch 2, Watch 3, 2 more";
    assert_eq!(w.on_release("c1", true).await, busy(what));
    // Nor is a turn's work named as one.
    w.with("c1", |s| s.turn = Some(Turn::new("t1", 1)));
    let turn = BusyReason::Turn.into();
    assert_eq!(w.on_release("c1", true).await, Ok(turn));
    untouched(&w, root.path());
}

// Prevents: a line, or what the harness had not taken yet, that lands in the chat
// after it went to another agent; and a conversation that stays closed when Claude
// Code did not let go after all.
#[tokio::test]
async fn nothing_is_written_once_it_is_letting_go() {
    let root = tempfile::tempdir().unwrap();
    let w = moving(root.path(), "[]");
    record_calls(&w);
    let written = || {
        let all = crate::cli::worker::tests_support::calls(&w);
        all.iter().filter(|(f, _)| f == "session::append").count()
    };
    let transcript = w.jsonl_path("c1").unwrap();
    let line = json!({ "type": "assistant", "uuid": "a1", "message": { "id": "m1",
        "role": "assistant", "model": "claude-opus-5-5",
        "content": [{ "type": "text", "text": "One more thing." }] } });
    let closing = w.close("c1").await.expect("nothing needs it");
    std::fs::write(&transcript, format!("{line}\n")).unwrap();
    assert!(!w.poll_session("c1").await);
    w.notice("c1", "Claude Code says something.").await;
    assert_eq!(written(), 0);
    drop(closing);
    // It did not let go: what was written meanwhile is read now.
    w.with("c1", |s| s.turn = Some(Turn::new("t1", 1)));
    assert!(w.poll_session("c1").await);
    assert!(written() > 0);
    w.with("c1", |s| s.turn = None);

    for moves in [false, true] {
        let entry = json!({ "session_id": "c1", "entry_id": "p1" });
        let due = crate::cli::sess::Due::new("session::append", entry);
        w.with("c1", |s| s.due = vec![due]);
        let gone = w.on_release("c1", moves).await;
        assert!(
            matches!(gone, Ok(ReleaseResponse::Released { .. })),
            "{gone:?}"
        );
        let kept = w.with("c1", |s| s.due.len());
        assert_eq!(kept, Some(usize::from(!moves)));
    }
}
