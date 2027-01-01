#![cfg(all(unix, feature = "test-fixtures"))]
//! How a turn of Antigravity's ends, by its answer and by the steps it keeps
//! in a database of its own: here a made-up one, in a folder of the test's.

mod support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use acp_client::runtime::RunTimings;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use support::fake_agent::as_program;
use support::{Started, boot, eventually, fast_run};

const USER: i64 = 14;
const PLANNER: i64 = 15;
/// Any step of a tool.
const TOOL: i64 = 8;
const ERROR: i64 = 17;
/// What a step's status says.
const RUNNING: i64 = 2;
const DONE: i64 = 3;
const QUOTA: &[u8] = b"Error 429, Message: Quota exhausted., Status: RESOURCE_EXHAUSTED, Details: [map[metadata:map[quotaResetTimeStamp:2099-11-09T01:05:00Z] reason:QUOTA_EXHAUSTED]]";

/// The program `name` on a folder of its own, and what keeps both there.
fn program(name: &str) -> (tempfile::TempDir, tempfile::TempDir, Value) {
    let (dir, mut entry) = as_program(name);
    let home = tempfile::tempdir().unwrap();
    entry["name"] = json!("Antigravity");
    entry["env"] = json!({"GEMINI_HOME": home.path()});
    (dir, home, entry)
}

fn database(home: &Path) -> PathBuf {
    let folder = home.join("antigravity-cli").join("conversations");
    std::fs::create_dir_all(&folder).unwrap();
    folder.join("fake-1.db")
}

/// Adds `(type, status, payload)` steps to the session's database at once.
fn steps(home: &Path, steps: &[(i64, i64, &[u8])]) {
    let mut database = Connection::open(database(home)).unwrap();
    let all = database.transaction().unwrap();
    let table = "CREATE TABLE IF NOT EXISTS steps (idx INTEGER PRIMARY KEY, \
        step_type INTEGER, status INTEGER, step_format INTEGER, step_payload BLOB)";
    all.execute(table, []).unwrap();
    for (kind, status, payload) in steps {
        let add = "INSERT INTO steps (step_type, status, step_format, step_payload) \
            VALUES (?1, ?2, 0, ?3)";
        all.execute(add, params![kind, status, payload]).unwrap();
    }
    all.commit().unwrap();
}

fn logged(s: &Started, method: &str) -> usize {
    s.methods().iter().filter(|m| *m == method).count()
}

/// Whether anything of the transcript holds `text`.
fn wrote(s: &Started, text: &str) -> bool {
    json!(s.host.transcript("s1")).to_string().contains(text)
}

/// A turn whose prompt is answered with `stop` once `added` is written.
async fn answered(name: &str, stop: &str, added: &[(i64, i64, &[u8])]) -> (Started, Value) {
    let (_dir, home, entry) = program(name);
    let gate = home.path().join("go");
    let script = json!({
        "answers": {"session/prompt": {"result": {"stopReason": stop}}},
        "wait_for": {"session/prompt": gate},
    });
    let s = boot(script, entry, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the turn prompts", || async {
        logged(&s, "session/prompt") == 1
    })
    .await;
    if !added.is_empty() {
        steps(home.path(), added);
    }
    std::fs::write(&gate, "").unwrap();
    let completed = s.completed("s1", "t1").await;
    (s, completed)
}

#[tokio::test]
async fn a_used_up_limit_reaches_the_harness_with_its_reset() {
    let error = [(USER, DONE, &b"hi"[..]), (ERROR, DONE, QUOTA)];
    let (s, completed) = answered("agy", "refusal", &error).await;
    let words = "Antigravity's usage limit is reached. It resets on 2099-11-09 at 01:05 UTC.";
    assert_eq!(completed["status"], "failed", "{completed}");
    assert_eq!(completed["reason"], words);
    assert_eq!(
        completed["failure"],
        json!({"code": "llm.usage_limit", "retryable": false,
            "details": {"usage_limit": true, "resets_at_ms": 4_097_869_500_000_u64}})
    );
    assert!(wrote(&s, words));
    assert!(!wrote(&s, "refused this request"));
}

#[tokio::test]
async fn a_limit_whose_reset_nobody_knows_names_no_time() {
    let said: &[u8] = b"Error 429, Message: Quota exhausted., Status: RESOURCE_EXHAUSTED, Details: [map[reason:QUOTA_EXHAUSTED]]";
    let error = [(USER, DONE, &b"hi"[..]), (ERROR, DONE, said)];
    let (_s, completed) = answered("agy", "refusal", &error).await;
    assert_eq!(completed["status"], "failed", "{completed}");
    assert_eq!(completed["reason"], "Antigravity's usage limit is reached.");
    assert_eq!(
        completed["failure"],
        json!({"code": "llm.usage_limit", "retryable": false, "details": {"usage_limit": true}})
    );
}

