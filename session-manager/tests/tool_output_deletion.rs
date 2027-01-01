//! The nightly pass over real files: old output goes and nothing else does,
//! and every reason to leave a chat alone holds, also when it comes up between
//! reading the chat and writing it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use iii_sdk::Caller;
use serde_json::{Value, json};

use session_manager::cleanup::{MIN_TRANSCRIPT_BYTES, Others};
use session_manager::config::WorkerConfig;
use session_manager::events::{EmittableEvent, EventKind, EventSink};
use session_manager::functions::tool_output_report::{DeletionPass, ToolOutputReportResponse};
use session_manager::nightly::switch;
use session_manager::service::{Clock, SessionService, Stop, UuidIds};
use session_manager::store::{FsStore, SessionStore};
use session_manager::types::{SessionEntry, SessionMeta};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

struct TestClock(AtomicI64);

impl Clock for TestClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// What changes while a chat is being cut: after it was read and its new file
/// was written, right before it is put in place.
enum Meanwhile {
    /// The status of a chat, as a bridged instance writes it: without the
    /// session's lock.
    Status(&'static str, &'static str),
    /// A line that changes nothing.
    SameMeta(&'static str),
    /// It is switched on or off.
    Switch(bool),
    Asks(Result<Value, String>),
    Holds(Result<Value, String>),
    /// Whoever is asked does not answer, ever.
    Silence,
}

/// The harness, approval gate and a configuration worker that always says yes.
struct World {
    store: Arc<FsStore>,
    configuration_asked: AtomicUsize,
    observed: bool,
    stop_after_update: bool,
    stop_at_rename: Option<usize>,
    updates: Mutex<Vec<Value>>,
    asks: Mutex<Result<Value, String>>,
    holds: Mutex<Result<Value, String>>,
    /// Of the chat `s_1`; no other has any.
    settlements: Value,
    meanwhile: Mutex<Option<Meanwhile>>,
    /// The chats a copy lay beside when something was asked. One that is copied
    /// is always seen: the last look comes after the copy.
    copied: Mutex<BTreeSet<String>>,
}

fn asks(rows: Value) -> Result<Value, String> {
    Ok(json!({ "entries": rows, "unreadable": 0 }))
}

fn switch_to(store: &FsStore, on: bool) {
    let counted = on.then(|| {
        let mut report = ToolOutputReportResponse::default();
        report.finish(0);
        report.to_enable
    });
    let by = Caller {
        worker_id: Some("w_1".into()),
        ..Caller::default()
    };
    switch::write(store.dir(), counted, 0, &by).unwrap();
}

fn ask(session_id: &str, state: &str) -> Value {
    json!({ "session_id": session_id, "question_id": "q", "state": state })
}

impl World {
    /// It is switched on, and nobody waits for anything.
    fn quiet(store: &Arc<FsStore>) -> Self {
        switch_to(store, true);
        Self {
            store: store.clone(),
            configuration_asked: AtomicUsize::new(0),
            observed: true,
            stop_after_update: false,
            stop_at_rename: None,
            updates: Mutex::default(),
            asks: Mutex::new(asks(json!([]))),
            holds: Mutex::new(Ok(json!({ "pending": [] }))),
            settlements: json!({ "settlements": [] }),
            meanwhile: Mutex::new(None),
            copied: Mutex::default(),
        }
    }

    async fn happen(&self, change: Meanwhile) {
        match change {
            Meanwhile::Status(session_id, status) => {
                let mut meta = self.meta(session_id).await;
                meta.status = serde_json::from_value(json!(status)).unwrap();
                self.store.put_meta(&meta).await.unwrap();
            }
            Meanwhile::SameMeta(session_id) => {
                let meta = self.meta(session_id).await;
                self.store.put_meta(&meta).await.unwrap();
            }
            Meanwhile::Switch(on) => switch_to(&self.store, on),
            Meanwhile::Asks(reply) => *self.asks.lock().unwrap() = reply,
            Meanwhile::Holds(reply) => *self.holds.lock().unwrap() = reply,
            Meanwhile::Silence => std::future::pending().await,
        }
    }

