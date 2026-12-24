//! The account a conversation's Claude Code runs on (harness-hub D390), the
//! words of a move that waits or is done (D391), what holds it (D392),
//! "Switch now" and the stop half of `set_default { now }` (D393, D394),
//! and a wake after a switch of the global account (D396): through the
//! real launch path, on [`Live`]'s Claude Code.

use super::*;
use crate::cli::in_use::KEY;
use crate::cli::surface::{StopHoldersRequest, SwitchNowRequest};
use crate::cli::switch::{STOP_AGENTS_KEYS, SwitchError};

const CHORD: &str = "\u{18}\u{b}";

/// What the worker wrote as `c1`'s account in use, in order.
fn in_use_writes(live: &Live) -> Vec<Value> {
    calls(&live.w)
        .into_iter()
        .filter(|(f, p)| f == crate::cli::in_use::PATCH_META_FN && p["session_id"] == "c1")
        .map(|(_, p)| {
            assert_eq!(p["touch"], false, "the list keeps its order: {p}");
            p["set"][KEY].clone()
        })
        .collect()
}

async fn written(live: &Live, account: &str) {
    eventually(
        &format!("{account} is written as the account in use"),
        || in_use_writes(live).last() == Some(&json!(account)),
    )
    .await;
}

fn notices(live: &Live) -> Vec<String> {
    crate::cli::worker::tests_support::notices(&live.w)
}

/// The notices since the first `skip` ones, without the terminal's line.
fn said_since(live: &Live, skip: usize) -> Vec<String> {
    notices(live)
        .into_iter()
        .skip(skip)
        .map(|n| match n.split_once(" To open the same terminal:") {
            Some((words, _)) => words.to_string(),
            None => n,
        })
        .collect()
}

fn pinned(live: &Live, turn_id: &str, text: &str, account: &str) -> Value {
    let mut turn = live.turn("c1", turn_id, text);
    turn["account"] = if account == "work" {
        json!({ "id": "work", "source": "global" })
    } else {
        json!({ "id": account, "source": "project" })
    };
    turn
}

/// A Live whose pinned accounts may run (the stream proxy on).
fn live() -> Live {
    let live = Live::new();
    live.w
        .stream_on
        .store(true, std::sync::atomic::Ordering::SeqCst);
    live
}

/// Turn `turn_id` typed into Claude Code (which starts or restarts for it
/// when it must).
async fn typed(live: &Live, turn: Value, text: &str) {
    let before = live.typed();
    assert_eq!(live.w.on_turn(turn).await, json!({ "accepted": true }));
    eventually("the message is typed", || {
        live.typed().len() > before.len() && live.typed().ends_with(&pasted(text))
    })
    .await;
}

