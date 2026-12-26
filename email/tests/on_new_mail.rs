//! `email::on-new-mail` through an isolated real engine (`III_ENGINE_BIN`, on
//! an ephemeral 127.0.0.1 port; the test skips when it is not set): the
//! function is private with the `NewMailEvent` formats, the dispatcher calls
//! it only while it is observed and without waiting for targets, and iii
//! delivers each event to the observers whose filters on `input.account` and
//! `input.folder` match it.
//!
//! The listeners' marks are kept by this repository's own `state` worker
//! (`III_STATE_BIN`; the test skips when it is not set) in the email worker's
//! private namespace (`state::claim-namespace`, then `email::state::get` and
//! `email::state::compare-and-set`), never in a public scope, and outlive a
//! restart of `state`. A missing `state` worker, or one that refuses the claim,
//! leaves them in memory instead of failing; so does one without private
//! namespaces, the one case that needs a stand-in.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use email::events::Event;
use email::events::dispatcher::{Delivery, EngineDispatcher, EventDispatcher};
use email::events::new_mail::{self, NewMailEvent, ON_NEW_MAIL_FN};
use email::provider::imap::resume::{Mark, MarkStore, Place, Stored};
use email::provider::imap::state_marks::{STATE_SCOPE, StateMarks};
use iii_sdk::runtime::{IIIConnectionState, WorkerMetadata};
use iii_sdk::{
    CallRequest, Capture, IIIClient, InitOptions, RegisterFunction, Source, register_worker,
};
use serde_json::{Value, json};

const TARGET: &str = "support-bot::on-mail";

/// The program `variable` names. `None` (the test skips) without it, except
/// under `CI=true`, where CI provides it and a missing one must fail.
fn supplied(variable: &str) -> Option<PathBuf> {
    let binary = std::env::var_os(variable).map(PathBuf::from);
    assert!(
        binary.is_some() || std::env::var("CI").as_deref() != Ok("true"),
        "{variable} is unset under CI=true: CI provides it for these tests"
    );
    binary
}

struct RealEngine {
    child: Child,
    url: String,
    root: tempfile::TempDir,
}

