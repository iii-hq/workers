#![cfg(all(unix, feature = "test-fixtures"))]
//! How a turn of Antigravity's ends, by its answer and by the steps it keeps
//! in a database of its own: here a made-up one, in a folder of the test's.

mod support;

use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};
use serde_json::{Value, json};
use support::fake_agent::as_program;
use support::{Started, boot, eventually, fast_run};

const USER: i64 = 14;
const ERROR: i64 = 17;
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
    let error = [(USER, 3, &b"hi"[..]), (ERROR, 3, QUOTA)];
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
    let (_s, completed) = answered("agy", "refusal", &[]).await;
    assert_eq!(completed["status"], "failed", "{completed}");
    assert_eq!(completed["reason"], "Antigravity's usage limit is reached.");
    assert_eq!(
        completed["failure"],
        json!({"code": "llm.usage_limit", "retryable": false, "details": {"usage_limit": true}})
    );
}

#[tokio::test]
async fn another_agents_refusal_stays_a_refusal() {
    let error = [(USER, 3, &b"hi"[..]), (ERROR, 3, QUOTA)];
    let (s, completed) = answered("other", "refusal", &error).await;
    assert_eq!(completed["status"], "completed", "{completed}");
    assert!(completed.get("failure").is_none(), "{completed}");
    assert!(wrote(&s, "refused this request"));
}