/// The conversation's transcript, where its Claude Code runs now: what a
/// move carries to the next folder.
fn transcript_in(live: &Live, folder: &Path) {
    let uuid = live
        .w
        .with("c1", |s| s.claude_session_id.clone())
        .flatten()
        .unwrap();
    let file = folder
        .join("projects")
        .join(crate::cli::worker::slug_for(
            &live.root.join("work").to_string_lossy(),
        ))
        .join(format!("{uuid}.jsonl"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{}\n").unwrap();
}

fn slot(live: &Live) -> PathBuf {
    live.w.config.config_dir.clone()
}

fn personal(live: &Live) -> PathBuf {
    live.root.join("accounts/personal")
}

/// A sub-agent of `c1` that runs (its transcript just written).
fn sub_agent(live: &Live, agent: &str) {
    let transcript = live.root.join(format!("agent-{agent}.jsonl"));
    std::fs::write(&transcript, "{\"type\":\"user\"}\n").unwrap();
    let cid = format!("c1_{agent}");
    let mut child = crate::cli::sess::Sess::new(&cid, &live.root.join("work").to_string_lossy());
    child.parent = Some("c1".into());
    child.agent_id = Some(agent.into());
    child.ready = true;
    child.file = Some(transcript);
    live.w.world().sessions.insert(cid.clone(), child);
    live.w
        .with("c1", |s| s.children.push((agent.into(), cid.clone())));
}

fn sub_agent_ends(live: &Live, agent: &str) {
    live.w.with(&format!("c1_{agent}"), |c| c.done = true);
}

/// A background command of `c1` that runs, as the Chat names it.
fn command(live: &Live, id: &str, label: &str, kind: &str) {
    let item: crate::cli::background::Item = serde_json::from_value(json!({
        "id": id, "kind": kind, "n": 1, "tool_call_id": format!("toolu_{id}"),
        "transcript_session_id": "c1", "description": label, "state": "running",
        "started_at_ms": crate::cli::util::now_ms(), "rev": 1,
    }))
    .unwrap();
    live.w.with("c1", |s| s.background.items.push(item));
}

/// `c1` on the global account (Work), its first turn over, Claude Code
/// idle in the slot.
async fn on_work(live: &Live) {
    typed(
        live,
        live.turn("c1", "t1", "Fix the login page."),
        "Fix the login page.",
    )
    .await;
    live.w.end_turn("c1", "completed", json!({}), false).await;
    written(live, "global").await;
    transcript_in(live, &slot(live));
}

/// Claude Code's note that the task `task` ended, as the transcript has it.
fn task_note(task: &str, status: &str, summary: &str) -> Value {
    json!({ "type": "user", "message": { "role": "user", "content": format!(
        "<task-notification>\n<task-id>{task}</task-id>\n<status>{status}</status>\n<summary>{summary}</summary>\n</task-notification>"
    ) } })
}

/// A reply Claude Code wrote by itself, as the transcript has it.
fn reply(msg_id: &str, text: &str) -> Value {
    json!({ "type": "assistant", "uuid": format!("u_{msg_id}"), "message": {
        "id": msg_id, "role": "assistant", "model": "claude-opus-5-5",
        "content": [{ "type": "text", "text": text }], "stop_reason": "end_turn" } })
}

/// The wakes sent to the harness (`harness::send`), in order.
fn sent_wakes(live: &Live) -> Vec<Value> {
    calls(&live.w)
        .into_iter()
        .filter(|(f, _)| f == "harness::send")
        .map(|(_, p)| p)
        .collect()
}

/// Has the stand-in's terminal stop `c1`'s sub-agents as Claude Code does,
/// once its stop of them is typed twice.
fn sub_agents_stop_on_the_keys(live: &Live, agents: &[&str]) -> tokio::task::JoinHandle<()> {
    let (w, typed_file) = (live.w.clone(), live.root.join("out/typed"));
    let agents: Vec<String> = agents.iter().map(|a| format!("c1_{a}")).collect();
    tokio::spawn(async move {
        loop {
            if read(&typed_file).matches(CHORD).count() >= 2 {
                for agent in &agents {
                    w.with(agent, |c| c.done = true);
                }
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
}

fn switch(account: &str) -> SwitchNowRequest {
    serde_json::from_value(json!({
        "session_id": "c1",
        "account": if account == "work" {
            json!({ "id": "work", "source": "global" })
        } else {
            json!({ "id": account, "source": "session" })
        },
    }))
    .unwrap()
}

// Prevents: the first incident (harness-hub, 2026-12-20): a conversation's
// header named the account it was told to use while Claude Code still ran
// on the other one, its move held by a sub-agent. The metadata names the
// account it runs on, the Chat says what holds the move, and both change
// only when it moves.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_account_in_use_is_the_one_claude_code_runs_on_not_the_one_chosen() {
    let live = live();
    on_work(&live).await;
    sub_agent(&live, "a1");
    live.set("status", "busy");
    let before = notices(&live).len();
    typed(
        &live,
        pinned(&live, "t2", "Look again.", "personal"),
        "Look again.",
    )
    .await;
    assert_eq!(
        said_since(&live, before),
        ["Still on Work: it moves to Personal when 1 sub-agent finishes."]
    );
    assert_eq!(live.starts(), 1, "nothing restarted");
    assert_eq!(in_use_writes(&live), [json!("global")], "still on Work");
    live.w.end_turn("c1", "completed", json!({}), false).await;

    // The sub-agent ends; the next message finds Claude Code idle.
    sub_agent_ends(&live, "a1");
    live.set("status", "idle");
    let before = notices(&live).len();
    typed(
        &live,
        pinned(&live, "t3", "Ship it.", "personal"),
        "Ship it.",
    )
    .await;
    assert_eq!(live.starts(), 2);
    assert_eq!(
        live.w.with("c1", |s| s.config_dir.clone()).flatten(),
        Some(personal(&live))
    );
    written(&live, "personal").await;
    assert_eq!(said_since(&live, before), ["Now on Personal."]);
}

// Prevents: the second incident, on this worker's side: a conversation
// with only a background command left listed `busy` by Claude Code
// 2.1.353, which held its move to another account for as long as the
// command ran (D392: a command or a monitor alone never holds it).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_with_only_a_command_left_moves_with_the_next_message() {
    let live = live();
    on_work(&live).await;
    command(&live, "b1", "Wait for the review", "shell");
    // As Claude Code 2.1.353 lists it, and as its process records it.
    live.set("status", "busy");
    let record = slot(&live).join("sessions/7.json");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(
        &record,
        r#"{"pid":7,"sessionId":"0b1c2d3e-0000-4000-8000-000000000000","status":"shell"}"#,
    )
    .unwrap();
    // Its job says only the command runs.
    let job = slot(&live).join("jobs/fake1234/state.json");
    std::fs::create_dir_all(job.parent().unwrap()).unwrap();
    std::fs::write(
        &job,
        r#"{"state":"working","tempo":"idle","inFlight":{"tasks":1,"kinds":["local_bash"]}}"#,
    )
    .unwrap();
    let before = notices(&live).len();
    typed(
        &live,
        pinned(&live, "t2", "Ship it.", "personal"),
        "Ship it.",
    )
    .await;
    assert_eq!(live.starts(), 2, "moved at once");
    written(&live, "personal").await;
    assert_eq!(
        said_since(&live, before),
        ["Now on Personal. Ended with the move: 1 background command (Wait for the review)."]
    );

    // Any other word in the record, or none: at work, the move waits.
    for record_says in [Some("busy"), None] {
        let live = self::live();
        on_work(&live).await;
        live.set("status", "busy");
        let record = slot(&live).join("sessions/7.json");
        if let Some(status) = record_says {
            std::fs::create_dir_all(record.parent().unwrap()).unwrap();
            std::fs::write(
                &record,
                format!(r#"{{"pid":7,"sessionId":"0b1c2d3e-0000-4000-8000-000000000000","status":"{status}"}}"#),
            )
            .unwrap();
        }
        let before = notices(&live).len();
        typed(
            &live,
            pinned(&live, "t2", "Ship it.", "personal"),
            "Ship it.",
        )
        .await;
        assert_eq!(live.starts(), 1, "{record_says:?}");
        assert_eq!(in_use_writes(&live), [json!("global")]);
        assert_eq!(
            said_since(&live, before),
            ["Still on Work: it moves to Personal when its answer ends."]
        );
    }

    // A permission prompt holds it too, and says so.
    let live = self::live();
    on_work(&live).await;
    live.set("status", "waiting");
    live.set("waiting", "permission prompt");
    let before = notices(&live).len();
    typed(
        &live,
        pinned(&live, "t2", "Ship it.", "personal"),
        "Ship it.",
    )
    .await;
    assert_eq!(live.starts(), 1);
    assert_eq!(
        said_since(&live, before),
        ["Still on Work: it moves to Personal when you answer what Claude Code asks."]
    );
}

// Prevents: an older harness, which names no account in "Switch now",
// moving the conversation elsewhere than where its last turn asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn switch_now_with_no_account_named_goes_where_the_last_turn_asked() {
    let live = live();
    on_work(&live).await;
    sub_agent(&live, "a1");
    live.set("status", "busy");
    typed(
        &live,
        pinned(&live, "t2", "Look again.", "personal"),
        "Look again.",
    )
    .await;
    live.w.end_turn("c1", "completed", json!({}), false).await;
    sub_agent_ends(&live, "a1");
    let request: SwitchNowRequest = serde_json::from_value(json!({ "session_id": "c1" })).unwrap();
    let answer = live.w.switch_now(request).await.unwrap();
    assert_eq!(answer["state"], "moved");
    assert_eq!(answer["account"], "personal");
    // A conversation this worker never ran: nothing to stop or start.
    let request: SwitchNowRequest = serde_json::from_value(
        json!({ "session_id": "elsewhere", "account": { "id": "personal", "source": "session" } }),
    )
    .unwrap();
    assert_eq!(
        live.w.switch_now(request).await.unwrap()["state"],
        "unchanged"
    );
    assert_eq!(live.starts(), 2);
}

// Prevents: a move chosen several times while it waits going to an
// account chosen before the last, or restarting once per choice; and a
// choice back to the account in use restarting Claude Code, or leaving the
// Chat saying a move waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_last_choice_before_a_move_counts_and_one_back_drops_it() {
    let live = live();
    on_work(&live).await;
    sub_agent(&live, "a1");
    live.set("status", "busy");
    let before = notices(&live).len();
    // Personal, Personal again, back to Work, Personal: one move, to the
    // last.
    for (turn_id, account) in [
        ("t2", "personal"),
        ("t3", "personal"),
        ("t4", "work"),
        ("t5", "personal"),
    ] {
        typed(&live, pinned(&live, turn_id, turn_id, account), turn_id).await;
        live.w.end_turn("c1", "completed", json!({}), false).await;
    }
    assert_eq!(
        said_since(&live, before),
        [
            "Still on Work: it moves to Personal when 1 sub-agent finishes.",
            "Stays on Work.",
            "Still on Work: it moves to Personal when 1 sub-agent finishes.",
        ]
    );
    assert_eq!(live.starts(), 1);
    sub_agent_ends(&live, "a1");
    live.set("status", "idle");
    typed(
        &live,
        pinned(&live, "t6", "Ship it.", "personal"),
        "Ship it.",
    )
    .await;
    assert_eq!(live.starts(), 2, "one move");
    written(&live, "personal").await;

    // Back to the account in use while a move waits: nothing restarts, and
    // the Chat says it stays.
    let live = self::live();
    on_work(&live).await;
    sub_agent(&live, "a1");
    live.set("status", "busy");
    let before = notices(&live).len();
    typed(&live, pinned(&live, "t2", "Look.", "personal"), "Look.").await;
    live.w.end_turn("c1", "completed", json!({}), false).await;
    sub_agent_ends(&live, "a1");
    live.set("status", "idle");
    typed(&live, pinned(&live, "t3", "Ship it.", "work"), "Ship it.").await;
    assert_eq!(live.starts(), 1, "nothing restarted");
    assert_eq!(
        said_since(&live, before),
        [
            "Still on Work: it moves to Personal when 1 sub-agent finishes.",
            "Stays on Work.",
        ]
    );
    assert_eq!(in_use_writes(&live), [json!("global")]);
}

// Prevents: "Switch now" during an answer leaving the answer running on
// the old account, or the turn never ending for the harness: it ends as
// the person's Stop ends it, Claude Code starts on the account idle, and
// the answer says what stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn switch_now_during_an_answer_stops_it_and_starts_claude_code_on_the_account() {
    let live = live();
    on_work(&live).await;
    typed(&live, live.turn("c1", "t2", "Look again."), "Look again.").await;
    live.set("status", "busy");
    let before = notices(&live).len();
    let answer = live.w.switch_now(switch("personal")).await.unwrap();
    assert_eq!(
        answer,
        json!({ "state": "moved", "account": "personal",
            "stopped": { "answer": true, "sub_agents": 0, "commands": 0 } })
    );
    assert!(
        live.typed()
            .replace("\u{1b}[200~", "")
            .replace("\u{1b}[201~", "")
            .contains('\u{1b}'),
        "Escape, as the Stop"
    );
    assert!(
        live.reports()
            .contains(&("t2".to_string(), "cancelled".to_string())),
        "{:?}",
        live.reports()
    );
    assert_eq!(live.starts(), 2);
    assert_eq!(
        live.w.with("c1", |s| s.config_dir.clone()).flatten(),
        Some(personal(&live))
    );
    written(&live, "personal").await;
    assert_eq!(
        said_since(&live, before),
        ["Now on Personal. Ended with the move: its answer."]
    );
    // Idle: nothing typed into the new Claude Code.
    assert!(!live.typed().ends_with(&pasted(RETRY_PROMPT)));
    assert!(live.w.with("c1", |s| s.turn.is_none()).unwrap());
    // The next message goes to it as it is.
    live.set("status", "idle");
    typed(
        &live,
        pinned(&live, "t3", "Ship it.", "personal"),
        "Ship it.",
    )
    .await;
    assert_eq!(live.starts(), 2);
}

// Prevents: "Switch now" with sub-agents running stopping only Claude
// Code, which starts them again by itself at the resume (measured on
// 2.1.348 and 2.1.353), on the new account: they are stopped with Claude
// Code's own keys first; background commands end with Claude Code.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn switch_now_stops_the_sub_agents_with_claude_codes_keys_and_names_what_ended() {
    let live = live();
    on_work(&live).await;
    sub_agent(&live, "a1");
    command(&live, "b1", "Wait for the review", "shell");
    command(&live, "m1", "Watch CI", "monitor");
    live.set("status", "busy");
    // Claude Code stops the sub-agent once its keys come twice.
    let (w, typed_file) = (live.w.clone(), live.root.join("out/typed"));
    let watcher = tokio::spawn(async move {
        loop {
            if read(&typed_file).matches(CHORD).count() >= 2 {
                w.with("c1_a1", |c| c.done = true);
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    });
    let before = notices(&live).len();
    let answer = live.w.switch_now(switch("personal")).await.unwrap();
    watcher.abort();
    assert_eq!(
        answer["stopped"],
        json!({ "answer": false, "sub_agents": 1, "commands": 2 })
    );
    assert_eq!(STOP_AGENTS_KEYS, CHORD.as_bytes());
    assert_eq!(live.typed().matches(CHORD).count(), 2, "pressed twice");
    assert_eq!(live.starts(), 2);
    assert_eq!(
        said_since(&live, before),
        [
            "Now on Personal. Ended with the move: 1 sub-agent, 1 background command (Wait for the review) and 1 monitor (Watch CI)."
        ]
    );
    // What Claude Code wrote of the stop opened no turn.
    assert!(
        !calls(&live.w).iter().any(|(f, _)| f == "harness::send"),
        "no wake"
    );
}

// Prevents: "Switch now" on an idle conversation, or one already on the
// account, stopping more than it must; one to an account that cannot take
// it (signed out, unknown, a switch or sign-in under way) stopping
// anything at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn switch_now_checks_the_account_first_and_moves_only_when_it_must() {
    // Idle: moved, nothing to stop.
    let live = live();
    on_work(&live).await;
    let before = notices(&live).len();
    assert_eq!(
        live.w.switch_now(switch("personal")).await.unwrap(),
        json!({ "state": "moved", "account": "personal",
            "stopped": { "answer": false, "sub_agents": 0, "commands": 0 } })
    );
    assert_eq!(said_since(&live, before), ["Now on Personal."]);
    assert!(!live.typed().contains(CHORD));
    // Already there: unchanged, nothing stopped or started.
    assert_eq!(
        live.w.switch_now(switch("personal")).await.unwrap()["state"],
        "unchanged"
    );
    assert_eq!(live.starts(), 2);

    // Signed out, or unknown: refused, and the answer under way goes on.
    let live = Live::with(listing_of(Some("work"), &["work"]), During::default());
    live.w
        .stream_on
        .store(true, std::sync::atomic::Ordering::SeqCst);
    on_work(&live).await;
    typed(&live, live.turn("c1", "t2", "Look again."), "Look again.").await;
    for (account, code) in [("personal", "not_signed_in"), ("gone", "unknown_target")] {
        let error = live.w.switch_now(switch(account)).await.unwrap_err();
        assert_eq!(error.code(), code, "{error:?}");
    }
    assert!(!live.exists("stopped"), "Claude Code still runs");
    assert!(
        !live.reports().iter().any(|(t, _)| t == "t2"),
        "the answer goes on: {:?}",
        live.reports()
    );
    assert!(
        live.w
            .with("c1", |s| s.turn.as_ref().map(|t| t.id.clone()))
            .flatten()
            == Some("t2".into())
    );
    assert_eq!(live.starts(), 1);
    // As the harness reads it: one object with its code.
    let wire = SwitchError::NotSignedIn("Personal is signed out.".into()).into_error();
    let text = wire.to_string();
    let object: Value =
        serde_json::from_str(&text[text.find('{').unwrap()..=text.rfind('}').unwrap()]).unwrap();
    assert_eq!(object["code"], "not_signed_in");
    assert!(
        SwitchError::Busy("x".into())
            .into_error()
            .to_string()
            .contains("\"retry\":true")
    );
}

// Prevents: two "Switch now" at once (two clients, a double tap) stopping
// and starting Claude Code twice: one move, the same answer twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_switches_at_once_make_one_move() {
    let live = live();
    on_work(&live).await;
    live.set("hold_stop", "");
    let (a, b) = (live.w.clone(), live.w.clone());
    let first = tokio::spawn(async move { a.switch_now(switch("personal")).await });
    eventually("Claude Code stops", || live.exists("stopping")).await;
    let second = tokio::spawn(async move { b.switch_now(switch("personal")).await });
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    live.set("go_stop", "");
    let (first, second) = (
        first.await.unwrap().unwrap(),
        second.await.unwrap().unwrap(),
    );
    assert_eq!(first, second);
    assert_eq!(first["state"], "moved");
    assert_eq!(live.starts(), 2, "one start");
    assert_eq!(
        in_use_writes(&live)
            .iter()
            .filter(|v| *v == "personal")
            .count(),
        1
    );
}

// Prevents: a "Switch now" whose start on the account fails leaving the
// conversation unable to go on: it says so, and the next message starts
// Claude Code there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_whose_start_fails_goes_on_with_the_next_message() {
    let live = live();
    on_work(&live).await;
    live.set("fail_start", "9");
    let error = live.w.switch_now(switch("personal")).await.unwrap_err();
    assert_eq!(error.code(), "failed");
    let SwitchError::Failed { message, .. } = &error else {
        unreachable!()
    };
    assert!(
        message.contains("The conversation is on Personal now: your next message starts it there."),
        "{message}"
    );
    assert_eq!(
        in_use_writes(&live),
        [json!("global")],
        "it never ran there"
    );
    live.set("fail_start", "0");
    typed(
        &live,
        pinned(&live, "t2", "Ship it.", "personal"),
        "Ship it.",
    )
    .await;
    assert_eq!(
        live.w.with("c1", |s| s.config_dir.clone()).flatten(),
        Some(personal(&live))
    );
    written(&live, "personal").await;
}