    fn see_copies(&self) {
        let names = std::fs::read_dir(self.store.dir()).unwrap();
        let names = names.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        let copies = names.filter_map(|name| Some(name.strip_suffix(".jsonl.cut")?.to_string()));
        self.copied.lock().unwrap().extend(copies);
    }

    fn copied(&self) -> Vec<String> {
        self.copied.lock().unwrap().iter().cloned().collect()
    }

    async fn meta(&self, session_id: &str) -> SessionMeta {
        self.store.get_meta(session_id).await.unwrap().unwrap()
    }
}

#[async_trait]
impl EventSink for World {
    fn wants(&self, kind: EventKind) -> bool {
        assert_eq!(kind, EventKind::MessageUpdated);
        self.observed
    }

    async fn publish_all(&self, events: &[EmittableEvent]) {
        assert!(self.observed);
        for update in events {
            assert_eq!(update.event.kind(), EventKind::MessageUpdated);
            let payload = update.payload();
            let session = payload["session_id"].as_str().unwrap();
            let id = payload["entry_id"].as_str().unwrap();
            let stored = self.store.get_entry(session, id).await.unwrap().unwrap();
            let stored = json!(stored);
            assert_eq!(payload["message"], stored["message"]);
            assert_eq!(payload["revision"], stored["revision"]);
            assert_eq!(payload["timestamp"], self.meta(session).await.updated_at);
            self.updates.lock().unwrap().push(payload);
        }
        if self.stop_after_update {
            switch_to(&self.store, false);
        }
    }
}

#[async_trait]
impl Others for World {
    fn connected(&self) -> session_manager::store::Connected {
        let store = self.store.clone();
        let stop = self.stop_at_rename == Some(self.copied().len());
        Arc::new(move || {
            if stop {
                switch_to(&store, false);
            }
            true
        })
    }

    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, String> {
        // The filtered list is read after the copy, under the session lock.
        self.see_copies();
        if function_id == "harness::ask::list" && payload.get("session_id").is_some() {
            let change = self.meanwhile.lock().unwrap().take();
            if let Some(change) = change {
                self.happen(change).await;
            }
        }
        // Only the rows of the chat that is asked for, if one is.
        let list = |reply: &Mutex<Result<Value, String>>, field: &str| -> Result<Value, String> {
            let mut reply = reply.lock().unwrap().clone()?;
            let rows = reply.get_mut(field).and_then(Value::as_array_mut);
            if let (Some(rows), Some(wanted)) = (rows, payload.get("session_id")) {
                rows.retain(|row| row.get("session_id") == Some(wanted));
            }
            Ok(reply)
        };
        match function_id {
            "configuration::get" => {
                self.configuration_asked.fetch_add(1, Ordering::SeqCst);
                Ok(json!({ "value": { "delete_old_tool_output": true } }))
            }
            "harness::ask::list" => list(&self.asks, "entries"),
            "approval::list-pending" => list(&self.holds, "pending"),
            "harness::ask::settlements" if payload["session_id"] == "s_1" => {
                Ok(self.settlements.clone())
            }
            "harness::ask::settlements" => Ok(json!({ "settlements": [] })),
            other => panic!("{other} was called"),
        }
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
    async fn create(&self, session_id: &str, metadata: Value) {
        let request = json!({ "session_id": session_id, "metadata": metadata });
        self.service
            .ensure(serde_json::from_value(request).unwrap())
            .await
            .unwrap();
    }

    async fn append(&self, session_id: &str, entry_id: &str, message: Value, origin: Value) {
        let request = json!({ "session_id": session_id, "entry_id": entry_id, "message": message,
            "origin": origin });
        self.service
            .append(serde_json::from_value(request).unwrap(), false)
            .await
            .unwrap();
    }

    /// A chat with the result `r1`, whose output is old, before its last two
    /// turns, and the result `r2` in them.
    async fn chat(&self, session_id: &str, metadata: Value) {
        self.create(session_id, metadata).await;
        let turn = |id: &str| json!({ "turn_id": id });
        for (entry_id, message, origin) in [
            ("e_idem_u1", user(), Value::Null),
            (
                "r1",
                result("shell::exec", json!({ "exit_code": 0 })),
                Value::Null,
            ),
            ("a1", answer(), turn("t1")),
            ("e_idem_u2", user(), Value::Null),
            (
                "r2",
                result("shell::exec", json!({ "exit_code": 0 })),
                Value::Null,
            ),
            ("a2", answer(), turn("t2")),
            ("e_idem_u3", user(), Value::Null),
        ] {
            self.append(session_id, entry_id, message, origin).await;
        }
    }

    async fn pass(&self, world: &World) -> DeletionPass {
        self.service.delete_old_tool_output(world, world, 0).await
    }

    /// Everything stored for a chat.
    async fn stored(&self, session_id: &str) -> (SessionMeta, Option<String>, Vec<SessionEntry>) {
        (
            self.store.get_meta(session_id).await.unwrap().unwrap(),
            self.store.get_active_leaf(session_id).await.unwrap(),
            self.store.list_entries(session_id).await.unwrap(),
        )
    }
}

fn user() -> Value {
    json!({ "role": "user", "content": [{ "type": "text", "text": "go on" }], "timestamp": 0 })
}

fn answer() -> Value {
    json!({ "role": "assistant", "content": [{ "type": "text", "text": "done" }],
        "stop_reason": "end", "model": "m", "provider": "p", "timestamp": 0 })
}

fn result(function_id: &str, details: Value) -> Value {
    json!({ "role": "function_result", "function_call_id": "c1", "function_id": function_id,
        "content": [{ "type": "text", "text": "word ".repeat(1_200) }],
        "details": details, "is_error": false, "timestamp": 0 })
}

/// The result of a `harness::ask` that shows the card `q`.
fn card() -> Value {
    let details = json!({ "status": "awaiting_answer", "question_id": "q" });
    let mut card = result("harness::ask", details);
    card["content"] = json!([]);
    card
}

/// Every file in `dir` but the switch, by path, with its bytes.
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            (path.display().to_string(), std::fs::read(&path).unwrap())
        })
        .filter(|(path, _)| !path.ends_with(switch::FILE_NAME))
        .collect()
}

