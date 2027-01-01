//! `session::tool-output::report` over real files: it changes none of them, a
//! fork is a chat of its own, and one bad file does not hide the others.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use serde_json::{Value, json};

use session_manager::config::WorkerConfig;
use session_manager::functions::tool_output_report::ToolOutputReportResponse;
use session_manager::service::{Clock, SessionService, UuidIds};
use session_manager::store::FsStore;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

struct TestClock(AtomicI64);

impl Clock for TestClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

struct Stack {
    store: Arc<FsStore>,
    service: SessionService,
    clock: Arc<TestClock>,
}

/// A worker started on `dir` at `now`, with nothing cached.
fn start(dir: &Path, now: i64) -> Stack {
    let store = Arc::new(FsStore::new(dir).expect("open FsStore"));
    let clock = Arc::new(TestClock(AtomicI64::new(now)));
    let service = SessionService::with_parts(
        store.clone(),
        Arc::new(UuidIds),
        clock.clone(),
        &WorkerConfig::default(),
    );
    Stack {
        store,
        service,
        clock,
    }
}

impl Stack {
    async fn create(&self, session_id: &str) {
        let request = json!({ "session_id": session_id });
        self.service
            .ensure(serde_json::from_value(request).unwrap())
            .await
            .unwrap();
    }

    async fn append(&self, session_id: &str, entry_id: &str, message: Value) {
        self.append_from(session_id, entry_id, message, Value::Null)
            .await;
    }

    async fn append_from(&self, session_id: &str, entry_id: &str, message: Value, origin: Value) {
        let request = json!({ "session_id": session_id, "entry_id": entry_id, "message": message,
            "origin": origin });
        self.service
            .append(serde_json::from_value(request).unwrap(), false)
            .await
            .unwrap();
    }

    async fn answer(&self, session_id: &str, entry_id: &str, turn_id: &str) {
        let origin = json!({ "turn_id": turn_id });
        self.append_from(session_id, entry_id, answer(), origin)
            .await;
    }

    /// A chat with one result of 6,000 characters before its last two turns.
    async fn chat(&self, session_id: &str) {
        self.create(session_id).await;
        self.append(session_id, "e_idem_u1", user()).await;
        self.append(session_id, "r1", result()).await;
        self.answer(session_id, "a1", "t1").await;
        self.append(session_id, "e_idem_u2", user()).await;
        self.answer(session_id, "a2", "t2").await;
        self.append(session_id, "e_idem_u3", user()).await;
    }

    async fn report(&self) -> ToolOutputReportResponse {
        self.service.report_tool_output().await.unwrap()
    }
}

fn user() -> Value {
    json!({ "role": "user", "content": [{ "type": "text", "text": "go on" }], "timestamp": 0 })
}

fn answer() -> Value {
    json!({ "role": "assistant", "content": [{ "type": "text", "text": "done" }],
        "stop_reason": "end", "model": "m", "provider": "p", "timestamp": 0 })
}

fn result() -> Value {
    json!({ "role": "function_result", "function_call_id": "c1", "function_id": "shell::exec",
        "content": [{ "type": "text", "text": "word ".repeat(1_200) }],
        "details": { "exit_code": 0 }, "is_error": false, "timestamp": 0 })
}

/// Every file under `dir`, by path, with its bytes.
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.insert(path.display().to_string(), std::fs::read(&path).unwrap());
        }
    }
    found
}

#[tokio::test]
async fn a_report_leaves_every_file_and_the_cache_as_they_are() {
    let dir = tempfile::tempdir().unwrap();
    let first = start(dir.path(), DAY_MS);
    for session_id in ["s_1", "s_2", "s_3"] {
        first.chat(session_id).await;
    }
    // Revisions leave superseded lines behind.
    for text in ["one", "two"] {
        let request = json!({ "session_id": "s_1", "entry_id": "e_idem_u3",
            "content": [{ "type": "text", "text": text.repeat(500) }] });
        first
            .service
            .update_message(serde_json::from_value(request).unwrap(), false)
            .await
            .unwrap();
    }
    let before = files(dir.path());
    assert_eq!(before.len(), 3);

    let worker = start(dir.path(), 40 * DAY_MS);
    // One chat is in use.
    let page = json!({ "session_id": "s_2" });
    worker
        .service
        .messages(serde_json::from_value(page).unwrap())
        .await
        .unwrap();
    let cached = worker.store.index_cache_bytes();
    assert!(cached > 0);
    let report = worker.report().await;

    assert_eq!(files(dir.path()), before);
    assert_eq!(worker.store.index_cache_bytes(), cached);
    assert_eq!((report.checked, report.output.results), (3, 3));
    assert_eq!(report.by_rule.idle, report.output);
    assert_eq!(report.by_function["shell::exec"], report.output);
    assert!(report.output.bytes > 3 * 6_000);
    assert!(report.dead_bytes > 1_500, "{}", report.dead_bytes);
    let stored: usize = before.values().map(Vec::len).sum();
    assert_eq!(report.transcript_bytes, stored as u64);
    // The file with the superseded lines is the largest.
    assert_eq!(report.largest[0].session_id, "s_1");
    assert_eq!(report.largest.len(), 3);
}