// Prevents: "Switch now" answering `moved` (and keeping that answer for
// the next one) while Claude Code still runs where it was: its stop did
// not take, and the start kept the Claude Code at work there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_whose_claude_code_runs_on_where_it_was_is_no_move() {
    let live = live();
    on_work(&live).await;
    live.set("stop_keeps", "");
    live.set("status", "busy");
    let error = live.w.switch_now(switch("personal")).await.unwrap_err();
    let SwitchError::Busy(message) = &error else {
        panic!("{error:?}")
    };
    assert_eq!(
        message,
        "Claude Code is still at work on Work, so the conversation moves to Personal when it is done. Try again in a moment."
    );
    assert!(error.into_error().to_string().contains("\"retry\":true"));
    assert_eq!(live.starts(), 1, "nothing started");
    assert_eq!(live.w.with("c1", |s| s.config_dir.clone()).flatten(), None);
    assert_eq!(in_use_writes(&live), [json!("global")]);
    assert!(live.w.with("c1", |s| s.last_switch.is_none()).unwrap());
    // Idle, and stopped for real: the next one moves.
    std::fs::remove_file(live.root.join("out/stop_keeps")).unwrap();
    live.set("status", "idle");
    assert_eq!(
        live.w.switch_now(switch("personal")).await.unwrap()["state"],
        "moved"
    );
    assert_eq!(live.starts(), 2);
    written(&live, "personal").await;
}