/// A worker on `dir`, 40 days after the chat `s_1` was last used.
async fn old_chat(dir: &Path) -> Stack {
    start(dir, DAY_MS).chat("s_1", Value::Null).await;
    start(dir, 40 * DAY_MS)
}

/// A cut must not change a chat's date, order, or unrelated entries.
#[tokio::test]
async fn old_output_goes_and_everything_else_stays() {
    let dir = tempfile::tempdir().unwrap();
    let worker = old_chat(dir.path()).await;
    let (meta, leaf, entries) = worker.stored("s_1").await;
    let expected = worker.service.report_tool_output().await.unwrap();
    assert_eq!(expected.last_deletion, None);

    let world = World::quiet(&worker.store);
    let pass = worker.pass(&world).await;
    assert_eq!((pass.chats, pass.results), (1, 1));
    assert_eq!(pass.bytes, expected.output.bytes);
    assert_eq!((pass.stopped.as_deref(), pass.at), (None, 40 * DAY_MS));
    assert_eq!(world.copied(), ["s_1"]);

    let after = worker.stored("s_1").await;
    assert_eq!(
        after.0, meta,
        "updated_at and the rest of the metadata stay"
    );
    assert_eq!(after.1, leaf);
    assert_eq!(after.2.len(), entries.len());
    for (new, old) in after.2.iter().zip(&entries) {
        if old.id() != "r1" {
            assert_eq!(new, old);
            continue;
        }
        let (new, mut old) = (
            serde_json::to_value(new).unwrap(),
            serde_json::to_value(old).unwrap(),
        );
        let removed = &new["message"]["details"]["output_removed"];
        assert_eq!(removed["at"], json!(40 * DAY_MS));
        assert_eq!(removed["exit_code"], json!(0));
        old["message"]["content"] = new["message"]["content"].clone();
        old["message"]["details"] = new["message"]["details"].clone();
        old["revision"] = json!(old["revision"].as_u64().unwrap() + 1);
        assert_eq!(new, old, "only the output and revision changed");
    }
    let file = std::fs::read_to_string(dir.path().join("s_1.jsonl")).unwrap();
    assert!(
        file.contains("word word"),
        "the result of a last turn stays"
    );
    assert_eq!(
        files(dir.path()).len(),
        1,
        "nothing is left beside the chat"
    );

    // The same after a restart, where the report also counts nothing more.
    let restarted = start(dir.path(), 40 * DAY_MS);
    assert_eq!(restarted.stored("s_1").await, after);
    let report = worker.service.report_tool_output().await.unwrap();
    assert_eq!(report.output.results, 0);
    assert_eq!(report.last_deletion, Some(pass));

    // The chat goes on.
    worker
        .append("s_1", "a3", answer(), json!({ "turn_id": "t3" }))
        .await;
    assert_eq!(worker.stored("s_1").await.2.len(), entries.len() + 1);
}

