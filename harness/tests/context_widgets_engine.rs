//! `harness::context-widgets` and its event on a real engine (iii 0.28 or
//! later, as `isolated_engine_028` finds it; skipped without one, but not in
//! CI), with workers that know something of a conversation, that know
//! nothing, that are slow, and that fail.

#[path = "support/engine.rs"]
mod engine;

use engine::{Engine, isolated_engine_028, worker_options};

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use harness::config::WorkerConfig;
use harness::context_widgets::{Hub, LIST_ID, ON_CHANGED_ID, Timings};
use harness::deps::Deps;
use harness::events::TurnEvents;
use iii_sdk::{
    CallAction, CallRequest, Error, IIIClient, ObserverHandle, RegisterFunction, Source,
    register_worker,
};
use serde_json::{Value, json};
use tokio::sync::RwLock;

const QUICK: Timings = Timings {
    again: Duration::from_millis(800),
    within: Duration::from_millis(700),
    first: Duration::from_millis(250),
    settle: Duration::from_millis(30),
    registry: Duration::from_millis(50),
};

fn short(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// A worker with one widget for the Context, `<ns>::of`, and its event.
struct Shop {
    iii: Arc<IIIClient>,
    ns: String,
    asked: Arc<Mutex<Vec<String>>>,
    /// What it answers, and after how long; an error for `None`.
    says: Arc<Mutex<(Duration, Option<Value>)>>,
}

fn answer(line: &str) -> Option<Value> {
    Some(json!({ "params": { "line": line }, "line": line }))
}

impl Shop {
    async fn start(engine: &Engine, ns: &str, after: Duration, says: Option<Value>) -> Self {
        let iii = Arc::new(register_worker(&engine.url, worker_options(ns)));
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let says = Arc::new(Mutex::new((after, says)));
        let (sink, said) = (asked.clone(), says.clone());
        iii.register_function(
            format!("{ns}::of"),
            RegisterFunction::new_async(move |request: Value| {
                let session = request["session_id"].as_str().unwrap_or_default();
                sink.lock().unwrap().push(session.to_string());
                let (after, answer) = said.lock().unwrap().clone();
                async move {
                    tokio::time::sleep(after).await;
                    answer.ok_or_else(|| Error::Handler("the shop is closed".into()))
                }
            }),
        );
        iii.register_function(
            format!("{ns}::on-changed"),
            RegisterFunction::new(|event: Value| Ok::<_, Error>(event)).private(),
        );
        let widget = json!({ "id": "order", "places": ["context"],
            "context": { "of": format!("{ns}::of"), "on": format!("{ns}::on-changed") } });
        iii.register_function(
            format!("{ns}::native-ui"),
            RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({}))).metadata(
                json!({ "internal": true, "native_ui": { "v": 1, "widgets": [widget] } }),
            ),
        );
        iii.wait_until_registered(short(10_000)).await.unwrap();
        Self {
            iii,
            ns: ns.into(),
            asked,
            says,
        }
    }

    fn say(&self, after: Duration, says: Option<Value>) {
        *self.says.lock().unwrap() = (after, says);
    }

    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }

    /// How often it was asked about `session`.
    fn about(&self, session: &str) -> usize {
        let asked = self.asked.lock().unwrap();
        asked.iter().filter(|of| *of == session).count()
    }

    async fn tell(&self, event: Value) {
        let function_id = format!("{}::on-changed", self.ns);
        let request = CallRequest {
            function_id: function_id.clone(),
            payload: event,
            action: Some(CallAction::Void),
            timeout_ms: None,
        };
        until("the shop's event is observed", || {
            self.iii.is_observed(&function_id)
        })
        .await;
        self.iii.call(request).await.unwrap();
    }
}