// Prevents: a second "Switch now" after a start on the account that
// failed (the conversation's folder moved there already) answering
// `unchanged` with Claude Code stopped: it starts Claude Code there, idle.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn switch_now_again_after_a_start_that_failed_starts_claude_code_there() {
    let live = live();
    on_work(&live).await;
    live.set("fail_start", "9");
    let error = live.w.switch_now(switch("personal")).await.unwrap_err();
    assert_eq!(error.code(), "failed");
    assert_eq!(
        live.w.with("c1", |s| s.config_dir.clone()).flatten(),
        Some(personal(&live)),
        "its folder moved before the start"
    );
    live.set("fail_start", "0");
    let starts = live.starts();
    let again = live.w.switch_now(switch("personal")).await.unwrap();
    assert_eq!(again["state"], "moved", "{again}");
    assert_eq!(live.starts(), starts + 1);
    written(&live, "personal").await;
    // It runs there now: one more is no move.
    assert_eq!(
        live.w.switch_now(switch("personal")).await.unwrap()["state"],
        "unchanged"
    );
    assert_eq!(live.starts(), starts + 1);
}

// Prevents: a "Switch now" that stops Claude Code before the account it
// chose is on disk: a worker that restarted after that stop would not
// start it on the account. A write that fails stops nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_whose_choice_cannot_be_saved_stops_nothing() {
    let live = live();
    on_work(&live).await;
    typed(&live, live.turn("c1", "t2", "Look again."), "Look again.").await;
    live.set("status", "busy");
    let blocked = live.w.config.state_file().with_extension("json.tmp");
    std::fs::create_dir_all(&blocked).unwrap();
    let typed_before = live.typed();
    let error = live.w.switch_now(switch("personal")).await.unwrap_err();
    let SwitchError::Failed { message, retry } = &error else {
        panic!("{error:?}")
    };
    assert!(*retry);
    assert!(message.ends_with("nothing was stopped."), "{message}");
    assert!(!live.exists("stopped"), "Claude Code runs on");
    assert_eq!(live.typed(), typed_before, "its answer goes on");
    assert!(live.w.with("c1", |s| s.turn.is_some()).unwrap());
    assert_eq!(
        live.w
            .with("c1", |s| s.account.clone().map(|a| a.id))
            .flatten()
            .as_deref(),
        Some("work")
    );
    assert!(live.w.with("c1", |s| s.switch_to.is_none()).unwrap());
    assert_eq!(live.starts(), 1);
    std::fs::remove_dir(&blocked).unwrap();
}

// Prevents: a "Switch now" whose start a message's turn took over (it came
// during the stop) answering `moved` with Claude Code not running on the
// account: it is a move once Claude Code is seen running there, else busy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_whose_start_a_message_took_over_is_a_move_only_once_it_runs() {
    let live = live();
    on_work(&live).await;
    live.set("hold_stop", "");
    let a = live.w.clone();
    let switching = tokio::spawn(async move { a.switch_now(switch("personal")).await });
    eventually("Claude Code stops", || live.exists("stopping")).await;
    // A message's turn comes, and waits for the launch.
    live.w.with("c1", |s| {
        s.turn = Some(crate::cli::sess::Turn::new(
            "t2",
            crate::cli::util::now_ms(),
        ))
    });
    live.set("go_stop", "");
    let error = switching.await.unwrap().unwrap_err();
    let SwitchError::Busy(message) = &error else {
        panic!("{error:?}")
    };
    assert!(
        message.starts_with("A message to the conversation starts Claude Code on the account now"),
        "{message}"
    );
    assert!(error.into_error().to_string().contains("\"retry\":true"));
    assert_eq!(live.starts(), 1, "nothing runs on the account yet");
}

// Prevents: a "Switch now" that stops Claude Code although a sub-agent did
// not say it stopped (it would start again with Claude Code, or be lost):
// nothing more stops, and the answer says what did; "stop what holds the
// switch" does not count that sub-agent as stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_agent_that_does_not_stop_holds_the_switch() {
    let live = live();
    on_work(&live).await;
    sub_agent(&live, "a1");
    command(&live, "b1", "Wait for the review", "shell");
    live.set("status", "busy");
    let error = live.w.switch_now(switch("personal")).await.unwrap_err();
    let SwitchError::Failed { message, retry } = &error else {
        panic!("{error:?}")
    };
    assert!(*retry);
    assert_eq!(
        message,
        "1 of its sub-agents did not stop, so Claude Code was not stopped and the conversation did not move to Personal: it stays on its account. Nothing was stopped."
    );
    assert_eq!(
        live.typed().matches(CHORD).count(),
        2,
        "its keys were typed"
    );
    assert!(!live.exists("stopped"), "Claude Code runs on");
    assert_eq!(live.starts(), 1);
    assert_eq!(
        live.w
            .with("c1", |s| s.account.clone().map(|a| a.id))
            .flatten()
            .as_deref(),
        Some("work")
    );
    assert!(live.w.with("c1", |s| s.switch_to.is_none()).unwrap());
    // What goes on is not the stop's: its later end opens its turn.
    let note = |task: &str| {
        format!(
            "<task-notification>\n<task-id>{task}</task-id>\n<status>completed</status>\n<summary>Background command \"Wait for the review\" completed (exit code 0)</summary>\n</task-notification>"
        )
    };
    assert!(
        !live.w.stop_caused("c1", &note("b1")),
        "the command goes on"
    );
    assert!(
        !live.w.stop_caused("c1", &note("a1")),
        "the sub-agent goes on"
    );
    // On Personal's folder, as the default account's switch finds it.
    let live = on_personal().await;
    sub_agent(&live, "a1");
    live.set("status", "busy");
    assert_eq!(
        live.w
            .stop_holders(StopHoldersRequest {
                account: "personal".into(),
                conversations: vec!["c1".into()],
            })
            .await
            .unwrap(),
        json!({ "conversations": [] }),
        "not stopped"
    );
    assert_eq!(
        live.typed().matches(CHORD).count(),
        2,
        "its keys were typed"
    );
}

/// `c1` pinned to Personal, its first turn over, Claude Code idle in
/// Personal's folder.
async fn on_personal() -> Live {
    let live = live();
    typed(
        &live,
        pinned(&live, "t1", "Fix the login page.", "personal"),
        "Fix the login page.",
    )
    .await;
    live.w.end_turn("c1", "completed", json!({}), false).await;
    assert_eq!(
        live.w.with("c1", |s| s.config_dir.clone()).flatten(),
        Some(personal(&live))
    );
    live
}