/// Prevents: the harness's own messages in the last turn passing for turns of
/// the person's in a chat as it is stored.
#[tokio::test]
async fn nudges_in_the_last_turn_push_no_turn_out() {
    let dir = tempfile::tempdir().unwrap();
    let worker = start(dir.path(), DAY_MS);
    worker.create("s_1").await;
    worker.append("s_1", "e_idem_u1", user()).await;
    worker.append("s_1", "r1", result()).await;
    worker.answer("s_1", "a1", "t1").await;
    worker.append("s_1", "e_idem_u2", user()).await;
    worker.answer("s_1", "a2", "t2").await;
    for (nudge, answer) in [("e_idem_n1", "a3"), ("e_idem_n2", "a4")] {
        let origin = json!({ "turn_id": "t2" });
        worker.append_from("s_1", nudge, user(), origin).await;
        worker.answer("s_1", answer, "t2").await;
    }
    worker.clock.0.store(40 * DAY_MS, Ordering::SeqCst);
    assert_eq!(worker.report().await.output.results, 0);

    worker.clock.0.store(41 * DAY_MS, Ordering::SeqCst);
    worker.append("s_1", "e_idem_u3", user()).await;
    worker.clock.0.store(80 * DAY_MS, Ordering::SeqCst);
    assert_eq!(worker.report().await.output.results, 1);
}

/// A fork holds copies: a clean-up of the source cannot touch them, and each
/// goes by its own age.
#[tokio::test]
async fn a_fork_is_judged_by_itself() {
    let dir = tempfile::tempdir().unwrap();
    let worker = start(dir.path(), DAY_MS);
    worker.chat("s_1").await;
    worker.clock.0.store(35 * DAY_MS, Ordering::SeqCst);
    let request = json!({ "session_id": "s_1", "entry_id": "e_idem_u3" });
    let (fork, _) = worker
        .service
        .fork(serde_json::from_value(request).unwrap())
        .await
        .unwrap();

    let report = worker.report().await;
    assert_eq!((report.checked, report.output.results), (2, 1));
    let forked = report
        .largest
        .iter()
        .find(|chat| chat.session_id == fork.session_id)
        .expect("the fork is reported");
    assert_eq!(forked.output.results, 0);

    // A copied message starts no turn: the fork needs two of its own.
    let fork = fork.session_id.as_str();
    worker.append(fork, "e_idem_u4", user()).await;
    worker.answer(fork, "a4", "t4").await;
    worker.clock.0.store(70 * DAY_MS, Ordering::SeqCst);
    assert_eq!(worker.report().await.output.results, 1);
    worker.append(fork, "e_idem_u5", user()).await;

    worker.clock.0.store(105 * DAY_MS, Ordering::SeqCst);
    assert_eq!(worker.report().await.output.results, 2);
}

#[tokio::test]
async fn a_chat_with_a_line_of_another_version_is_left_out_and_the_others_are_not() {
    use std::io::Write;

    let dir = tempfile::tempdir().unwrap();
    let first = start(dir.path(), DAY_MS);
    first.chat("s_1").await;
    first.chat("s_2").await;
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(dir.path().join("s_1.jsonl"))
        .unwrap();
    writeln!(file, "{}", json!({ "type": "a_later_record", "value": 1 })).unwrap();
    drop(file);

    let report = start(dir.path(), 40 * DAY_MS).report().await;
    assert_eq!((report.checked, report.skipped.unreadable), (1, 1));
    assert_eq!(report.output.results, 1);
}

/// Prevents: a yes to numbers somebody read hours ago being refused for a newer
/// count, and one to numbers of the day before being taken.
#[tokio::test]
async fn a_count_can_be_used_for_a_day() {
    let dir = tempfile::tempdir().unwrap();
    start(dir.path(), DAY_MS).chat("s_1").await;
    let worker = start(dir.path(), 40 * DAY_MS);
    let first = json!(worker.report().await.to_enable);
    assert_eq!((&first["chats"], &first["results"]), (&json!(1), &json!(1)));
    assert_eq!(first["megabytes"], 1);

    // Another chat gets old, and another report counts it.
    worker.clock.0.store(DAY_MS, Ordering::SeqCst);
    worker.chat("s_2").await;
    worker.clock.0.store(40 * DAY_MS + 60_000, Ordering::SeqCst);
    let second = json!(worker.report().await.to_enable);
    assert_eq!(second["results"], 2);
    for numbers in [&first, &second] {
        let count = worker.service.agreed_count(numbers).unwrap();
        assert_eq!(json!(count.numbers), *numbers);
        assert!(!count.large_enough);
    }

    worker.clock.0.store(41 * DAY_MS, Ordering::SeqCst);
    assert!(worker.service.agreed_count(&first).is_ok());
    worker.clock.0.store(41 * DAY_MS + 1, Ordering::SeqCst);
    let why = worker.service.agreed_count(&first).unwrap_err().to_string();
    assert!(why.contains("have to be counted again"), "{why}");
    // It goes on with the count that can still be used.
    assert!(why.contains("2 tool results in 2 chats"), "{why}");
    assert!(worker.service.agreed_count(&second).is_ok());

    worker.clock.0.store(42 * DAY_MS, Ordering::SeqCst);
    let why = worker.service.agreed_count(&second).unwrap_err();
    assert!(
        why.to_string().contains("no count of the last day"),
        "{why}"
    );
}

/// Prevents: a list that grows for as long as the worker runs.
#[tokio::test]
async fn only_so_many_counts_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let worker = start(dir.path(), DAY_MS);
    let mut counts = Vec::new();
    for second in 0..51 {
        let now = DAY_MS + second * 1_000;
        worker.clock.0.store(now, Ordering::SeqCst);
        counts.push(json!(worker.report().await.to_enable));
    }
    assert!(worker.service.agreed_count(&counts[0]).is_err());
    assert!(worker.service.agreed_count(&counts[1]).is_ok());
    assert!(worker.service.agreed_count(&counts[50]).is_ok());
}