async fn until(what: &str, mut holds: impl FnMut() -> bool) {
    let deadline = Instant::now() + short(10_000);
    while !holds() {
        assert!(Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(short(10)).await;
    }
}

struct Harness {
    engine: Engine,
    client: Arc<IIIClient>,
    told: Arc<Mutex<Vec<String>>>,
    observer: Option<ObserverHandle>,
    _iii: Arc<IIIClient>,
    _dir: tempfile::TempDir,
}

impl Harness {
    async fn start(timings: Timings) -> Option<Self> {
        let engine = isolated_engine_028().await?;
        let iii = Arc::new(register_worker(&engine.url, worker_options("harness")));
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let config = WorkerConfig {
            projects_file_path: path("projects.json"),
            folders_file_path: path("folders.json"),
            ..WorkerConfig::default()
        };
        let functions = harness::discovery::new_cell();
        let mut deps = Deps::new(
            iii.clone(),
            Arc::new(RwLock::new(Arc::new(config))),
            functions.clone(),
            harness::skills::new_cell(),
            TurnEvents::register(&iii),
            harness::hooks::HookRegistry::register(&iii),
        );
        deps.context_widgets = Hub::with_timings(timings);
        let deps = Arc::new(deps);
        harness::functions::register_all(&iii, &deps);
        harness::discovery::observe_function_changes(&iii, functions, 5_000);
        iii.wait_until_registered(short(10_000)).await.unwrap();
        let client = Arc::new(register_worker(&engine.url, worker_options("client")));
        let told: Arc<Mutex<Vec<String>>> = Arc::default();
        let sink = told.clone();
        client.register_function(
            "client::on-widgets",
            RegisterFunction::new(move |delivered: Value| {
                let session = delivered["output"]["session_id"].as_str();
                sink.lock().unwrap().push(session.unwrap_or("?").into());
                Ok::<_, Error>(json!({}))
            }),
        );
        client.wait_until_registered(short(10_000)).await.unwrap();
        // Registered, and not yet to be called: the engine takes a moment.
        let deadline = Instant::now() + short(10_000);
        let ready = || {
            let request = CallRequest::new(LIST_ID, json!({ "session_id": "probe" }));
            client.call(request)
        };
        while let Err(error) = ready().await {
            assert!(Instant::now() < deadline, "never ready: {error}");
            tokio::time::sleep(short(50)).await;
        }
        Some(Self {
            engine,
            client,
            told,
            observer: None,
            _iii: iii,
            _dir: dir,
        })
    }

    async fn observe(&mut self) {
        let source = Source::function(ON_CHANGED_ID);
        let observer = self.client.observe(source, "client::on-widgets");
        observer.ready().await.unwrap();
        self.observer = Some(observer);
    }

    async fn widgets(&self, session: &str) -> Vec<Value> {
        let answer = self.client.call(CallRequest {
            function_id: LIST_ID.into(),
            payload: json!({ "session_id": session }),
            action: None,
            timeout_ms: Some(10_000),
        });
        let answer = answer.await.unwrap();
        answer["widgets"].as_array().unwrap().clone()
    }

    async fn lines(&self, session: &str) -> Vec<String> {
        let widgets = self.widgets(session).await;
        let line = |widget: &Value| widget["line"].as_str().unwrap().to_string();
        widgets.iter().map(line).collect()
    }

    fn told(&self) -> Vec<String> {
        std::mem::take(&mut *self.told.lock().unwrap())
    }

    /// Until the harness knows of the workers there are.
    async fn lists(&self, lines: &[&str]) {
        let deadline = Instant::now() + short(10_000);
        while self.lines("probe").await != lines {
            assert!(Instant::now() < deadline, "never {lines:?}");
            tokio::time::sleep(short(100)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn who_knows_nothing_or_fails_is_left_out_and_one_ask_serves_all() {
    let Some(harness) = Harness::start(QUICK).await else {
        return;
    };
    let engine = &harness.engine;
    // A person without any of these workers sees nothing.
    assert_eq!(harness.widgets("s-1").await, [Value::Null; 0]);

    let shop = Shop::start(engine, "shop", short(0), answer("Mugs, 3 of 9")).await;
    let board = Shop::start(
        engine,
        "board",
        short(0),
        Some(json!({
            "params": { "id": 7 }, "line": "Checkout, 13 of 22", "quiet": false,
            "pip": { "done": 13, "all": 22, "text": "13 of 22 tickets are done" },
        })),
    )
    .await;
    let none = Shop::start(engine, "silent", short(0), Some(Value::Null)).await;
    let broken = Shop::start(engine, "broken", short(0), None).await;
    harness.lists(&["Checkout, 13 of 22", "Mugs, 3 of 9"]).await;
    // Those that say nothing are known too, once they are asked.
    while none.asked() == 0 || broken.asked() == 0 {
        harness.lists(&["Checkout, 13 of 22", "Mugs, 3 of 9"]).await;
        tokio::time::sleep(short(100)).await;
    }

    let widgets = harness.widgets("s-2").await;
    assert_eq!(
        widgets[0],
        json!({ "ns": "board", "widget": "order", "params": { "id": 7 },
            "line": "Checkout, 13 of 22", "quiet": false,
            "pip": { "done": 13, "all": 22, "text": "13 of 22 tickets are done" } })
    );
    let all = [&shop, &board, &none, &broken];
    // Nobody waits for one that is slow, so its ask may come after the answer. The first error of a process is: the SDK
    // reads the whole program for its backtrace.
    let asked = |session: &'static str| async move {
        until("all are asked", || all.iter().all(|s| s.about(session) > 0)).await;
        all.map(|shop| shop.about(session))
    };
    assert_eq!(asked("s-2").await, [1; 4]);
    // Ten at once and one after them: one ask each, and one answer for all.
    let many = (0..10).map(|_| harness.widgets("s-3"));
    for said in futures_util::future::join_all(many).await {
        assert_eq!(said, widgets);
    }
    assert_eq!(harness.widgets("s-3").await, widgets);
    assert_eq!(asked("s-3").await, [1; 4]);
    // Another conversation is asked about by itself, and this one again later.
    harness.widgets("s-4").await;
    assert_eq!([shop.about("s-4"), shop.about("s-3")], [1, 1]);
    tokio::time::sleep(QUICK.again).await;
    harness.widgets("s-3").await;
    assert_eq!([shop.about("s-4"), shop.about("s-3")], [1, 2]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_worker_holds_nobody_up_and_is_told_when_it_answers() {
    let Some(mut harness) = Harness::start(QUICK).await else {
        return;
    };
    let engine = &harness.engine;
    let _shop = Shop::start(engine, "shop", short(0), answer("Mugs")).await;
    let slow = Shop::start(engine, "slow", short(0), answer("Slow, 1")).await;
    harness.lists(&["Mugs", "Slow, 1"]).await;
    harness.observe().await;

    slow.say(short(500), answer("Slow, 2"));
    let began = Instant::now();
    assert_eq!(harness.lines("s-1").await, ["Mugs"]);
    assert!(began.elapsed() < short(480), "{:?}", began.elapsed());
    until("its answer is told", || {
        !harness.told.lock().unwrap().is_empty()
    })
    .await;
    assert_eq!(harness.told(), ["s-1"]);
    let asked = slow.asked();
    assert_eq!(harness.lines("s-1").await, ["Mugs", "Slow, 2"]);
    assert_eq!(slow.asked(), asked, "what it said was kept");

    // The next time what it said before stands meanwhile, and past its limit it is out.
    slow.say(short(5_000), answer("Slow, 3"));
    tokio::time::sleep(QUICK.again).await;
    assert_eq!(harness.lines("s-1").await, ["Mugs", "Slow, 2"]);
    until("it is out", || !harness.told.lock().unwrap().is_empty()).await;
    assert_eq!(harness.lines("s-1").await, ["Mugs"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_is_told_once_and_only_of_what_somebody_asked() {
    let Some(mut harness) = Harness::start(QUICK).await else {
        return;
    };
    let shop = Shop::start(&harness.engine, "shop", short(0), answer("Mugs")).await;
    harness.lists(&["Mugs"]).await;
    // Nobody observes: neither does the harness.
    tokio::time::sleep(short(200)).await;
    assert!(!shop.iii.is_observed("shop::on-changed"));
    harness.observe().await;
    until("it is observed", || {
        shop.iii.is_observed("shop::on-changed")
    })
    .await;

    harness.widgets("s-1").await;
    harness.widgets("s-2").await;
    let asked = Instant::now();
    for _ in 0..5 {
        shop.tell(json!({ "session_id": "s-1" })).await;
    }
    shop.tell(json!({ "session_id": "s-never" })).await;
    until("it is told", || !harness.told.lock().unwrap().is_empty()).await;
    // Not before it may be asked again, or the answer would be the old one.
    assert!(
        asked.elapsed() >= QUICK.again - short(50),
        "{:?}",
        asked.elapsed()
    );
    tokio::time::sleep(short(200)).await;
    assert_eq!(harness.told(), ["s-1"]);

    // One that names nobody is of every conversation asked about.
    tokio::time::sleep(QUICK.again).await;
    shop.tell(json!({})).await;
    tokio::time::sleep(QUICK.again + short(300)).await;
    let mut all = harness.told();
    all.sort();
    assert_eq!(all, ["probe", "s-1", "s-2"]);

    // A worker that comes, and one that leaves.
    let board = Shop::start(&harness.engine, "board", short(0), answer("Checkout")).await;
    until("a worker that came is told", || {
        harness.told.lock().unwrap().contains(&"s-1".to_string())
    })
    .await;
    assert_eq!(harness.lines("s-1").await, ["Checkout", "Mugs"]);
    tokio::time::sleep(QUICK.again).await;
    harness.told();
    board.iii.shutdown_async().await;
    until("a worker that left is told", || {
        harness.told.lock().unwrap().contains(&"s-1".to_string())
    })
    .await;
    assert_eq!(harness.lines("s-1").await, ["Mugs"]);

    // Nobody is there any more: the harness leaves the shop's event.
    harness.observer.take().unwrap().dispose().await.unwrap();
    until("it is left", || !shop.iii.is_observed("shop::on-changed")).await;
}