// Prevents: "stop what holds the switch", which leaves Claude Code and its
// background commands running, taking a command's later end for its own
// note (no turn would open for it); and what Claude Code writes counted as
// the stop's when its terminal could not be opened (no key went in).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_holders_owns_only_what_it_stopped() {
    let live = on_personal().await;
    sub_agent(&live, "a1");
    command(&live, "b1", "Wait for the review", "shell");
    live.set("status", "busy");
    let watcher = sub_agents_stop_on_the_keys(&live, &["a1"]);
    let answer = live
        .w
        .stop_holders(StopHoldersRequest {
            account: "personal".into(),
            conversations: vec!["c1".into()],
        })
        .await
        .unwrap();
    watcher.abort();
    assert_eq!(
        answer["conversations"][0]["stopped"],
        json!({ "answer": false, "sub_agents": 1, "commands": 0 })
    );
    let note = "<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n<summary>Background command \"Wait for the review\" completed (exit code 0)</summary>\n</task-notification>";
    assert!(!live.w.stop_caused("c1", note), "its end is its own");
    // A terminal that does not open: nothing Claude Code writes is the stop's.
    eventually("the stop is over", || {
        live.w.with("c1", |s| s.switching == 0 && !s.stop_output) == Some(true)
    })
    .await;
    sub_agent(&live, "a2");
    live.set("no_attach", "");
    live.w.set_pane("c1", None);
    let answer = live
        .w
        .stop_holders(StopHoldersRequest {
            account: "personal".into(),
            conversations: vec!["c1".into()],
        })
        .await
        .unwrap();
    let stop_output = live.w.with("c1", |s| s.stop_output).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(
        live.root.join("claude"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    assert!(!live.exists("no_attach"), "the listing ran");
    assert_eq!(answer, json!({ "conversations": [] }));
    assert!(!stop_output);
}

// Prevents: a "Switch now" that waited for another one stopping Claude
// Code for an account signed out meanwhile: it checks the account again
// once its turn comes, and stops nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_that_waited_checks_the_account_again() {
    let listing = listing_of(Some("work"), &["personal", "work"]);
    let live = Live::with(listing.clone(), During::default());
    live.w
        .stream_on
        .store(true, std::sync::atomic::Ordering::SeqCst);
    on_work(&live).await;
    live.set("hold_stop", "");
    let a = live.w.clone();
    let first = tokio::spawn(async move { a.switch_now(switch("personal")).await });
    eventually("Claude Code stops", || live.exists("stopping")).await;
    // One back to Work waits for it; Work is signed out meanwhile.
    let b = live.w.clone();
    let second = tokio::spawn(async move { b.switch_now(switch("work")).await });
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    *listing.lock().unwrap() = Some((Some("work"), vec!["personal"]));
    live.set("go_stop", "");
    assert_eq!(first.await.unwrap().unwrap()["state"], "moved");
    let error = second.await.unwrap().unwrap_err();
    assert_eq!(error.code(), "not_signed_in", "{error:?}");
    assert_eq!(
        live.starts(),
        2,
        "the second one stopped and started nothing"
    );
    assert_eq!(
        live.w.with("c1", |s| s.config_dir.clone()).flatten(),
        Some(personal(&live))
    );
}

// Prevents: a "Switch now" whose account is signed out while Claude Code
// stops (after its checks) told as a move, or leaving the conversation on
// that account as if it had moved: it is refused (`not_signed_in`), the
// conversation names the account it ran on, and a message pinned to the
// account once it is signed in again starts Claude Code there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_account_signed_out_during_the_stop_fails_the_switch() {
    let listing = listing_of(Some("work"), &["personal", "work"]);
    let live = Live::with(listing.clone(), During::default());
    live.w
        .stream_on
        .store(true, std::sync::atomic::Ordering::SeqCst);
    on_work(&live).await;
    live.set("hold_stop", "");
    let a = live.w.clone();
    let switching = tokio::spawn(async move { a.switch_now(switch("personal")).await });
    eventually("Claude Code stops", || live.exists("stopping")).await;
    *listing.lock().unwrap() = Some((Some("work"), vec!["work"]));
    live.set("go_stop", "");
    let error = switching.await.unwrap().unwrap_err();
    let SwitchError::NotSignedIn(message) = &error else {
        panic!("{error:?}")
    };
    assert_eq!(
        message,
        "Personal was signed out before Claude Code started there. Claude Code is stopped, and the conversation stays on its account: your next message starts Claude Code there again."
    );
    assert_eq!(live.starts(), 1, "nothing started on a signed-out account");
    assert_eq!(in_use_writes(&live), [json!("global")]);
    assert_eq!(
        live.w
            .with("c1", |s| s.account.clone().map(|a| a.id))
            .flatten()
            .as_deref(),
        Some("work"),
        "where it ran, not the account it did not move to"
    );
    assert!(
        live.w
            .with("c1", |s| s.switch_to.is_none() && s.last_switch.is_none())
            .unwrap()
    );
    *listing.lock().unwrap() = Some((Some("work"), vec!["personal", "work"]));
    typed(
        &live,
        pinned(&live, "t2", "Ship it.", "personal"),
        "Ship it.",
    )
    .await;
    assert_eq!(
        live.w.with("c1", |s| s.config_dir.clone()).flatten(),
        Some(personal(&live))
    );
}

// Prevents: a "Switch now" whose stop of Claude Code fails moving the
// conversation's account anyway, or leaving it switching for good: it
// stays on its account, says what it stopped, and the next message goes
// to the Claude Code that still runs there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_whose_stop_fails_leaves_the_conversation_where_it_was() {
    let live = live();
    on_work(&live).await;
    typed(&live, live.turn("c1", "t2", "Look again."), "Look again.").await;
    live.set("status", "busy");
    live.set("fail_stop", "");
    let error = live.w.switch_now(switch("personal")).await.unwrap_err();
    let SwitchError::Failed { message, retry } = &error else {
        panic!("{error:?}")
    };
    assert!(*retry);
    assert!(
        message.contains("so the conversation did not move to Personal: it stays on its account."),
        "{message}"
    );
    assert!(
        message.ends_with(" Stopped before that: its answer."),
        "{message}"
    );
    assert_eq!(
        live.w
            .with("c1", |s| s.account.clone().map(|a| a.id))
            .flatten()
            .as_deref(),
        Some("work")
    );
    assert!(
        live.w
            .with("c1", |s| s.switch_to.is_none() && s.last_switch.is_none())
            .unwrap()
    );
    assert_eq!(live.starts(), 1);
    assert_eq!(in_use_writes(&live), [json!("global")]);
    eventually("the switch is over", || {
        live.w.with("c1", |s| s.switching == 0) == Some(true)
    })
    .await;
    std::fs::remove_file(live.root.join("out/fail_stop")).unwrap();
    live.set("status", "idle");
    typed(&live, live.turn("c1", "t3", "Ship it."), "Ship it.").await;
    assert_eq!(live.starts(), 1, "it went to the Claude Code on Work");
}