// Prevents: a person who waits for a limit, or changes the account, because of
// a request that was only refused.
#[tokio::test]
async fn a_refusal_that_nothing_explains_is_no_limit() {
    let (s, completed) = answered("agy", "refusal", &[]).await;
    assert_eq!(completed["status"], "completed", "{completed}");
    assert!(completed.get("failure").is_none(), "{completed}");
    assert!(wrote(&s, "refused this request"));
    assert!(!wrote(&s, "usage limit"));
}

#[tokio::test]
async fn another_agents_refusal_stays_a_refusal() {
    let error = [(USER, DONE, &b"hi"[..]), (ERROR, DONE, QUOTA)];
    let (s, completed) = answered("other", "refusal", &error).await;
    assert_eq!(completed["status"], "completed", "{completed}");
    assert!(completed.get("failure").is_none(), "{completed}");
    assert!(wrote(&s, "refused this request"));
}

#[tokio::test]
async fn a_failed_request_fails_its_turn() {
    let failed: &[u8] = b"Error 502, Message: Bad Gateway, Status: 502 Bad Gateway, Details: []";
    let error = [(USER, DONE, &b"hi"[..]), (ERROR, DONE, failed)];
    let (s, completed) = answered("agy", "end_turn", &error).await;
    let words = "Antigravity stopped because of an error: Bad Gateway";
    assert_eq!(completed["status"], "failed", "{completed}");
    assert_eq!(completed["reason"], words);
    assert!(completed.get("failure").is_none(), "{completed}");
    assert!(wrote(&s, words));

    let limit = [(USER, DONE, &b"hi"[..]), (ERROR, DONE, QUOTA)];
    let (_s, completed) = answered("agy", "end_turn", &limit).await;
    assert_eq!(completed["failure"]["code"], "llm.usage_limit");

    // An error it got over, and another agent.
    let over = [error[0], error[1], (PLANNER, DONE, &b"done"[..])];
    for (name, steps) in [("agy", &over[..]), ("other", &error[..])] {
        let (_s, completed) = answered(name, "end_turn", steps).await;
        assert_eq!(completed["status"], "completed", "{name}: {completed}");
    }
}

/// A protobuf field of bytes, up to 127 of them.
fn field(key: &[u8], value: &[u8]) -> Vec<u8> {
    let mut out = key.to_vec();
    out.push(value.len() as u8);
    out.extend(value);
    out
}

/// A planner's step: the response (field 20) with a text (1) and, when
/// `calls`, a tool call (7).
fn reply(text: &str, calls: bool) -> Vec<u8> {
    let mut parts = field(&[0x0a], text.as_bytes());
    if calls {
        parts.extend(field(&[0x3a], b"call"));
    }
    field(&[0xa2, 0x01], &parts)
}

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

/// What ends each reply of Antigravity's.
fn usage() -> Value {
    json!({"sessionUpdate": "usage_update", "used": 10, "size": 100})
}

/// A turn whose prompt stays open after `updates`. `keep` writes what the
/// agent keeps of it once the prompt is there; `idle_ms` of silence fails it.
async fn left_open(
    name: &str,
    updates: &[Value],
    idle_ms: u64,
    keep: impl FnOnce(&Path),
) -> (Started, Value) {
    let (_dir, home, entry) = program(name);
    let run = RunTimings {
        reply_check: Duration::from_millis(100),
        turn_idle: Some(Duration::from_millis(idle_ms)),
        ..fast_run()
    };
    let script = json!({"prompts": [{"updates": updates, "then": "stall"}]});
    let s = boot(script, entry, run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the turn prompts", || async {
        logged(&s, "session/prompt") == 1
    })
    .await;
    keep(home.path());
    let completed = s.completed("s1", "t1").await;
    (s, completed)
}

#[tokio::test]
async fn a_whole_answer_ends_a_turn_whose_prompt_stays_open() {
    let done = reply("All done.", false);
    let whole = [(USER, DONE, &b"hi"[..]), (PLANNER, DONE, &done[..])];
    let updates = [msg("All done."), usage()];
    let (s, completed) = left_open("agy", &updates, 60_000, |home| steps(home, &whole)).await;
    assert_eq!(completed["status"], "completed", "{completed}");
    assert!(wrote(&s, "All done."));
    assert_eq!(logged(&s, "session/cancel"), 0);
    // The next message goes to a new process.
    assert_eq!(s.manager.list().await.agents[0].live_sessions, 0);
}

type Step<'a> = (i64, i64, &'a [u8]);