impl RealEngine {
    async fn start() -> Option<Self> {
        let binary = supplied("III_ENGINE_BIN")?;
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("engine.yaml");
        std::fs::write(
            &config,
            format!(
                "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
            ),
        )
        .unwrap();
        let child = Command::new(binary)
            .args(["--no-update-check", "--config"])
            .arg(&config)
            .current_dir(root.path())
            .env("III_TELEMETRY_ENABLED", "false")
            .env("OTEL_ENABLED", "false")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let engine = Self {
            child,
            url: format!("ws://127.0.0.1:{port}"),
            root,
        };
        let probe = engine.client("engine-probe").await;
        tokio::time::timeout(Duration::from_secs(30), async {
            while call(&probe, "engine::functions::list", json!({}))
                .await
                .is_err()
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the engine answers");
        probe.shutdown_async().await;
        Some(engine)
    }

    async fn client(&self, name: &str) -> Arc<IIIClient> {
        let iii = register_worker(
            &self.url,
            InitOptions {
                metadata: Some(WorkerMetadata {
                    name: name.into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        tokio::time::timeout(Duration::from_secs(30), async {
            while iii.get_connection_state() != IIIConnectionState::Connected {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("connected to the engine");
        Arc::new(iii)
    }
}

impl Drop for RealEngine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// This repository's `state` worker, on the engine, with its default store:
/// files, here in the engine's directory.
struct RealState {
    child: Child,
}

impl RealState {
    async fn start(binary: &Path, engine: &RealEngine) -> Self {
        let root = engine.root.path();
        let config = root.join("state.yaml");
        let store = json!({ "adapter": { "name": "kv", "config": {
            "store_method": "file_based", "file_path": root.join("state"),
        } } });
        std::fs::write(&config, store.to_string()).unwrap();
        let child = Command::new(std::path::absolute(binary).unwrap())
            .arg("--config")
            .arg(&config)
            .args(["--url", &engine.url])
            .current_dir(root)
            .env("HOME", root)
            .env_remove("III_COMPOSE_DIR")
            .env("III_TELEMETRY_ENABLED", "false")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let state = Self { child };
        // `state::get` comes after the claim and the namespaces it restores.
        let probe = engine.client("state-probe").await;
        until_answers(&probe, "state::get").await;
        probe.shutdown_async().await;
        state
    }

    /// Stops it as `compose` does, with SIGTERM: it saves what it holds.
    async fn stop(mut self) {
        let pid = self.child.id().to_string();
        let sent = Command::new("kill").args(["-TERM", &pid]).status();
        assert!(sent.unwrap().success(), "SIGTERM reaches state");
        until("state stops", || self.child.try_wait().unwrap().is_some()).await;
    }
}

impl Drop for RealState {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, iii_sdk::Error> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(10_000),
    })
    .await
}

async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}"));
}

fn place(folder: &str) -> Place {
    Place {
        account: "support".into(),
        host: "imap.example.com".into(),
        port: 993,
        login: "help".into(),
        folder: folder.into(),
    }
}

fn mail(account: &str, folder: &str, uid: u32) -> Event {
    Event {
        account: account.into(),
        folder: folder.into(),
        uid,
        uid_validity: Some(7),
        message_id: Some(format!("<{uid}@mx.example.com>")),
        from: Some("alice@example.com".into()),
        subject: Some(format!("Ticket #{uid}")),
        snippet: Some("hello".into()),
        ts: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn on_new_mail_is_private_and_reaches_the_matching_observers() {
    let Some(engine) = RealEngine::start().await else {
        eprintln!("skipping: set III_ENGINE_BIN to run against a real engine");
        return;
    };
    let iii = engine.client("email").await;
    new_mail::register(&iii);
    let consumer = engine.client("support-bot").await;

    let row = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(row) = call(
                &consumer,
                "engine::functions::info",
                json!({ "function_id": ON_NEW_MAIL_FN }),
            )
            .await
            {
                return row;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("email::on-new-mail is registered");
    assert_eq!(row["private"], true, "{row}");
    assert!(row.get("args_format").is_none(), "takes no args: {row}");
    assert_eq!(row["request_schema"]["title"], "NewMailEvent", "{row}");
    assert_eq!(row["response_schema"]["title"], "NewMailEvent", "{row}");
    let refused = call(
        &consumer,
        ON_NEW_MAIL_FN,
        serde_json::to_value(NewMailEvent::from(mail("support", "INBOX", 0))).unwrap(),
    )
    .await
    .unwrap_err();
    assert!(refused.to_string().contains("FORBIDDEN"), "{refused}");

    let dispatcher = EngineDispatcher::new(iii.clone());
    // Unobserved: the dispatch makes no call.
    assert!(!iii.is_observed(ON_NEW_MAIL_FN));
    assert_eq!(
        dispatcher.dispatch(mail("support", "INBOX", 1)).await,
        Delivery::Unobserved,
        "nothing observes: no call"
    );
    // Nothing observes: a start's wait for the observers ends at its bound.
    let started = std::time::Instant::now();
    dispatcher.observers_known().await;
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_secs(2) && waited < Duration::from_secs(5),
        "the wait for observers is bounded at two seconds: {waited:?}"
    );

    let received: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = received.clone();
    consumer.register_function(
        TARGET,
        RegisterFunction::new_async(move |event: Value| {
            let log = log.clone();
            async move {
                // capture [output]: the event is the envelope's `output`.
                log.lock().unwrap().push(event["output"].clone());
                // A slow target: the dispatch does not wait for it.
                tokio::time::sleep(Duration::from_secs(2)).await;
                Ok::<_, iii_sdk::Error>(Value::Null)
            }
        }),
    );
    let observer = consumer.observe(
        Source::function(ON_NEW_MAIL_FN)
            .filters(json!({
                "input.account": { "$eq": "support" },
                "input.folder": { "$eq": "INBOX" },
            }))
            .capture([Capture::Output]),
        TARGET,
    );
    tokio::time::timeout(Duration::from_secs(10), observer.ready())
        .await
        .expect("observer answered")
        .expect("email::on-new-mail accepts an observer without args");
    until("the email worker sees the observer", || {
        iii.is_observed(ON_NEW_MAIL_FN)
    })
    .await;

    let started = Instant::now();
    // Observed: each call goes out, and the observer's filters pick.
    for (account, folder, uid) in [
        ("sales", "INBOX", 2),
        ("support", "Archive", 3),
        ("support", "INBOX", 4),
    ] {
        assert_eq!(
            dispatcher.dispatch(mail(account, folder, uid)).await,
            Delivery::Sent
        );
    }
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "the dispatch does not wait for targets"
    );
    until("the observer receives the matching event", || {
        !received.lock().unwrap().is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let events = received.lock().unwrap().clone();
    assert_eq!(
        events,
        vec![serde_json::to_value(NewMailEvent::from(mail("support", "INBOX", 4))).unwrap()]
    );

    observer.dispose().await.unwrap();
    until("the email worker sees the observer leave", || {
        !iii.is_observed(ON_NEW_MAIL_FN)
    })
    .await;
    assert_eq!(
        dispatcher.dispatch(mail("support", "INBOX", 5)).await,
        Delivery::Unobserved
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(received.lock().unwrap().len(), 1);

    consumer.shutdown_async().await;
    iii.shutdown_async().await;
}

/// A stand-in for a `state` older than private namespaces, which this
/// repository no longer builds: the public functions, no
/// `state::claim-namespace`. Returns what was written to it.
fn old_state(state: &IIIClient) -> Arc<Mutex<Vec<Value>>> {
    let written: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = written.clone();
    state.register_function(
        "state::set",
        RegisterFunction::new_async(move |input: Value| {
            let log = log.clone();
            async move {
                log.lock().unwrap().push(input);
                Ok::<_, iii_sdk::Error>(Value::Null)
            }
        }),
    );
    state.register_function(
        "state::get",
        RegisterFunction::new_async(|_: Value| async { Ok::<_, iii_sdk::Error>(Value::Null) }),
    );
    written
}

async fn until_answers(iii: &IIIClient, function_id: &str) {
    tokio::time::timeout(Duration::from_secs(30), async {
        while call(
            iii,
            function_id,
            json!({ "scope": "probe", "key": "probe" }),
        )
        .await
        .is_err()
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the state worker answers");
}

/// What `state` holds for `place`, read as this worker reads it.
async fn stored(iii: &IIIClient, place: &Place) -> Value {
    let request = json!({ "scope": STATE_SCOPE, "key": place.state_key() });
    call(iii, "email::state::get", request).await.unwrap()
}

/// Another writer of the namespace puts `value` where `expected` is.
async fn write(iii: &IIIClient, place: &Place, expected: Option<Value>, value: Value) {
    let mut request = json!({ "scope": STATE_SCOPE, "key": place.state_key(), "value": value });
    if let Some(expected) = expected {
        request["expected"] = expected;
    }
    let answer = call(iii, "email::state::compare-and-set", request).await;
    assert_eq!(answer.unwrap()["swapped"], true);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn marks_are_kept_in_the_private_namespace_and_missing_state_is_not_fatal() {
    let (Some(engine), Some(state_bin)) = (RealEngine::start().await, supplied("III_STATE_BIN"))
    else {
        eprintln!("skipping: set III_ENGINE_BIN and III_STATE_BIN to run against a real state");
        return;
    };
    let iii = engine.client("email").await;
    let marks = StateMarks::new(iii.clone());
    let mark = Mark {
        uid_validity: 7,
        uid: 42,
    };

    // No `state` worker: unreadable, and saving does not fail. What this
    // process saved still answers for the folder.
    assert_eq!(marks.load(&place("INBOX"), 7).await, Stored::Unreadable);
    marks.save(&place("INBOX"), mark).await;
    assert_eq!(marks.load(&place("INBOX"), 7).await, Stored::Mark(mark));
    assert_eq!(marks.load(&place("Archive"), 7).await, Stored::Unreadable);

    let state = RealState::start(&state_bin, &engine).await;

    // A store with nothing in memory claims the namespace, then reads it.
    let restarted = StateMarks::new(iii.clone());
    assert_eq!(
        restarted.load(&place("INBOX"), 7).await,
        Stored::Nothing,
        "nothing stored yet"
    );

    let newer = Mark { uid: 43, ..mark };
    marks.save(&place("INBOX"), newer).await;
    assert_eq!(stored(&iii, &place("INBOX")).await, json!(newer));
    assert_eq!(
        restarted.load(&place("INBOX"), 7).await,
        Stored::Mark(newer)
    );
    assert_eq!(
        restarted.load(&place("Archive"), 7).await,
        Stored::Nothing,
        "one mark per folder"
    );
    let mut moved = place("INBOX");
    moved.login = "sales".into();
    assert_eq!(
        restarted.load(&moved, 7).await,
        Stored::Nothing,
        "an account pointed at another mailbox does not read the old one's mark"
    );
    // The public functions do not reach the marks.
    for (function_id, request) in [
        (
            "state::get",
            json!({ "scope": STATE_SCOPE, "key": place("INBOX").state_key() }),
        ),
        ("state::list", json!({ "scope": STATE_SCOPE })),
    ] {
        let refused = call(&iii, function_id, request).await.unwrap_err();
        assert!(refused.to_string().contains("RESERVED_SCOPE"), "{refused}");
    }

    // A compare lost to another writer that got further keeps the higher
    // mark, in `state` and in memory.
    let ahead = Mark { uid: 45, ..mark };
    write(&iii, &place("INBOX"), Some(json!(newer)), json!(ahead)).await;
    restarted
        .save(&place("INBOX"), Mark { uid: 44, ..mark })
        .await;
    assert_eq!(stored(&iii, &place("INBOX")).await, json!(ahead));
    assert_eq!(
        restarted.load(&place("INBOX"), 7).await,
        Stored::Mark(ahead)
    );

    // An older listener still running beside its replacement saves a lower
    // mark: neither memory nor `state` moves back.
    let overlapping = StateMarks::new(iii.clone());
    overlapping.save(&place("Sent"), ahead).await;
    overlapping.save(&place("Sent"), mark).await;
    assert_eq!(stored(&iii, &place("Sent")).await, json!(ahead));
    assert_eq!(
        overlapping.load(&place("Sent"), 7).await,
        Stored::Mark(ahead)
    );

    // A value that is not a mark counts as nothing stored, and the next save
    // replaces it.
    write(&iii, &place("Drafts"), None, json!("garbage")).await;
    let fresh = StateMarks::new(iii.clone());
    assert_eq!(fresh.load(&place("Drafts"), 7).await, Stored::Nothing);
    fresh.save(&place("Drafts"), mark).await;
    assert_eq!(stored(&iii, &place("Drafts")).await, json!(mark));

    // `state` restarts, and a new email client has nothing in memory: the
    // mark is there, and still moves.
    iii.shutdown_async().await;
    state.stop().await;
    let _state = RealState::start(&state_bin, &engine).await;
    let iii = engine.client("email").await;
    let after = StateMarks::new(iii.clone());
    assert_eq!(after.load(&place("INBOX"), 7).await, Stored::Mark(ahead));
    let next = Mark { uid: 46, ..mark };
    after.save(&place("INBOX"), next).await;
    assert_eq!(stored(&iii, &place("INBOX")).await, json!(next));

    iii.shutdown_async().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_state_without_private_namespaces_leaves_marks_in_memory() {
    let Some(engine) = RealEngine::start().await else {
        eprintln!("skipping: set III_ENGINE_BIN to run against a real engine");
        return;
    };
    let iii = engine.client("email").await;
    let state = engine.client("state").await;
    let written = old_state(&state);
    until_answers(&iii, "state::get").await;

    let marks = StateMarks::new(iii.clone());
    let mark = Mark {
        uid_validity: 7,
        uid: 42,
    };
    assert_eq!(marks.load(&place("INBOX"), 7).await, Stored::Nothing);
    marks.save(&place("INBOX"), mark).await;
    assert_eq!(
        marks.load(&place("INBOX"), 7).await,
        Stored::Mark(mark),
        "kept in memory"
    );
    assert!(
        written.lock().unwrap().is_empty(),
        "never written to a public scope"
    );

    state.shutdown_async().await;
    iii.shutdown_async().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_state_that_refuses_the_claim_leaves_marks_in_memory() {
    let (Some(engine), Some(state_bin)) = (RealEngine::start().await, supplied("III_STATE_BIN"))
    else {
        eprintln!("skipping: set III_ENGINE_BIN and III_STATE_BIN to run against a real state");
        return;
    };
    let _state = RealState::start(&state_bin, &engine).await;
    // A worker that is not named `email` asks for the `email` namespace:
    // `state` refuses it (`FORBIDDEN`), as it would for good.
    let iii = engine.client("mailer").await;

    let marks = StateMarks::new(iii.clone());
    let mark = Mark {
        uid_validity: 7,
        uid: 42,
    };
    assert_eq!(
        marks.load(&place("INBOX"), 7).await,
        Stored::Nothing,
        "the refusal arrives through the engine as one: nothing to resume from, not unreadable"
    );
    marks.save(&place("INBOX"), mark).await;
    assert_eq!(
        marks.load(&place("INBOX"), 7).await,
        Stored::Mark(mark),
        "kept in memory"
    );
    // The scope is still public, and nothing was written to it.
    let request = json!({ "scope": STATE_SCOPE, "key": place("INBOX").state_key() });
    assert_eq!(
        call(&iii, "state::get", request).await.unwrap(),
        Value::Null,
        "never written to a public scope"
    );

    iii.shutdown_async().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restarted_worker_knows_the_observers_before_it_catches_up() {
    let Some(engine) = RealEngine::start().await else {
        eprintln!("skipping: set III_ENGINE_BIN to run against a real engine");
        return;
    };
    // The observer is there before the email worker (re)starts.
    let consumer = engine.client("support-bot").await;
    let received: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = received.clone();
    consumer.register_function(
        TARGET,
        RegisterFunction::new_async(move |event: Value| {
            let log = log.clone();
            async move {
                // capture [output]: the event is the envelope's `output`.
                log.lock().unwrap().push(event["output"].clone());
                Ok::<_, iii_sdk::Error>(Value::Null)
            }
        }),
    );
    let observer = consumer.observe(
        Source::function(ON_NEW_MAIL_FN).capture([Capture::Output]),
        TARGET,
    );

    let iii = engine.client("email").await;
    let dispatcher = EngineDispatcher::new(iii.clone());
    new_mail::register(&iii);
    // Until the engine answers the registration, a catch-up announcing would
    // reach nobody: a start's catch-up waits for the observers it reports.
    tokio::time::timeout(Duration::from_secs(10), dispatcher.observers_known())
        .await
        .expect("the wait is bounded");
    assert_eq!(
        dispatcher.dispatch(mail("support", "INBOX", 1)).await,
        Delivery::Sent,
        "the catch-up reaches the observer that was already there"
    );
    tokio::time::timeout(Duration::from_secs(10), observer.ready())
        .await
        .expect("observer answered")
        .expect("observer accepted");
    until(
        "the observer that was already there receives the event",
        || !received.lock().unwrap().is_empty(),
    )
    .await;
    assert_eq!(
        received.lock().unwrap().clone(),
        vec![serde_json::to_value(NewMailEvent::from(mail("support", "INBOX", 1))).unwrap()]
    );

    consumer.shutdown_async().await;
    iii.shutdown_async().await;
}