// Prevents: every wake dropped while a "Switch now" ran (a command that
// ended by itself then never reached the Chat), and, the other way, the
// end of the sub-agents the switch stopped opening a turn of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wake_during_a_switch_opens_once_it_ends_but_the_stops_own_notes_do_not() {
    let live = live();
    on_work(&live).await;
    sub_agent(&live, "a1");
    live.set("status", "busy");
    let (w, typed_file) = (live.w.clone(), live.root.join("out/typed"));
    let watcher = tokio::spawn(async move {
        loop {
            if read(&typed_file).matches(CHORD).count() >= 2 {
                w.with("c1_a1", |c| c.done = true);
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    });
    live.set("hold_stop", "");
    let a = live.w.clone();
    let switching = tokio::spawn(async move { a.switch_now(switch("personal")).await });
    eventually("Claude Code stops", || live.exists("stopping")).await;
    watcher.abort();
    let note = |task: &str, status: &str, summary: &str| {
        json!({ "type": "user", "message": { "role": "user", "content": format!(
            "<task-notification>\n<task-id>{task}</task-id>\n<status>{status}</status>\n<summary>{summary}</summary>\n</task-notification>"
        ) } })
    };
    let sends = |live: &Live| {
        calls(&live.w)
            .into_iter()
            .filter(|(f, _)| f == "harness::send")
            .map(|(_, p)| p)
            .collect::<Vec<_>>()
    };
    live.w
        .on_user(
            "c1",
            &note("a1", "killed", "Agent \"Look around\" was stopped"),
        )
        .await;
    live.w
        .on_user(
            "c1",
            &note(
                "bk2y7q1zd",
                "completed",
                "Background command \"Build\" completed (exit code 0)",
            ),
        )
        .await;
    // What Claude Code tells its model of the sub-agents it stopped: the
    // stop's own output.
    live.w
        .on_assistant("c1", &reply("m_stopped", "The agent was stopped."))
        .await;
    assert!(sends(&live).is_empty(), "nothing opens during the switch");
    live.set("go_stop", "");
    assert_eq!(switching.await.unwrap().unwrap()["state"], "moved");
    eventually("the command's end wakes the conversation", || {
        !sends(&live).is_empty()
    })
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let sent = sends(&live);
    assert_eq!(sent.len(), 1, "the sub-agent's end opened none: {sent:?}");
    let text = sent[0]["message"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Build"), "{sent:?}");
    assert!(
        !text.contains("went on by itself"),
        "the stop's own output is no reason: {text}"
    );
}

// Prevents: output Claude Code writes by itself during a "Switch now" that
// typed nothing into it (no answer, no sub-agent to stop) dropped as the
// stop's own: that wake never reached the Chat. Every reason that came
// meanwhile opens the turn, not only the first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn output_during_a_switch_that_typed_nothing_opens_its_turn_after_it() {
    let live = live();
    on_work(&live).await;
    live.set("hold_stop", "");
    let a = live.w.clone();
    let switching = tokio::spawn(async move { a.switch_now(switch("personal")).await });
    eventually("Claude Code stops", || live.exists("stopping")).await;
    live.w
        .on_user(
            "c1",
            &task_note(
                "bk2y7q1zd",
                "completed",
                "Background command \"Build\" completed (exit code 0)",
            ),
        )
        .await;
    live.w
        .on_assistant("c1", &reply("m_late", "The build passed."))
        .await;
    assert!(
        sent_wakes(&live).is_empty(),
        "nothing opens during the switch"
    );
    live.set("go_stop", "");
    let answer = switching.await.unwrap().unwrap();
    assert_eq!(answer["state"], "moved");
    assert_eq!(
        answer["stopped"],
        json!({ "answer": false, "sub_agents": 0, "commands": 0 })
    );
    eventually("the wakes open a turn", || !sent_wakes(&live).is_empty()).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let sent = sent_wakes(&live);
    assert_eq!(sent.len(), 1, "one turn: {sent:?}");
    let text = sent[0]["message"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Build"), "{text}");
    assert!(
        text.contains("Claude Code went on by itself in the terminal."),
        "{text}"
    );
}

// Prevents: the end of a sub-agent a switch stopped, told after the switch
// ended (Claude Code writes it late), opening a turn of its own: it stays
// the stop's until it is told, or STOP_TASKS_MS after the stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_sub_agents_late_end_opens_no_turn() {
    let live = live();
    on_work(&live).await;
    sub_agent(&live, "a1");
    live.set("status", "busy");
    let watcher = sub_agents_stop_on_the_keys(&live, &["a1"]);
    let answer = live.w.switch_now(switch("personal")).await.unwrap();
    watcher.abort();
    assert_eq!(answer["stopped"]["sub_agents"], 1, "{answer}");
    eventually("the switch is over", || {
        live.w.with("c1", |s| s.switching == 0) == Some(true)
    })
    .await;
    live.set("status", "idle");
    live.w
        .on_user(
            "c1",
            &task_note("a1", "killed", "Agent \"Look around\" was stopped"),
        )
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(sent_wakes(&live).is_empty(), "{:?}", sent_wakes(&live));
    // Another task's end wakes it, as ever.
    live.w
        .on_user(
            "c1",
            &task_note(
                "bk2y7q1zd",
                "completed",
                "Background command \"Build\" completed (exit code 0)",
            ),
        )
        .await;
    eventually("the command's end wakes the conversation", || {
        sent_wakes(&live).len() == 1
    })
    .await;
}

// Prevents: a "Switch now" that stops the answer and only then finds
// Claude Code's daemon down (its stop fails): what can be seen to fail is
// checked right before the stop, under the launch lock, and nothing stops.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_daemon_down_before_the_stop_stops_nothing() {
    let live = live();
    on_work(&live).await;
    typed(&live, live.turn("c1", "t2", "Look again."), "Look again.").await;
    live.set("status", "busy");
    let launching = live.w.with("c1", |s| s.launching.clone()).unwrap();
    let launch = launching.lock().await;
    let a = live.w.clone();
    let switching = tokio::spawn(async move { a.switch_now(switch("personal")).await });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    // The daemon goes down while the switch waits for the launch.
    live.set("fail_agents", "");
    live.set("fail_stop", "");
    drop(launch);
    let error = switching.await.unwrap().unwrap_err();
    let SwitchError::Failed { message, retry } = &error else {
        panic!("{error:?}")
    };
    assert!(*retry);
    assert!(message.ends_with("; nothing was stopped."), "{message}");
    assert!(
        !live
            .typed()
            .replace("\u{1b}[200~", "")
            .replace("\u{1b}[201~", "")
            .contains('\u{1b}'),
        "no Escape: its answer goes on"
    );
    assert!(
        !live
            .reports()
            .contains(&("t2".to_string(), "cancelled".to_string())),
        "{:?}",
        live.reports()
    );
    assert_eq!(
        live.w
            .with("c1", |s| s.account.clone().map(|a| a.id))
            .flatten()
            .as_deref(),
        Some("work")
    );
    assert!(live.w.with("c1", |s| s.switch_to.is_none()).unwrap());
}

// Prevents: a "Switch now" that waited for a launch under way stopping
// Claude Code for an account signed out meanwhile: the account is checked
// again under the launch lock, right before the stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_account_is_checked_again_right_before_the_stop() {
    let listing = listing_of(Some("work"), &["personal", "work"]);
    let live = Live::with(listing.clone(), During::default());
    live.w
        .stream_on
        .store(true, std::sync::atomic::Ordering::SeqCst);
    on_work(&live).await;
    let launching = live.w.with("c1", |s| s.launching.clone()).unwrap();
    let launch = launching.lock().await;
    let a = live.w.clone();
    let switching = tokio::spawn(async move { a.switch_now(switch("personal")).await });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    *listing.lock().unwrap() = Some((Some("work"), vec!["work"]));
    drop(launch);
    let error = switching.await.unwrap().unwrap_err();
    assert_eq!(error.code(), "not_signed_in", "{error:?}");
    assert!(!live.exists("stopped"), "Claude Code was not stopped");
    assert_eq!(live.starts(), 1);
    assert!(live.w.with("c1", |s| s.switch_to.is_none()).unwrap());
    assert_eq!(in_use_writes(&live), [json!("global")]);
}

// Prevents: the "Switch now" confirmation (harness-hub D395) unable to say
// what a move would stop: each conversation's row counts its sub-agents
// and background commands that run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_sessions_list_counts_what_a_move_would_stop() {
    let live = live();
    on_work(&live).await;
    sub_agent(&live, "a1");
    command(&live, "b1", "Wait for the review", "shell");
    command(&live, "m1", "Watch CI", "monitor");
    let row = live.w.sessions_list()["sessions"][0].clone();
    assert_eq!(row["session_id"], "c1");
    assert_eq!(row["background_id"], "fake1234");
    assert_eq!(
        (row["sub_agents"].clone(), row["commands"].clone()),
        (json!(1), json!(2))
    );
    sub_agent_ends(&live, "a1");
    assert_eq!(live.w.sessions_list()["sessions"][0]["sub_agents"], 0);
}