/// A stale writer must not put deleted content back, even after restart.
#[tokio::test]
async fn a_cut_invalidates_the_previous_revision() {
    let dir = tempfile::tempdir().unwrap();
    let worker = old_chat(dir.path()).await;
    let entry = worker.store.get_entry("s_1", "r1").await.unwrap().unwrap();
    let stale = json!({
        "session_id": "s_1", "entry_id": "r1", "expected_revision": entry.revision(),
        "content": json!(entry)["message"]["content"],
    });
    let world = World::quiet(&worker.store);
    assert_eq!(worker.pass(&world).await.results, 1);
    let after = files(dir.path());
    let restarted = start(dir.path(), 41 * DAY_MS);
    for stack in [&worker, &restarted] {
        let (answer, events) = stack
            .service
            .update_message(serde_json::from_value(stale.clone()).unwrap(), true)
            .await
            .unwrap();
        assert!(!answer.updated);
        assert_eq!(answer.revision, entry.revision() + 1);
        assert!(events.is_empty());
        assert_eq!(files(dir.path()), after);
    }
}

/// Observers must see exactly the revised results, including earlier edits.
#[tokio::test]
async fn each_cut_publishes_the_stored_message_once() {
    let dir = tempfile::tempdir().unwrap();
    let first = start(dir.path(), DAY_MS);
    first.create("p", Value::Null).await;
    let metadata = json!({ "parent_session_id": "p", "owner": "u_1" });
    first.chat("s_1", metadata.clone()).await;
    let edit = json!({
        "session_id": "s_1", "entry_id": "r1", "expected_revision": 0,
        "content": [{ "type": "text", "text": "edited ".repeat(900) }],
    });
    let (edited, _) = first
        .service
        .update_message(serde_json::from_value(edit).unwrap(), false)
        .await
        .unwrap();
    assert_eq!(edited.revision, 1);

    let worker = start(dir.path(), 40 * DAY_MS);
    let world = World::quiet(&worker.store);
    assert_eq!(worker.pass(&world).await.results, 2);
    assert_eq!(worker.pass(&world).await.results, 0);
    let mut updates = world.updates.lock().unwrap().clone();
    updates.sort_by_key(|update| update["entry_id"].as_str().unwrap().to_string());
    assert_eq!(updates.len(), 2);
    for (update, (id, revision)) in updates.iter().zip([("r1", 2), ("r2", 1)]) {
        assert_eq!(update["session_id"], "s_1");
        assert_eq!(update["entry_id"], id);
        assert_eq!(update["revision"], revision);
        assert_eq!(update["session_metadata"], metadata);
        assert_eq!(update["timestamp"], DAY_MS);
        assert_eq!(
            update["message"]["details"]["output_removed"]["at"],
            40 * DAY_MS
        );
    }
}

/// An unobserved cut must still change the stored revision without publishing.
#[tokio::test]
async fn an_unobserved_cut_is_silent() {
    let dir = tempfile::tempdir().unwrap();
    let worker = old_chat(dir.path()).await;
    let mut world = World::quiet(&worker.store);
    world.observed = false;
    assert_eq!(worker.pass(&world).await.results, 1);
    assert!(world.updates.lock().unwrap().is_empty());
    assert_eq!(
        worker
            .store
            .get_entry("s_1", "r1")
            .await
            .unwrap()
            .unwrap()
            .revision(),
        1
    );
}

