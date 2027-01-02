use std::path::{Path, PathBuf};

use super::*;
use crate::cli::permission::Decision;
use crate::cli::skip::tests::{UUID, eventually, fake_worker, file, lines, turn, work};
use crate::cli::worker::tests_support::{calls, reply};

const EARLIER: &str = "<earlier_conversation>\nCodex fixed it.\n</earlier_conversation>";

/// session-manager says that `harness` runs the chat, last handed over at `came`.
fn runs_in(w: &Worker, harness: &str, came: Option<i64>) {
    let past = came.map(|at| {
        json!([{ "harness": "acp-codex", "name": "Codex", "until": at,
        "to": harness }])
    });
    let meta = json!({ "harness": harness, "metadata": { "earlier_harnesses": past } });
    reply(w, GET_FN, move |_| json!({ "meta": meta }));
}

fn transcript(root: &Path, cwd: &Path) -> PathBuf {
    let folder = root
        .join("claude-config/projects")
        .join(crate::cli::worker::slug_for(&cwd.to_string_lossy()));
    std::fs::create_dir_all(&folder).unwrap();
    folder.join(format!("{UUID}.jsonl"))
}

fn says(uuid: &str, text: &str) -> String {
    let line = json!({ "type": "assistant", "uuid": uuid, "message": { "id": uuid,
        "role": "assistant", "model": "claude-opus-5-5",
        "content": [{ "type": "text", "text": text }] } });
    format!("{line}\n")
}

/// Whether anything written into the chat has `text`.
fn wrote(w: &Worker, text: &str) -> bool {
    let all = calls(w);
    let mut writes = all.iter().filter(|(f, _)| WRITES.contains(&f.as_str()));
    writes.any(|(_, payload)| payload.to_string().contains(text))
}

fn rule() -> Value {
    json!({ "type": "addRules", "behavior": "allow", "destination": "session",
        "rules": [{ "toolName": "Bash", "ruleContent": "make deploy" }] })
}

fn allowed(w: &Worker) -> bool {
    w.rearm_rule("c1", &[rule()], "Bash", None).is_some()
}

/// A worker whose conversation ran in Claude Code, where the person always
/// allowed `make deploy`, and that is gone since; Claude Code went on alone.
async fn left_alone(root: &Path, cwd: &Path) {
    let w = fake_worker(root, &[]);
    w.on_turn(turn("t1", cwd, "first", None)).await;
    let typed = root.join("out/typed");
    eventually("the first message", || file(&typed).contains("first")).await;
    let always = Decision::Always {
        scope: "session".into(),
        label: "Always".into(),
        updates: vec![rule()],
        text: "Bash(make deploy)".into(),
        plain: String::new(),
    };
    w.record_rule("c1", &always, None, "cc_p_1", "Bash");
    std::fs::write(transcript(root, cwd), says("a1", "Seen.")).unwrap();
    assert!(w.poll_session("c1").await);
    w.save_now().await.unwrap();
    w.stop();
}

fn back(turn: Value, at: i64) -> Value {
    let mut turn = turn;
    turn["follow_chat_mode"] = json!(true);
    turn["handed_over_at"] = json!(at);
    turn
}

// Prevents: a chat that left while the worker was away, and gets the old
// transcript written into it, or comes back to the old session: without what was
// said meanwhile, and with what had been allowed for good.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_left_while_the_worker_was_away_is_let_go_of() {
    // It is with Codex as the worker starts, or was, and is back.
    for (harness, came) in [("acp-codex", None), (NS, Some(20))] {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = work(&root);
        let file_of = transcript(&root, &cwd);
        left_alone(&root, &cwd).await;

        let w = fake_worker(&root, &[]);
        runs_in(&w, harness, came);
        reply(
            &w,
            crate::cli::earlier::RENDER_FN,
            |_| json!({ "text": EARLIER }),
        );
        reply(
            &w,
            "approval::get-settings",
            |_| json!({ "settings": { "mode": "manual" } }),
        );
        w.load_state().await;
        assert!(allowed(&w), "the rule is there until somebody asks");
        let old = says("a1", "Seen.") + &says("a2", "Written alone.");
        std::fs::write(&file_of, old).unwrap();
        w.settle_owners().await;
        // One that is back lets go of the old session first.
        if harness == NS {
            eventually("it is this one's again", || w.is_ours("c1")).await;
        }
        w.poll_session("c1").await;
        w.notice("c1", "Something of the old session.").await;
        // Nothing else is known of a chat that is back until its turn.
        let ours = harness == NS;
        assert_eq!(w.is_ours("c1"), ours);
        assert_eq!(wrote(&w, "Something of the old session."), ours);
        assert!(!wrote(&w, "Written alone."), "{harness}");
        assert!(!allowed(&w), "{harness}");
        let stopped = || lines(&root.join("out/calls")).contains(&"stop 0b1c2d3e".to_string());
        eventually("the old session is stopped", stopped).await;

        // The fake gives every session the same id.
        std::fs::remove_file(&file_of).unwrap();
        let next = back(turn("t2", &cwd, "second", None), 20);
        assert_eq!(w.on_turn(next).await, json!({ "accepted": true }));
        let typed = root.join("out/typed");
        eventually("the second message", || file(&typed).contains("second")).await;
        assert_eq!(file(&typed).matches("Codex fixed it.").count(), 1);
        let starts = lines(&root.join("out/starts"));
        assert_eq!(starts.len(), 2, "{starts:?}");
        assert!(!starts[1].contains("--resume"), "{starts:?}");
        assert!(starts[1].contains("--permission-mode default"));

        // What was allowed before is asked about.
        let event = json!({ "hook_event_name": "PermissionRequest", "session_id": UUID,
            "cwd": cwd.to_string_lossy(), "tool_name": "Bash", "tool_use_id": "toolu_1",
            "tool_input": { "command": "make deploy" }, "permission_suggestions": [rule()] });
        w.mark_resumed();
        let hook = {
            let w = w.clone();
            let abort = crate::cli::hooks::Abort::default();
            tokio::spawn(async move { w.on_hook(event, abort).await })
        };
        let card = || calls(&w).iter().any(|(f, _)| f == "harness::ask::open");
        eventually("a card", card).await;
        hook.abort();
        w.stop();
    }
}