// Prevents: the stop half of `set_default { now }` stopping what holds a
// switch in a conversation a "Switch now" moves at the same time: it waits
// for that one, then looks again where the conversation runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_holders_waits_for_a_switch_now_of_the_same_conversation() {
    let live = live();
    on_work(&live).await;
    assert_eq!(
        live.w.switch_now(switch("personal")).await.unwrap()["state"],
        "moved"
    );
    live.set("hold", "");
    let a = live.w.clone();
    let back = tokio::spawn(async move { a.switch_now(switch("work")).await });
    eventually("the switch asks Claude Code's daemon", || {
        live.exists("held")
    })
    .await;
    let b = live.w.clone();
    let holders = tokio::spawn(async move {
        b.stop_holders(StopHoldersRequest {
            account: "personal".into(),
            conversations: vec!["c1".into()],
        })
        .await
    });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!holders.is_finished(), "it waits for the Switch now");
    live.set("go", "");
    assert_eq!(back.await.unwrap().unwrap()["state"], "moved");
    assert_eq!(
        holders.await.unwrap().unwrap(),
        json!({ "conversations": [] }),
        "the conversation is in the slot now"
    );
}

// Prevents: a worker that restarts between a "Switch now"'s stop and its
// start leaving the conversation stopped: its start finishes it, idle, on
// the account chosen.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_left_half_done_by_a_restart_finishes_at_the_next_start() {
    finishes_a_switch(false).await;
}

// Prevents: the same start given up because a turn the last run left behind
// ends while it is under way: that turn never asked for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_left_half_done_finishes_though_a_turn_left_behind_ends() {
    finishes_a_switch(true).await;
}

async fn finishes_a_switch(turn_left: bool) {
    let live = live();
    on_work(&live).await;
    // As the last run left it: Claude Code stopped for the move, the
    // account chosen saved.
    live.w.with("c1", |s| {
        s.switch_to = Some(SessAccount {
            id: "personal".into(),
            source: "session".into(),
        })
    });
    live.w.save_state();
    live.w.flush_state().await;
    live.w.set_pane("c1", None);
    live.set("stopped", "");
    live.set("ended_listed", "");
    let again = {
        let mut config = live.w.config.clone();
        config.state_dir = live.w.config.state_dir.clone();
        Worker::with_accounts(
            iii_sdk::IIIClient::new("ws://127.0.0.1:9"),
            config,
            Arc::new(TmuxAccounts::new(live.tmux.clone())),
        )
    };
    record_calls(&again);
    again
        .stream_on
        .store(true, std::sync::atomic::Ordering::SeqCst);
    again.load_state().await;
    assert!(again.with("c1", |s| s.switch_to.is_some()).unwrap());
    live.set("hold_start", "");
    if turn_left {
        again.with("c1", |s| {
            let mut turn = crate::cli::sess::Turn::new("t1", crate::cli::util::now_ms());
            turn.left = true;
            s.turn = Some(turn);
        });
        // The second look at the daemon is the start's.
        live.set("then_hold", "");
    }
    again.finish_switches().await;
    if turn_left {
        eventually("the start asks Claude Code's daemon", || {
            live.exists("held")
        })
        .await;
        again.with("c1", |s| s.turn = None);
        live.set("go", "");
    }
    // The mark stays while the start runs: a restart now starts it again.
    eventually("Claude Code starts on the account", || {
        live.exists("starting")
    })
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(again.with("c1", |s| s.switch_to.is_some()).unwrap());
    again.flush_state().await;
    let saved = std::fs::read_to_string(again.config.state_file()).unwrap();
    assert!(saved.contains("switch_to"), "{saved}");
    live.set("go_start", "");
    eventually("in Personal's folder", || {
        again.with("c1", |s| s.config_dir.clone()).flatten() == Some(personal(&live))
    })
    .await;
    eventually("the mark goes once the start is over", || {
        again.with("c1", |s| s.switch_to.is_none()) == Some(true)
    })
    .await;
    assert_eq!(live.starts(), 2);
    eventually("the account in use is written", || {
        calls(&again)
            .iter()
            .any(|(f, p)| f == crate::cli::in_use::PATCH_META_FN && p["set"][KEY] == "personal")
    })
    .await;
    again.stop();
}

// Prevents: `set_default { now }` (D394) stopping Claude Code itself, or
// anything in conversations that do not run on the account's folder: only
// what holds the switch (the answer, the sub-agents), and Claude Code
// goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_holders_stops_only_what_holds_the_switch_on_the_accounts_folder() {
    let live = live();
    typed(
        &live,
        pinned(&live, "t1", "Fix the login page.", "personal"),
        "Fix the login page.",
    )
    .await;
    assert_eq!(
        live.w.with("c1", |s| s.config_dir.clone()).flatten(),
        Some(personal(&live))
    );
    sub_agent(&live, "a1");
    live.set("status", "busy");
    let (w, typed_file) = (live.w.clone(), live.root.join("out/typed"));
    let watcher = tokio::spawn(async move {
        loop {
            if read(&typed_file).matches(CHORD).count() >= 2 {
                w.with("c1_a1", |c| c.done = true);
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    });
    // One the person was not shown is not stopped.
    let unseen = live
        .w
        .stop_holders(StopHoldersRequest {
            account: "personal".into(),
            conversations: vec!["c2".into()],
        })
        .await
        .unwrap();
    assert_eq!(unseen, json!({ "conversations": [] }));
    assert!(
        live.w.with("c1", |s| s.turn.is_some()).unwrap(),
        "its answer goes on"
    );
    assert!(!read(&live.root.join("out/typed")).contains(CHORD));
    let answer = live
        .w
        .stop_holders(StopHoldersRequest {
            account: "personal".into(),
            conversations: vec!["c1".into()],
        })
        .await
        .unwrap();
    watcher.abort();
    assert_eq!(
        answer,
        json!({ "conversations": [{ "session_id": "c1",
            "stopped": { "answer": true, "sub_agents": 1, "commands": 0 } }] })
    );
    assert!(!live.exists("stopped"), "Claude Code goes on");
    assert_eq!(live.starts(), 1);
    // Work's folder holds none of its conversations.
    assert_eq!(
        live.w
            .stop_holders(StopHoldersRequest {
                account: "work".into(),
                conversations: vec!["c1".into()],
            })
            .await
            .unwrap(),
        json!({ "conversations": [] })
    );
}

// Prevents: D396, as it happened: a conversation idle on an account's
// folder with a background shell; the account becomes the default one
// (its sign-in moves to `~/.claude`); the shell ends and wakes Claude
// Code, which answers "Not logged in" (2.1.348 and 2.1.353: no
// `turn_duration` after it). It goes on on `~/.claude` at once: no error
// in the Chat, Claude Code answers the wake there from its transcript,
// and nothing runs twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wake_after_the_account_became_the_default_goes_on_in_the_slot() {
    let listing = listing_of(Some("work"), &["personal", "work"]);
    let live = Live::with(listing.clone(), During::default());
    live.w
        .stream_on
        .store(true, std::sync::atomic::Ordering::SeqCst);
    typed(
        &live,
        pinned(&live, "t1", "Run the tests.", "personal"),
        "Run the tests.",
    )
    .await;
    live.w.end_turn("c1", "completed", json!({}), false).await;
    written(&live, "personal").await;
    transcript_in(&live, &personal(&live));
    // Personal is the default account now.
    *listing.lock().unwrap() = Some((Some("personal"), vec!["personal", "work"]));
    // The harness takes the wake's turn after the send returns (queued).
    crate::cli::worker::tests_support::reply(
        &live.w,
        "harness::send",
        |_| json!({ "queued": true }),
    );
    let notification = "<task-notification>\n<task-id>bk2y7q1zd</task-id>\n<status>completed</status>\n<summary>Background command \"Run the tests\" completed (exit code 0)</summary>\n</task-notification>";
    live.w
        .on_user(
            "c1",
            &json!({ "type": "user", "message": { "role": "user", "content": notification } }),
        )
        .await;
    let key = calls(&live.w)
        .into_iter()
        .find(|(f, _)| f == "harness::send")
        .map(|(_, p)| p["idempotency_key"].as_str().unwrap().to_string())
        .expect("a wake");
    // Claude Code's answer comes before the wake's turn does.
    live.w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
    let mut wake = live.turn("c1", "w1", "");
    wake["account"] = json!({ "id": "personal", "source": "project" });
    wake["user_entry_id"] = json!(format!("e_idem_{key}"));
    wake["message"] = json!({ "role": "custom", "custom_type": "notice",
        "content": [{ "type": "text", "text": "Background command \"Run the tests\" completed" }] });
    let typed_before = live.typed();
    assert_eq!(live.w.on_turn(wake).await, json!({ "accepted": true }));
    eventually("Claude Code goes on in the slot", || {
        live.typed() == typed_before.clone() + &pasted(RETRY_PROMPT)
    })
    .await;
    assert_eq!(live.starts(), 2, "restarted once");
    assert_eq!(live.w.with("c1", |s| s.config_dir.clone()).flatten(), None);
    written(&live, "global").await;
    // It answers this time.
    live.w.end_turn("c1", "completed", json!({}), false).await;
    assert_eq!(
        live.reports(),
        [
            ("t1".to_string(), "completed".to_string()),
            ("w1".to_string(), "completed".to_string())
        ]
    );
    let written = everything_written(&live.w);
    assert!(!written.contains("Not logged in"), "{written}");
    assert!(!written.contains("/login"), "{written}");
    assert_eq!(live.typed().matches(&pasted(RETRY_PROMPT)).count(), 1);
    // The Chat does not show the `continue` typed: a notice says it.
    assert_eq!(
        notices(&live).last().map(String::as_str),
        Some(
            "The Claude Code account Personal's sign-in is in another folder now: Claude Code restarts there, and is asked to continue what it was doing."
        )
    );
}