/// A stop at the last connection check must prevent the rename and its events.
#[tokio::test]
async fn the_switch_is_checked_at_the_rename() {
    let dir = tempfile::tempdir().unwrap();
    let worker = old_chat(dir.path()).await;
    let before = files(dir.path());
    let mut world = World::quiet(&worker.store);
    world.stop_at_rename = Some(1);
    let pass = worker.pass(&world).await;
    assert_eq!(pass.stopped, Some(Stop::SwitchedOff.to_string()));
    assert_eq!(pass.results, 0);
    assert_eq!(world.copied(), ["s_1"]);
    assert!(world.updates.lock().unwrap().is_empty());
    assert_eq!(files(dir.path()), before);
}

/// The second prepared copy needs its own final check, even after a successful swap.
#[tokio::test]
async fn stopping_at_the_second_rename_discards_only_the_second_copy() {
    let dir = tempfile::tempdir().unwrap();
    let first = start(dir.path(), DAY_MS);
    first.chat("s_1", Value::Null).await;
    first.chat("s_2", Value::Null).await;
    let worker = start(dir.path(), 40 * DAY_MS);
    let before = files(dir.path());
    let mut world = World::quiet(&worker.store);
    world.stop_at_rename = Some(2);
    let pass = worker.pass(&world).await;
    assert_eq!(world.copied(), ["s_1", "s_2"]);
    assert_eq!(pass.stopped, Some(Stop::SwitchedOff.to_string()));
    assert_eq!((pass.chats, pass.results), (1, 1));
    assert_eq!(world.updates.lock().unwrap().len(), 1);
    let after = files(dir.path());
    assert!(before.keys().eq(after.keys()), "no copy left");
    assert_eq!(
        before
            .values()
            .zip(after.values())
            .filter(|(old, new)| old != new)
            .count(),
        1
    );
}

/// Switching off during the first update must spare the next chat entirely.
#[tokio::test]
async fn a_pass_stops_between_two_chats() {
    let dir = tempfile::tempdir().unwrap();
    let first = start(dir.path(), DAY_MS);
    first.chat("s_1", Value::Null).await;
    first.chat("s_2", Value::Null).await;
    let worker = start(dir.path(), 40 * DAY_MS);
    let mut world = World::quiet(&worker.store);
    world.stop_after_update = true;
    let pass = worker.pass(&world).await;
    assert_eq!((pass.chats, pass.results), (1, 1));
    assert_eq!(pass.stopped, Some(Stop::SwitchedOff.to_string()));
    assert_eq!(world.copied().len(), 1);
    assert_eq!(world.updates.lock().unwrap().len(), 1);
    assert_eq!(
        worker
            .service
            .report_tool_output()
            .await
            .unwrap()
            .output
            .results,
        1
    );
}

/// Retrying a pass must not bump an already cut message a second time.
#[tokio::test]
async fn a_second_pass_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let worker = old_chat(dir.path()).await;
    worker.pass(&World::quiet(&worker.store)).await;
    let before = files(dir.path());
    let pass = worker.pass(&World::quiet(&worker.store)).await;
    assert_eq!((pass.chats, pass.results, pass.stopped), (0, 0, None));
    assert_eq!(files(dir.path()), before);
}