// Prevents: a chat that stayed and loses its session, its rules or its last lines
// at every start of the worker.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_stayed_goes_on() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let cwd = work(&root);
    left_alone(&root, &cwd).await;
    let w = fake_worker(&root, &[]);
    w.load_state().await;
    // Nobody says it yet.
    reply(&w, GET_FN, |_| json!({ "__error": "timeout: no answer" }));
    w.doubt_owners();
    assert!(!w.ask_owners().await);
    let old = says("a1", "Seen.") + &says("a2", "Written alone.");
    std::fs::write(transcript(&root, &cwd), old).unwrap();
    assert!(!w.poll_session("c1").await);
    let waits = {
        let w = w.clone();
        tokio::spawn(async move { w.notice("c1", "Still here.").await })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!wrote(&w, "Still here."));

    runs_in(&w, NS, None);
    assert!(w.ask_owners().await);
    waits.await.unwrap();
    assert!(wrote(&w, "Still here."));
    assert!(w.poll_session("c1").await);
    assert!(wrote(&w, "Written alone."));
    assert!(allowed(&w));
    assert!(w.with("c1", |s| s.bg.is_some()).unwrap());
    w.stop();
}

// Prevents: a second return taken for the first one, and a session that starts
// over with every turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_return_starts_over_once() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let cwd = work(&root);
    let typed = root.join("out/typed");
    let w = fake_worker(&root, &[]);
    for (id, at, starts) in [("t1", 10, 1), ("t2", 10, 1), ("t3", 20, 2), ("t4", 20, 2)] {
        let text = format!("message {id}");
        let came = back(turn(id, &cwd, &text, None), at);
        assert_eq!(w.on_turn(came).await, json!({ "accepted": true }), "{id}");
        eventually(&text, || file(&typed).contains(&text)).await;
        assert_eq!(lines(&root.join("out/starts")).len(), starts, "{id}");
    }
    w.stop();
}

// Prevents: an older harness that hands a chat over and never says that its mode
// counts, so that Claude Code runs it by a skip setting.
#[tokio::test]
async fn it_takes_no_chat_from_a_harness_that_does_not_say_the_mode() {
    let root = tempfile::tempdir().unwrap();
    let w = fake_worker(root.path(), &[]);
    for says_it in [false, true] {
        let described = w.describe(says_it).await;
        for way in ["switch_to", "switch_from"] {
            assert_eq!(described["capabilities"][way], says_it, "{way}");
        }
    }
}

// Prevents: one chat nobody answers for that holds up every other after a restart of
// the worker, so that the harness gives their messages up and sends them again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_nobody_answers_for_holds_up_no_other() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let cwd = work(&root);
    left_alone(&root, &cwd).await;
    let w = fake_worker(&root, &[]);
    w.world()
        .sessions
        .insert("c2".into(), Sess::new("c2", &cwd.to_string_lossy()));
    w.load_state().await;
    w.save_now().await.unwrap();
    let w = fake_worker(&root, &[]);
    reply(&w, GET_FN, |asked| match asked["session_id"] == "c1" {
        true => json!({ "__wait_ms": 60_000 }),
        false => json!({ "meta": { "harness": NS } }),
    });
    let started = Instant::now();
    let boot = {
        let w = w.clone();
        tokio::spawn(async move { w.boot().await })
    };
    w.wait_resumed().await;
    let mut turn = turn("t2", &cwd, "for the other chat", None);
    turn["session_id"] = json!("c2");
    assert_eq!(w.on_turn(turn).await, json!({ "accepted": true }));
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "the harness waits 10 s"
    );
    boot.await.unwrap().unwrap();
    let typed = root.join("out/typed");
    let arrived = || file(&typed).matches("for the other chat").count();
    eventually("its message", || arrived() > 0).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(arrived(), 1);
    assert_eq!(w.with("c1", |s| s.whose), Some(Whose::Unknown));
    // Nothing of the one in doubt was picked up.
    let asked = calls(&w);
    let mut picked = asked.iter().filter(|(f, _)| f == "harness::status");
    assert!(picked.all(|(_, asked)| asked["session_id"] != "c1"));
    w.stop();
}

// Prevents: an old Claude Code that goes on in the folder beside the new agent, and
// nobody but the log knows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_that_cannot_be_stopped_is_said_in_the_chat() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let cwd = work(&root);
    left_alone(&root, &cwd).await;
    std::fs::write(root.join("out/stop-fails"), "").unwrap();
    let w = fake_worker(&root, &[]);
    runs_in(&w, "acp-codex", None);
    w.load_state().await;
    w.settle_owners().await;
    let said = || wrote(&w, "To stop it: claude stop 0b1c2d3e");
    eventually("it is said", said).await;
    let tries = lines(&root.join("out/calls"));
    let tries = tries
        .iter()
        .filter(|call| call.starts_with("stop "))
        .count();
    assert_eq!(tries, STOPS);
    assert!(w.is_anothers("c1"));
    w.stop();
}
