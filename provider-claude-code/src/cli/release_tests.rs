use std::path::Path;

use super::*;
use crate::cli::folder::tests::{calls, ended_in, moving};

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
    assert_eq!(w.on_release("c1").await, Ok(ReleaseResponse::Released));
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
    assert_eq!(w.on_release("c1").await, Ok(ReleaseResponse::Released));
    assert_eq!(w.on_release("other").await, Ok(ReleaseResponse::Released));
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
    assert_eq!(w.on_release("c1").await, Ok(ReleaseResponse::Released));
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
        assert_eq!(
            w.on_release("c1").await,
            Ok(ReleaseResponse::Busy { reason }),
            "{what}"
        );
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
            w.on_release("c1").await,
            Ok(ReleaseResponse::Busy { reason }),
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
    assert_eq!(
        w.on_release("c1").await,
        Ok(ReleaseResponse::Busy { reason })
    );
    untouched(&w, root.path());
}

#[tokio::test]
async fn a_session_that_does_not_end_stays_the_conversations() {
    let root = tempfile::tempdir().unwrap();
    // The daemon goes on listing it as running after the stop.
    let w = moving(root.path(), IDLE);
    let error = w.on_release("c1").await.unwrap_err();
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
    assert!(w.on_release("c1").await.is_err());
    untouched(&w, root.path());
}
