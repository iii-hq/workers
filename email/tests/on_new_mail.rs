//! `email::on-new-mail` through an isolated real engine (`III_ENGINE_BIN`, on
//! an ephemeral 127.0.0.1 port; the test skips when it is not set): the
//! function is private with the `NewMailEvent` formats, the dispatcher calls
//! it only while it is observed and without waiting for targets, and iii
//! delivers each event to the observers whose filters on `input.account` and
//! `input.folder` match it. The listeners' marks are kept in the email
//! worker's private namespace of `state` (`state::claim-namespace`, then
//! `email::state::get` and `email::state::compare-and-set`), never in a public
//! scope; a missing `state` worker, one without private namespaces, or one
//! that refuses the claim, leaves them in memory instead of failing.

use std::collections::HashMap;
use std::net::TcpListener;
use std::path::PathBuf;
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

struct RealEngine {
    child: Child,
    url: String,
    _root: tempfile::TempDir,
}

impl RealEngine {
    /// `None` (the test skips) without `III_ENGINE_BIN`, except under
    /// `CI=true`, where CI installs the engine and a missing one must fail.
    async fn start() -> Option<Self> {
        let Some(binary) = std::env::var_os("III_ENGINE_BIN").map(PathBuf::from) else {
            assert!(
                std::env::var("CI").as_deref() != Ok("true"),
                "III_ENGINE_BIN is unset under CI=true: CI installs the engine for these tests"
            );
            return None;
        };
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
            _root: root,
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

/// What a stand-in `state` worker holds and was asked.
#[derive(Default)]
struct StateRecord {
    /// Public scopes, by `(scope, key)`.
    public: Mutex<HashMap<(String, String), Value>>,
    public_writes: Mutex<Vec<Value>>,
    /// Each claim: the caller's worker name and the request.
    claims: Mutex<Vec<(Option<String>, Value)>>,
    /// The claimed scopes and their keys.
    private: Mutex<HashMap<(String, String), Value>>,
    compare_and_sets: Mutex<Vec<Value>>,
}

fn scope_key(input: &Value) -> (String, String) {
    (
        input["scope"].as_str().unwrap().to_string(),
        input["key"].as_str().unwrap().to_string(),
    )
}

/// Whether a claim reserved `scope`.
fn claimed(record: &StateRecord, scope: &str) -> bool {
    let claims = record.claims.lock().unwrap();
    claims.iter().any(|(_, claim)| {
        claim["scopes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == scope)
    })
}

fn refused(code: &str) -> iii_sdk::Error {
    iii_sdk::Error::Handler(format!("{code}: refused by the stand-in state worker"))
}

/// A stand-in `state` worker on the stock contract (`state/src/functions.rs`):
/// public `state::get` / `state::set` (`{ scope, key[, value] }`, the raw value
/// or null back) and, with `claims`, `state::claim-namespace`. A claim names
/// the caller's own worker (`functions_prefix`) and its scopes; the first one
/// registers `<prefix>::state::{get, list, compare-and-set}`, later ones are a
/// no-op. Claimed scopes leave the public functions. `compare-and-set` takes
/// `{ scope, key, value[, expected][, durable] }`, writes when `expected`
/// (absent: nothing) is what is stored, and answers
/// `{ swapped, current?, durable }`.
fn stand_in_state(state: &Arc<IIIClient>, claims: bool) -> Arc<StateRecord> {
    let record = Arc::new(StateRecord::default());
    let kept = record.clone();
    state.register_function(
        "state::set",
        RegisterFunction::new_async(move |input: Value| {
            let kept = kept.clone();
            async move {
                let key = scope_key(&input);
                if claimed(&kept, &key.0) {
                    return Err(refused("RESERVED_SCOPE"));
                }
                kept.public_writes.lock().unwrap().push(input.clone());
                kept.public
                    .lock()
                    .unwrap()
                    .insert(key, input["value"].clone());
                Ok::<_, iii_sdk::Error>(Value::Null)
            }
        }),
    );
    let kept = record.clone();
    state.register_function(
        "state::get",
        RegisterFunction::new_async(move |input: Value| {
            let kept = kept.clone();
            async move {
                let key = scope_key(&input);
                if claimed(&kept, &key.0) {
                    return Err(refused("RESERVED_SCOPE"));
                }
                let public = kept.public.lock().unwrap();
                Ok::<_, iii_sdk::Error>(public.get(&key).cloned().unwrap_or(Value::Null))
            }
        }),
    );
    if !claims {
        return record;
    }
    let kept = record.clone();
    let client = state.clone();
    state.register_function(
        "state::claim-namespace",
        RegisterFunction::new_async(move |input: Value| {
            let kept = kept.clone();
            let client = client.clone();
            async move {
                let caller = iii_sdk::current_invocation()
                    .and_then(|ctx| ctx.caller)
                    .and_then(|caller| caller.worker_name);
                let prefix = input["functions_prefix"].as_str().unwrap().to_string();
                if caller.as_deref() != Some(prefix.as_str()) {
                    return Err(refused("FORBIDDEN"));
                }
                let first = kept.claims.lock().unwrap().is_empty();
                // The engine stamps the caller's id into the payload too.
                let mut request = input.clone();
                request.as_object_mut().unwrap().remove("_caller_worker_id");
                kept.claims.lock().unwrap().push((caller, request));
                if first {
                    register_private_accessors(&client, &kept, &prefix);
                }
                Ok::<_, iii_sdk::Error>(json!({
                    "claimed": first,
                    "scopes": input["scopes"],
                    "functions": [
                        format!("{prefix}::state::get"),
                        format!("{prefix}::state::list"),
                        format!("{prefix}::state::compare-and-set"),
                    ],
                }))
            }
        }),
    );
    record
}

fn register_private_accessors(state: &IIIClient, record: &Arc<StateRecord>, prefix: &str) {
    let kept = record.clone();
    state.register_function(
        format!("{prefix}::state::get"),
        RegisterFunction::new_async(move |input: Value| {
            let kept = kept.clone();
            async move {
                let key = scope_key(&input);
                if !claimed(&kept, &key.0) {
                    return Err(refused("INVALID_SCOPE"));
                }
                let private = kept.private.lock().unwrap();
                Ok::<_, iii_sdk::Error>(private.get(&key).cloned().unwrap_or(Value::Null))
            }
        }),
    );
    let kept = record.clone();
    state.register_function(
        format!("{prefix}::state::list"),
        RegisterFunction::new_async(move |input: Value| {
            let kept = kept.clone();
            async move {
                let scope = input["scope"].as_str().unwrap().to_string();
                if !claimed(&kept, &scope) {
                    return Err(refused("INVALID_SCOPE"));
                }
                let private = kept.private.lock().unwrap();
                let values: Vec<Value> = private
                    .iter()
                    .filter(|((s, _), _)| *s == scope)
                    .map(|(_, value)| value.clone())
                    .collect();
                Ok::<_, iii_sdk::Error>(json!(values))
            }
        }),
    );
    let kept = record.clone();
    state.register_function(
        format!("{prefix}::state::compare-and-set"),
        RegisterFunction::new_async(move |input: Value| {
            let kept = kept.clone();
            async move {
                let key = scope_key(&input);
                if !claimed(&kept, &key.0) {
                    return Err(refused("INVALID_SCOPE"));
                }
                kept.compare_and_sets.lock().unwrap().push(input.clone());
                let durable = input["durable"] == Value::Bool(true);
                let mut private = kept.private.lock().unwrap();
                let current = private.get(&key).cloned().unwrap_or(Value::Null);
                let expected = input.get("expected").cloned().unwrap_or(Value::Null);
                if expected != current {
                    return Ok::<_, iii_sdk::Error>(json!({
                        "swapped": false, "current": current, "durable": durable,
                    }));
                }
                match &input["value"] {
                    // A swap to `null` deletes.
                    Value::Null => private.remove(&key),
                    value => private.insert(key, value.clone()),
                };
                Ok(json!({ "swapped": true, "durable": durable }))
            }
        }),
    );
}

async fn until_answers(iii: &IIIClient, function_id: &str) {
    tokio::time::timeout(Duration::from_secs(10), async {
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
    .expect("the stand-in state worker answers");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn marks_are_kept_in_the_private_namespace_and_missing_state_is_not_fatal() {
    let Some(engine) = RealEngine::start().await else {
        eprintln!("skipping: set III_ENGINE_BIN to run against a real engine");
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

    let state = engine.client("state").await;
    let record = stand_in_state(&state, true);
    until_answers(&iii, "state::get").await;
    let private = |place: &Place| {
        let private = record.private.lock().unwrap();
        private
            .get(&(STATE_SCOPE.to_string(), place.state_key()))
            .cloned()
    };

    // A store with nothing in memory claims the namespace, then reads it.
    let restarted = StateMarks::new(iii.clone());
    assert_eq!(
        restarted.load(&place("INBOX"), 7).await,
        Stored::Nothing,
        "nothing stored yet"
    );
    {
        let claims = record.claims.lock().unwrap();
        assert_eq!(claims.len(), 1, "claimed once");
        assert_eq!(
            claims[0],
            (
                Some("email".to_string()),
                json!({ "functions_prefix": "email", "scopes": [STATE_SCOPE] })
            )
        );
    }
    restarted.load(&place("Archive"), 7).await;
    assert_eq!(
        record.claims.lock().unwrap().len(),
        1,
        "once per process start"
    );

    let newer = Mark { uid: 43, ..mark };
    marks.save(&place("INBOX"), newer).await;
    assert_eq!(private(&place("INBOX")), Some(json!(newer)));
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
    let read = call(
        &iii,
        "state::get",
        json!({ "scope": STATE_SCOPE, "key": place("INBOX").state_key() }),
    )
    .await;
    assert!(read.is_err(), "{read:?}");

    // A compare lost to another writer that got further keeps the higher
    // mark, in `state` and in memory.
    let ahead = Mark { uid: 45, ..mark };
    record.private.lock().unwrap().insert(
        (STATE_SCOPE.to_string(), place("INBOX").state_key()),
        json!(ahead),
    );
    restarted
        .save(&place("INBOX"), Mark { uid: 44, ..mark })
        .await;
    assert_eq!(private(&place("INBOX")), Some(json!(ahead)));
    assert_eq!(
        restarted.load(&place("INBOX"), 7).await,
        Stored::Mark(ahead)
    );

    // An older listener still running beside its replacement saves a lower
    // mark: neither memory nor `state` moves back.
    let overlapping = StateMarks::new(iii.clone());
    overlapping.save(&place("Sent"), ahead).await;
    overlapping.save(&place("Sent"), mark).await;
    assert_eq!(private(&place("Sent")), Some(json!(ahead)));
    assert_eq!(
        overlapping.load(&place("Sent"), 7).await,
        Stored::Mark(ahead)
    );

    // A value that is not a mark counts as nothing stored, and the next save
    // replaces it.
    record.private.lock().unwrap().insert(
        (STATE_SCOPE.to_string(), place("Drafts").state_key()),
        json!("garbage"),
    );
    let fresh = StateMarks::new(iii.clone());
    assert_eq!(fresh.load(&place("Drafts"), 7).await, Stored::Nothing);
    fresh.save(&place("Drafts"), mark).await;
    assert_eq!(private(&place("Drafts")), Some(json!(mark)));

    // Every write went through the private compare-and-set; none to a
    // public scope.
    assert!(record.public_writes.lock().unwrap().is_empty());
    let writes = record.compare_and_sets.lock().unwrap().clone();
    assert!(!writes.is_empty());
    assert!(
        writes.iter().all(|w| w["scope"] == STATE_SCOPE),
        "{writes:?}"
    );

    state.shutdown_async().await;
    iii.shutdown_async().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_state_without_private_namespaces_leaves_marks_in_memory() {
    let Some(engine) = RealEngine::start().await else {
        eprintln!("skipping: set III_ENGINE_BIN to run against a real engine");
        return;
    };
    let iii = engine.client("email").await;
    // An older `state`: the public functions, no `state::claim-namespace`.
    let state = engine.client("state").await;
    let record = stand_in_state(&state, false);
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
        record.public_writes.lock().unwrap().is_empty(),
        "never written to a public scope"
    );
    assert!(record.public.lock().unwrap().is_empty());

    state.shutdown_async().await;
    iii.shutdown_async().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_state_that_refuses_the_claim_leaves_marks_in_memory() {
    let Some(engine) = RealEngine::start().await else {
        eprintln!("skipping: set III_ENGINE_BIN to run against a real engine");
        return;
    };
    // A worker that is not named `email` asks for the `email` namespace:
    // `state` refuses it (`FORBIDDEN`), as it would for good.
    let iii = engine.client("mailer").await;
    let state = engine.client("state").await;
    let record = stand_in_state(&state, true);
    until_answers(&iii, "state::get").await;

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
    assert!(record.claims.lock().unwrap().is_empty(), "nothing claimed");
    assert!(record.compare_and_sets.lock().unwrap().is_empty());
    assert!(record.private.lock().unwrap().is_empty());
    assert!(
        record.public_writes.lock().unwrap().is_empty(),
        "never written to a public scope"
    );

    state.shutdown_async().await;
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