#[tokio::test]
async fn a_pass_that_must_not_start_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let worker = old_chat(dir.path()).await;
    let before = files(dir.path());

    let world = World::quiet(&worker.store);
    let pass = worker
        .service
        .delete_old_tool_output(&world, &world, MIN_TRANSCRIPT_BYTES)
        .await;
    assert_eq!(pass.stopped, Some(Stop::TooSmall.to_string()));

    let file = dir.path().join(switch::FILE_NAME);
    for text in [Some("{}"), Some("true"), None] {
        match text {
            Some(text) => std::fs::write(&file, text).unwrap(),
            None => std::fs::remove_file(&file).unwrap(),
        }
        let pass = worker.pass(&world).await;
        assert_eq!(pass.stopped, Some(Stop::SwitchedOff.to_string()));
    }
    world.happen(Meanwhile::Switch(false)).await;
    let pass = worker.pass(&world).await;
    assert_eq!(pass.stopped, Some(Stop::SwitchedOff.to_string()));

    let missing = || Err("remote error (function_not_found): no such function".to_string());
    for change in [
        Meanwhile::Asks(missing()),
        Meanwhile::Asks(Ok(json!({ "entries": [] }))),
        Meanwhile::Asks(Ok(json!({ "entries": [], "unreadable": 1 }))),
        Meanwhile::Holds(missing()),
    ] {
        let world = World::quiet(&worker.store);
        world.happen(change).await;
        let why = worker.pass(&world).await.stopped.expect("a reason");
        assert!(why.starts_with("it is not known which chats wait"), "{why}");
    }
    assert_eq!(files(dir.path()), before);
}

/// A configuration value alone must never start deletion.
#[tokio::test]
async fn a_setting_that_says_yes_deletes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let worker = old_chat(dir.path()).await;
    let before = files(dir.path());
    let world = World::quiet(&worker.store);
    std::fs::remove_file(dir.path().join(switch::FILE_NAME)).unwrap();
    let report = worker.service.report_tool_output().await.unwrap();
    assert!(!report.deletion_on);
    let pass = worker.pass(&world).await;
    assert_eq!(pass.stopped, Some(Stop::SwitchedOff.to_string()));
    assert_eq!(world.configuration_asked.load(Ordering::SeqCst), 0);
    assert_eq!(files(dir.path()), before);
}

/// The chat `s_1` below `p`, both old, in every state that keeps it.
#[tokio::test]
async fn a_chat_that_waits_or_is_below_one_that_does_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let first = start(dir.path(), DAY_MS);
    first.create("p", Value::Null).await;
    first.chat("s_1", json!({ "parent_session_id": "p" })).await;
    let worker = start(dir.path(), 40 * DAY_MS);
    let before = files(dir.path());
    for waiting in ["p", "s_1"] {
        let answered = json!({ "session_id": waiting, "question_id": "q", "state": "answered",
            "relay": { "state": "failed" } });
        let held = json!({ "pending": [{ "session_id": waiting }] });
        for change in [
            Meanwhile::Asks(asks(json!([ask(waiting, "open")]))),
            Meanwhile::Asks(asks(json!([ask(waiting, "expired")]))),
            Meanwhile::Asks(asks(json!([ask(waiting, "answering")]))),
            Meanwhile::Asks(asks(json!([answered]))),
            Meanwhile::Holds(Ok(held)),
        ] {
            let world = World::quiet(&worker.store);
            world.happen(change).await;
            let pass = worker.pass(&world).await;
            assert_eq!((pass.chats, pass.stopped), (0, None));
            assert_eq!(files(dir.path()), before);
        }
    }
    // A closed question keeps nothing. The sub-agent's last turns go too.
    let world = World::quiet(&worker.store);
    world
        .happen(Meanwhile::Asks(asks(json!([ask("s_1", "dismissed")]))))
        .await;
    assert_eq!(worker.pass(&world).await.results, 2);
}

/// Prevents: a card from before the harness kept a list of them losing its
/// chat's output while the person can still answer it.
#[tokio::test]
async fn a_card_nobody_settled_keeps_its_chat() {
    let dir = tempfile::tempdir().unwrap();
    let first = start(dir.path(), DAY_MS);
    first.chat("s_1", Value::Null).await;
    first.append("s_1", "card", card(), Value::Null).await;
    let worker = start(dir.path(), 40 * DAY_MS);
    let before = files(dir.path());

    let mut world = World::quiet(&worker.store);
    let pass = worker.pass(&world).await;
    assert_eq!((pass.chats, pass.stopped), (0, None));
    assert_eq!(files(dir.path()), before);
    // Or it would be copied in full every night.
    assert!(world.copied().is_empty());

    world.settlements = Value::Null;
    let why = worker.pass(&world).await.stopped.expect("a reason");
    assert!(why.contains("harness::ask::settlements"), "{why}");
    assert_eq!(files(dir.path()), before);

    world.settlements = json!({ "settlements": [{ "question_id": "q", "outcome": "answered" }] });
    assert_eq!(worker.pass(&world).await.chats, 1);
}