// Prevents: a wake that met the sign-in error again after it ran again in
// the slot left open until the idle check (its timer taken for the one
// from before the run again): it ends, and runs again no more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wake_that_meets_the_sign_in_error_again_after_running_again_ends() {
    let listing = listing_of(Some("work"), &["personal", "work"]);
    let live = Live::with(listing.clone(), During::default());
    live.w
        .stream_on
        .store(true, std::sync::atomic::Ordering::SeqCst);
    typed(
        &live,
        pinned(&live, "t1", "Run the tests.", "personal"),
        "Run the tests.",
    )
    .await;
    live.w.end_turn("c1", "completed", json!({}), false).await;
    written(&live, "personal").await;
    transcript_in(&live, &personal(&live));
    *listing.lock().unwrap() = Some((Some("personal"), vec!["personal", "work"]));
    crate::cli::worker::tests_support::reply(
        &live.w,
        "harness::send",
        |_| json!({ "queued": true }),
    );
    live.w
        .on_user(
            "c1",
            &task_note(
                "bk2y7q1zd",
                "completed",
                "Background command \"Run the tests\" completed (exit code 0)",
            ),
        )
        .await;
    let key = calls(&live.w)
        .into_iter()
        .find(|(f, _)| f == "harness::send")
        .map(|(_, p)| p["idempotency_key"].as_str().unwrap().to_string())
        .expect("a wake");
    live.w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
    let mut wake = live.turn("c1", "w1", "");
    wake["account"] = json!({ "id": "personal", "source": "project" });
    wake["user_entry_id"] = json!(format!("e_idem_{key}"));
    wake["message"] = json!({ "role": "custom", "custom_type": "notice",
        "content": [{ "type": "text", "text": "Background command \"Run the tests\" completed" }] });
    let typed_before = live.typed();
    assert_eq!(live.w.on_turn(wake).await, json!({ "accepted": true }));
    eventually("Claude Code goes on in the slot", || {
        live.typed() == typed_before.clone() + &pasted(RETRY_PROMPT)
    })
    .await;
    // The slot refuses it too.
    live.w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
    eventually("the wake's turn ends", || {
        live.reports().iter().any(|(turn, _)| turn == "w1")
    })
    .await;
    assert_eq!(live.typed().matches(&pasted(RETRY_PROMPT)).count(), 1);
}

// Prevents: a person's message that comes before a wake's turn taking
// the sign-in error Claude Code gave the wake (the person's turn would
// fail on it, or the wake's would not): only the wake's turn takes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_wakes_turn_takes_the_sign_in_error_that_came_before_it() {
    let live = live();
    on_work(&live).await;
    crate::cli::worker::tests_support::reply(
        &live.w,
        "harness::send",
        |_| json!({ "queued": true }),
    );
    let notification = "<task-notification>\n<task-id>bk2y7q1zd</task-id>\n<status>completed</status>\n<summary>Background command \"Build\" completed (exit code 0)</summary>\n</task-notification>";
    live.w
        .on_user(
            "c1",
            &json!({ "type": "user", "message": { "role": "user", "content": notification } }),
        )
        .await;
    let key = calls(&live.w)
        .into_iter()
        .find(|(f, _)| f == "harness::send")
        .map(|(_, p)| p["idempotency_key"].as_str().unwrap().to_string())
        .expect("a wake");
    live.w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
    let early = |live: &Live| live.w.with("c1", |s| s.early_failure.is_some()).unwrap();
    assert!(early(&live));
    typed(&live, live.turn("c1", "t2", "Ship it."), "Ship it.").await;
    assert!(early(&live), "the person's turn left it");
    let mut wake = live.turn("c1", "w1", "");
    wake["user_entry_id"] = json!(format!("e_idem_{key}"));
    wake["message"] = json!({ "role": "custom", "custom_type": "notice",
        "content": [{ "type": "text", "text": "Background command \"Build\" completed" }] });
    assert_eq!(live.w.on_turn(wake).await, json!({ "accepted": true }));
    assert!(!early(&live), "the wake's turn took it");
}

// Prevents: a restart for another setting (a model the person picked)
// ending the conversation's background commands without a word: D392 lets
// it end them, and the notice names them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_for_another_model_names_the_commands_it_ended() {
    let live = live();
    on_work(&live).await;
    command(&live, "b1", "Wait for the review", "shell");
    let before = notices(&live).len();
    let mut turn = live.turn("c1", "t2", "Look again.");
    turn["model"] = json!("opus");
    typed(&live, turn, "Look again.").await;
    assert_eq!(live.starts(), 2, "restarted");
    let said = said_since(&live, before);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("Restarted Claude Code ("), "{said:?}");
    assert!(
        said[0].ends_with(
            "the conversation goes on. Ended with the restart: 1 background command (Wait for the review)."
        ),
        "{said:?}"
    );
}

// Prevents: the notes Claude Code writes as it resumes a session whose
// shell, monitor or sub-agent the last process left (a move, a restart)
// opening a Chat turn that never ends: they start no turn of Claude
// Code's (measured on 2.1.348 and 2.1.353).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_resume_says_was_left_unfinished_opens_no_turn() {
    let live = live();
    on_work(&live).await;
    for summary in [
        "Background shell command \"Wait for the review\" didn't finish before the previous session ended",
        "Background agent \"Look around\" was restarted after the previous session ended. It is running in the background again.",
    ] {
        let text = format!(
            "<task-notification>\n<task-id>bk2y7q1zd</task-id>\n<status>stopped</status>\n<summary>{summary}</summary>\n</task-notification>"
        );
        live.w
            .on_user(
                "c1",
                &json!({ "type": "user", "message": { "role": "user", "content": text } }),
            )
            .await;
    }
    assert!(!calls(&live.w).iter().any(|(f, _)| f == "harness::send"));
    // A command that ends now still wakes the conversation.
    let text = "<task-notification>\n<task-id>bk2y7q1zd</task-id>\n<status>completed</status>\n<summary>Background command \"Build\" completed (exit code 0)</summary>\n</task-notification>";
    live.w
        .on_user(
            "c1",
            &json!({ "type": "user", "message": { "role": "user", "content": text } }),
        )
        .await;
    assert!(calls(&live.w).iter().any(|(f, _)| f == "harness::send"));
}