/// Each differs in one thing from the turn above.
#[tokio::test]
async fn a_turn_goes_on_while_anything_speaks_against_its_end() {
    let done = reply("All done.", false);
    let (calls, blank) = (reply("I will look.", true), reply(" ", false));
    let asked: Step = (USER, DONE, b"hi");
    let whole: Step = (PLANNER, DONE, &done);
    let calls: Step = (PLANNER, DONE, &calls);
    let blank: Step = (PLANNER, DONE, &blank);
    let half: Step = (PLANNER, RUNNING, &done);
    let at_work: Step = (TOOL, RUNNING, b"x");
    let told = b"Tool is running as a background task with task id: 7";
    let background: Step = (TOOL, DONE, told);
    let updates = [msg("All done."), usage()];
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Run",
        "kind": "execute", "status": "in_progress"});
    let still_runs = [call, msg("All done."), usage()];
    let goes_on = [msg("All done."), usage(), msg("And")];
    let good = vec![asked, whole];
    let cases: Vec<(&str, &str, &[Value], Vec<Step>)> = vec![
        ("another agent", "other", &updates[..], good.clone()),
        ("no end of a reply", "agy", &updates[..1], good.clone()),
        ("a word after it", "agy", &goes_on[..], good.clone()),
        ("a call at work", "agy", &still_runs[..], good.clone()),
        ("no steps", "agy", &updates[..], vec![]),
        ("nobody asked", "agy", &updates[..], vec![whole]),
        ("a tool call", "agy", &updates[..], vec![asked, calls]),
        ("no text", "agy", &updates[..], vec![asked, blank]),
        ("half a reply", "agy", &updates[..], vec![asked, half]),
        (
            "a step at work",
            "agy",
            &updates[..],
            vec![asked, at_work, whole],
        ),
        (
            "a background task",
            "agy",
            &updates[..],
            vec![asked, background, whole],
        ),
    ];
    for (case, name, updates, added) in cases {
        let keep = |home: &Path| {
            if !added.is_empty() {
                steps(home, &added);
            }
        };
        let (_s, completed) = left_open(name, updates, 800, keep).await;
        let kind = &completed["error_kind"];
        assert_eq!(kind, "agent_stalled", "{case}: {completed}");
    }
    // A swarm of its own, and a database of another shape.
    let swarm = |home: &Path| {
        let own = home.join("antigravity-cli/brain/fake-1/.system_generated/swarm");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("members.json"), "{}").unwrap();
        steps(home, &good);
    };
    let (_s, completed) = left_open("agy", &updates, 800, swarm).await;
    assert_eq!(completed["error_kind"], "agent_stalled", "{completed}");
    let other_shape = |home: &Path| {
        let table = "CREATE TABLE steps (idx INTEGER PRIMARY KEY, step_type INTEGER, \
            status INTEGER, step_payload BLOB)";
        let mut database = Connection::open(database(home)).unwrap();
        let all = database.transaction().unwrap();
        all.execute(table, []).unwrap();
        for (kind, status, payload) in &good {
            let add = "INSERT INTO steps (step_type, status, step_payload) VALUES (?1, ?2, ?3)";
            all.execute(add, params![kind, status, payload]).unwrap();
        }
        all.commit().unwrap();
    };
    let (_s, completed) = left_open("agy", &updates, 800, other_shape).await;
    assert_eq!(completed["error_kind"], "agent_stalled", "{completed}");
}

/// That process is gone, and its tasks with it.
#[tokio::test]
async fn a_background_task_of_an_earlier_process_holds_no_turn() {
    let (_dir, home, entry) = program("agy");
    let told = b"Tool is running as a background task with task id: 7";
    let earlier = [(USER, DONE, &b"hi"[..]), (TOOL, RUNNING, &told[..])];
    steps(home.path(), &earlier);
    let run = RunTimings {
        reply_check: Duration::from_millis(100),
        ..fast_run()
    };
    let updates = [msg("All done."), usage()];
    let script = json!({"prompts": [{"updates": updates, "then": "stall"}]});
    let s = boot(script, entry, run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the turn prompts", || async {
        logged(&s, "session/prompt") == 1
    })
    .await;
    let done = reply("All done.", false);
    steps(home.path(), &[(USER, DONE, b"go"), (PLANNER, DONE, &done)]);
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

/// The first answer can end its prompt after a steer, and the steer's own
/// prompt can stay open forever. Only the second answer ends the turn.
#[tokio::test]
async fn an_open_steer_waits_for_its_own_steps() {
    let (_dir, home, entry) = program("agy");
    let script = json!({
        "answers":{"initialize":{"result":{"protocolVersion":1,
            "agentInfo":{"name":"agy","version":"1.5.11"}}}},
        "prompts":[{"updates":[msg("first reply")],
            "steer":{"hold":true,"after":[usage()]}}]
    });
    let s = boot(script, entry, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("first reply", || async { wrote(&s, "first reply") }).await;
    let done = reply("First", false);
    steps(home.path(), &[(USER, DONE, b"hi"), (PLANNER, DONE, &done)]);
    let input = json!({"session_id":"s1","turn_id":"t1","user_entry_id":"e_extra",
        "message":{"role":"user","content":[{"type":"text","text":"also"}]},
        "_caller_worker_id":"w"});
    let answer = s
        .host
        .invoke("acp-fake::harness::steer", input)
        .await
        .unwrap();
    assert_eq!(answer["accepted"], true);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        !s.host
            .reports("s1")
            .iter()
            .any(|r| r["kind"] == "completed")
    );
    let next = reply("Second", false);
    steps(
        home.path(),
        &[(USER, DONE, b"also"), (PLANNER, DONE, &next)],
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(logged(&s, "session/prompt"), 2);
    assert_eq!(s.manager.list().await.agents[0].live_sessions, 0);
}