/// A fork has a copy of its source's card, which only the source's settlements
/// name.
#[tokio::test]
async fn a_fork_with_a_card_stays_and_is_not_copied() {
    let dir = tempfile::tempdir().unwrap();
    let first = start(dir.path(), DAY_MS);
    first.chat("s_1", Value::Null).await;
    first.append("s_1", "card", card(), Value::Null).await;
    let request = json!({ "session_id": "s_1", "entry_id": "card" });
    let (fork, _) = first
        .service
        .fork(serde_json::from_value(request).unwrap())
        .await
        .unwrap();
    // Two turns of its own, so that the copied results are old.
    let fork = fork.session_id.as_str();
    first.append(fork, "e_idem_u4", user(), Value::Null).await;
    first
        .append(fork, "a4", answer(), json!({ "turn_id": "t4" }))
        .await;
    first.append(fork, "e_idem_u5", user(), Value::Null).await;

    let worker = start(dir.path(), 40 * DAY_MS);
    let report = worker.service.report_tool_output().await.unwrap();
    assert_eq!(report.output.results, 3, "two of them in the fork");
    let before = worker.stored(fork).await;
    let mut world = World::quiet(&worker.store);
    world.settlements = json!({ "settlements": [{ "question_id": "q", "outcome": "answered" }] });
    let pass = worker.pass(&world).await;
    assert_eq!((pass.chats, pass.results, pass.stopped), (1, 1, None));
    assert_eq!(worker.stored(fork).await, before);
    assert_eq!(world.copied(), ["s_1"]);
}

/// A lost swap or a late stop must leave entries intact and publish nothing.
#[tokio::test]
async fn what_changes_while_a_chat_is_read_keeps_it() {
    let gone = || Err("remote error (function_not_found): no such function".to_string());
    let off = Some(Stop::SwitchedOff.to_string());
    let unknown = |error: &str| Some(Stop::CannotAsk(error.into()).to_string());
    let missing = "remote error (function_not_found): no such function";
    for (change, stopped) in [
        // A turn starts.
        (Meanwhile::Status("s_1", "working"), None),
        // One starts and ends, or a draft is kept: the file is another one.
        (Meanwhile::SameMeta("s_1"), None),
        (Meanwhile::Asks(asks(json!([ask("s_1", "open")]))), None),
        (
            Meanwhile::Holds(Ok(json!({ "pending": [{ "session_id": "s_1" }] }))),
            None,
        ),
        (Meanwhile::Switch(false), off),
        (
            Meanwhile::Asks(gone()),
            unknown(&format!("harness::ask::list: {missing}")),
        ),
        (
            Meanwhile::Holds(gone()),
            unknown(&format!("approval::list-pending: {missing}")),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let worker = old_chat(dir.path()).await;
        let entries = worker.stored("s_1").await.2;
        let world = World::quiet(&worker.store);
        *world.meanwhile.lock().unwrap() = Some(change);
        let pass = worker.pass(&world).await;
        assert!(world.meanwhile.lock().unwrap().is_none(), "it happened");
        assert_eq!((pass.chats, pass.stopped), (0, stopped));
        assert!(world.updates.lock().unwrap().is_empty());
        assert_eq!(worker.stored("s_1").await.2, entries);
        assert_eq!(files(dir.path()).len(), 1, "the copy is gone");
    }
}

#[tokio::test]
async fn what_happens_above_while_a_sub_agent_is_read_keeps_it() {
    for change in [
        Meanwhile::Status("p", "working"),
        Meanwhile::Asks(asks(json!([ask("p", "open")]))),
        Meanwhile::Holds(Ok(json!({ "pending": [{ "session_id": "p" }] }))),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let first = start(dir.path(), DAY_MS);
        // Old enough for a sub-agent, and the only chat with output.
        first.chat("s_1", json!({ "parent_session_id": "p" })).await;
        first.create("p", Value::Null).await;
        let worker = start(dir.path(), 4 * DAY_MS);
        let entries = worker.stored("s_1").await.2;

        // Whichever chat comes first, this is before `s_1` is written.
        let world = World::quiet(&worker.store);
        *world.meanwhile.lock().unwrap() = Some(change);
        let pass = worker.pass(&world).await;
        assert!(world.meanwhile.lock().unwrap().is_none(), "it happened");
        assert_eq!((pass.chats, pass.stopped), (0, None));
        assert_eq!(worker.stored("s_1").await.2, entries);

        let mut meta = world.meta("p").await;
        meta.status = serde_json::from_value(json!("done")).unwrap();
        worker.store.put_meta(&meta).await.unwrap();
        assert_eq!(worker.pass(&World::quiet(&worker.store)).await.results, 2);
    }
}

/// Prevents: a message to a chat waiting for as long as a worker that hangs.
#[tokio::test(start_paused = true)]
async fn the_last_look_gives_up_after_three_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let worker = old_chat(dir.path()).await;
    let before = files(dir.path());
    let world = World::quiet(&worker.store);
    *world.meanwhile.lock().unwrap() = Some(Meanwhile::Silence);

    let began = tokio::time::Instant::now();
    let pass = worker.pass(&world).await;
    let took = began.elapsed();
    assert!(took >= Duration::from_secs(3), "{took:?}");
    assert!(took < Duration::from_secs(4), "{took:?}");
    let why = Stop::CannotAsk("no answer in time".into()).to_string();
    assert_eq!((pass.chats, pass.stopped), (0, Some(why)));
    assert_eq!(world.copied(), ["s_1"], "it was the last look");
    assert_eq!(files(dir.path()), before);

    // The chat takes messages again.
    worker
        .append("s_1", "a3", answer(), json!({ "turn_id": "t3" }))
        .await;
}

/// Prevents: a rewrite dropping a line no version can read, with the whole
/// record an older version wrote right behind it.
#[tokio::test]
async fn a_chat_with_a_broken_line_is_counted_and_stays() {
    let dir = tempfile::tempdir().unwrap();
    let worker = old_chat(dir.path()).await;
    let path = dir.path().join("s_1.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let glued = format!("{{\"type\":\"entry\",\"entry\":{{\"id\":\"e_{}", lines[2]);
    lines.insert(2, glued);
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    let before = files(dir.path());

    let report = worker.service.report_tool_output().await.unwrap();
    assert_eq!((report.checked, report.output.results), (1, 1));
    let world = World::quiet(&worker.store);
    let pass = worker.pass(&world).await;
    assert_eq!((pass.chats, pass.stopped), (0, None));
    assert_eq!(files(dir.path()), before);
    assert!(world.copied().is_empty());
}

#[tokio::test]
async fn a_chat_with_a_line_of_another_version_stays_and_the_others_do_not() {
    use std::io::Write;

    let dir = tempfile::tempdir().unwrap();
    let first = start(dir.path(), DAY_MS);
    first.chat("s_1", Value::Null).await;
    first.chat("s_2", Value::Null).await;
    let path = dir.path().join("s_1.jsonl");
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    writeln!(file, "{}", json!({ "type": "a_later_record", "value": 1 })).unwrap();
    drop(file);
    let before = std::fs::read(&path).unwrap();

    let worker = start(dir.path(), 40 * DAY_MS);
    let pass = worker.pass(&World::quiet(&worker.store)).await;
    assert_eq!((pass.chats, pass.stopped), (1, None));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

/// Prevents: a chat somebody used again losing output by the age it had.
#[tokio::test]
async fn a_chat_used_lately_keeps_its_output() {
    let dir = tempfile::tempdir().unwrap();
    let worker = old_chat(dir.path()).await;
    worker
        .append("s_1", "a3", answer(), json!({ "turn_id": "t3" }))
        .await;
    worker.clock.0.store(60 * DAY_MS, Ordering::SeqCst);
    let before = files(dir.path());
    let pass = worker.pass(&World::quiet(&worker.store)).await;
    assert_eq!((pass.chats, pass.stopped), (0, None));
    assert_eq!(files(dir.path()), before);
}
