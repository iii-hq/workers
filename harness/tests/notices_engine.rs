//! Notices against a real iii engine: approval-gate's event reaches the harness
//! as an observed call, the harness decides, and every console hears it as an
//! observer of `harness::notices::on-changed`.
//!
//! Skipped without an iii engine binary (`III_ENGINE_BIN`, or `iii` on PATH),
//! except in CI. `III_TEST_ENGINE_PORT` picks the engine's port. The waits are
//! the real ones, so the tests take some seconds.

#[path = "support/backends.rs"]
mod backends;
#[path = "support/engine.rs"]
mod engine;

use backends::{Store, stub_backends};
use engine::{Engine, isolated_engine, worker_options};

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::TurnEvents;
use harness::needs_you::approvals::{CREATED_FN, LIST_PENDING_FN, RESOLVED_FN};
use harness::notices::{LIST_ID, ON_CHANGED_FN, PRESENT_ID, SHOWN_ID};
use iii_sdk::{
    CallRequest, Capture, IIIClient, ObserverHandle, ObserverState, RegisterFunction, Source,
    register_worker,
};
use serde_json::{Value, json};
use tokio::sync::RwLock;

const CHAT: &str = "s_main";
const SECOND: Duration = Duration::from_secs(1);

type Calls = Arc<Mutex<Vec<Value>>>;

async fn until(what: &str, most: Duration, is: impl Fn() -> bool) {
    let end = Instant::now() + most;
    while !is() {
        assert!(Instant::now() < end, "not within {most:?}: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn call(client: &IIIClient, function_id: &str, payload: Value) -> Value {
    let request = CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(10_000),
    };
    let answer = client.call(request).await;
    answer.unwrap_or_else(|error| panic!("{function_id}: {error}"))
}

/// approval-gate, as far as the harness sees it.
struct Gate {
    client: IIIClient,
    held: Calls,
}

impl Gate {
    async fn connect(url: &str) -> Self {
        let client = register_worker(url, worker_options("test-gate"));
        for id in [CREATED_FN, RESOLVED_FN] {
            client.register_function(
                id,
                RegisterFunction::new(|event: Value| Ok::<_, iii_sdk::Error>(event)),
            );
        }
        let held = Calls::default();
        let pending = held.clone();
        client.register_function(
            LIST_PENDING_FN,
            RegisterFunction::new(move |_: Value| {
                let pending = pending.lock().unwrap().clone();
                Ok::<_, iii_sdk::Error>(json!({ "pending": pending }))
            }),
        );
        client
            .wait_until_registered(5 * SECOND)
            .await
            .expect("gate registered");
        Self { client, held }
    }

    /// A call in [`CHAT`] waits for the person.
    async fn hold(&self) {
        let record = json!({ "session_id": CHAT, "function_call_id": "fc_1",
                             "function_id": "orders::refund" });
        self.held.lock().unwrap().push(record.clone());
        call(&self.client, CREATED_FN, record).await;
    }

    /// The person allowed it.
    async fn resolve(&self) {
        let record = self.held.lock().unwrap().pop().expect("a held call");
        call(&self.client, RESOLVED_FN, record).await;
    }
}

/// The harness with its notices, and approval-gate, on an engine of their own.
struct Bench {
    engine: Engine,
    gate: Gate,
    _harness: Arc<IIIClient>,
    _backends: IIIClient,
}

impl Bench {
    async fn start(cfg: WorkerConfig) -> Option<Self> {
        let Some(engine) = isolated_engine().await else {
            eprintln!("skipped: no iii engine binary");
            return None;
        };
        let store = Store::default();
        let backends = stub_backends(&engine.url, &store).await;
        let gate = Gate::connect(&engine.url).await;

        let iii = Arc::new(register_worker(&engine.url, worker_options("test-harness")));
        let cfg = WorkerConfig {
            session_timeout_ms: 5_000,
            dispatch_timeout_ms: 5_000,
            ..cfg
        };
        let deps = Arc::new(Deps::new(
            iii.clone(),
            Arc::new(RwLock::new(Arc::new(cfg))),
            harness::discovery::new_cell(),
            harness::skills::new_cell(),
            TurnEvents::register(&iii),
            harness::hooks::HookRegistry::register(&iii),
        ));
        harness::functions::register_all(&iii, &deps);
        harness::notices::register(&deps);
        harness::needs_you::approvals::register(&deps);
        iii.wait_until_registered(10 * SECOND)
            .await
            .expect("harness registered");
        until("the harness observes approval-gate", 10 * SECOND, || {
            gate.client.is_observed(CREATED_FN) && gate.client.is_observed(RESOLVED_FN)
        })
        .await;
        Some(Self {
            engine,
            gate,
            _harness: iii,
            _backends: backends,
        })
    }
}

/// A console on one device: it hears what every console hears.
struct Console {
    device: &'static str,
    client: IIIClient,
    heard: Calls,
    _observer: ObserverHandle,
}

impl Console {
    async fn open(bench: &Bench, device: &'static str, used_at_ms_ago: u64) -> Self {
        let client = register_worker(&bench.engine.url, worker_options(device));
        let heard = Calls::default();
        let target = format!("{device}::on-notice");
        let hears = heard.clone();
        client.register_function(
            &target,
            RegisterFunction::new(move |delivered: Value| {
                hears.lock().unwrap().push(delivered["output"].clone());
                Ok::<_, iii_sdk::Error>(json!({}))
            }),
        );
        client
            .wait_until_registered(5 * SECOND)
            .await
            .expect("console registered");
        let source = Source::function(ON_CHANGED_FN).capture([Capture::Output]);
        let observer = client.observe(source, target.as_str());
        until("the console observes the notices", 10 * SECOND, || {
            observer.state() == ObserverState::Active
        })
        .await;
        // `ok` is false until the harness has read what it had told.
        let present = json!({ "device_id": device, "used_at_ms_ago": used_at_ms_ago });
        let end = Instant::now() + 10 * SECOND;
        while call(&client, PRESENT_ID, present.clone()).await["ok"] != true {
            assert!(Instant::now() < end, "the notices did not start");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Self {
            device,
            client,
            heard,
            _observer: observer,
        }
    }

    fn heard(&self) -> Vec<Value> {
        self.heard.lock().unwrap().clone()
    }

    async fn hears(&self, events: usize, most: Duration) {
        let what = format!("{} hears {events} events", self.device);
        until(&what, most, || self.heard().len() >= events).await;
    }

    async fn says_it_showed(&self, notice: &Value) {
        let shown = json!({ "device_id": self.device, "id": notice["id"],
                            "revision": notice["revision"] });
        assert_eq!(call(&self.client, SHOWN_ID, shown).await["ok"], true);
    }
}

/// The devices that were told to make the sound, one after the other.
fn rings(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|event| event["ring"].as_str())
        .collect()
}

// Prevents: two sounds for one approval, one that keeps ringing though it was
// shown, one that stays after it was settled elsewhere, and a word of the held
// call on its way to a console.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_approval_rings_once_and_goes_from_every_console() {
    let Some(bench) = Bench::start(WorkerConfig::default()).await else {
        return;
    };
    let desk = Console::open(&bench, "desk", 0).await;
    let laptop = Console::open(&bench, "laptop", 300_000).await;

    bench.gate.hold().await;
    desk.hears(1, 10 * SECOND).await;
    laptop.hears(1, 10 * SECOND).await;
    let event = desk.heard()[0].clone();
    let notice = &event["notice"];
    assert!(notice["id"].is_string() && notice["revision"].is_u64() && notice["at_ms"].is_i64());
    assert_eq!(
        event,
        json!({
            "op": "show", "ring": "desk", "show_on": "all",
            "notice": { "id": notice["id"], "revision": notice["revision"],
                "news": notice["revision"], "at_ms": notice["at_ms"],
                "kind": "needs-you", "asks": "approval", "session_id": CHAT },
        })
    );
    desk.says_it_showed(notice).await;

    // Longer than a device has to say so before the next one is asked.
    tokio::time::sleep(12 * SECOND).await;
    assert_eq!(desk.heard(), std::slice::from_ref(&event));
    assert_eq!(laptop.heard(), std::slice::from_ref(&event));

    bench.gate.resolve().await;
    for console in [&desk, &laptop] {
        console.hears(2, 10 * SECOND).await;
        let gone = &console.heard()[1];
        assert_eq!(gone["op"], "take-back", "{gone}");
        assert_eq!(gone["notice"]["id"], notice["id"]);
        assert_eq!(rings(&console.heard()), ["desk"]);
    }
    let open = call(&laptop.client, LIST_ID, json!({})).await;
    assert_eq!(open["notices"], json!([]));
}

// Prevents: a notice nobody hears, because the device that was asked is closed
// or asleep.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_next_device_rings_when_the_first_does_not_say_that_it_showed_it() {
    let Some(bench) = Bench::start(WorkerConfig::default()).await else {
        return;
    };
    let desk = Console::open(&bench, "desk", 0).await;
    let laptop = Console::open(&bench, "laptop", 300_000).await;

    bench.gate.hold().await;
    laptop.hears(2, 20 * SECOND).await;
    let heard = laptop.heard();
    assert_eq!(rings(&heard), ["desk", "laptop"]);
    assert_eq!(heard[1]["notice"]["id"], heard[0]["notice"]["id"]);
    assert_eq!(heard[1]["notice"]["news"], heard[0]["notice"]["news"]);
    desk.hears(2, 10 * SECOND).await;
    assert_eq!(rings(&desk.heard()), ["desk", "laptop"]);
}

const SETTINGS_FN: &str = "notifications::settings::get";
const SWITCHED_FN: &str = "notifications::on-settings-changed";

/// `notifications`, as far as the harness sees it.
struct Switches {
    client: IIIClient,
    /// `None`: it never answers.
    how: Arc<Mutex<Option<&'static str>>>,
    asked: Calls,
}

impl Switches {
    async fn connect(bench: &Bench, how: Option<&'static str>) -> Self {
        let client = register_worker(&bench.engine.url, worker_options("test-notifications"));
        let how = Arc::new(Mutex::new(how));
        let asked = Calls::default();
        let (says, asks) = (how.clone(), asked.clone());
        client.register_function(
            SETTINGS_FN,
            RegisterFunction::new_async(move |request: Value| {
                let how = *says.lock().unwrap();
                asks.lock().unwrap().push(request);
                async move {
                    let Some(how) = how else {
                        tokio::time::sleep(60 * SECOND).await;
                        return Ok(Value::Null);
                    };
                    let holds = json!({ "on": how == "loud", "by": "chat", "how": how });
                    Ok::<_, iii_sdk::Error>(json!({ "session_id": CHAT, "holds": holds }))
                }
            }),
        );
        client.register_function(
            SWITCHED_FN,
            RegisterFunction::new(|event: Value| Ok::<_, iii_sdk::Error>(event)),
        );
        client
            .wait_until_registered(5 * SECOND)
            .await
            .expect("notifications registered");
        until("the harness observes the switches", 10 * SECOND, || {
            client.is_observed(SWITCHED_FN)
        })
        .await;
        Self { client, how, asked }
    }

    async fn switch(&self, how: &'static str) {
        *self.how.lock().unwrap() = Some(how);
        let event = json!({ "session_id": CHAT, "now": { "mode": "on" } });
        call(&self.client, SWITCHED_FN, event).await;
    }
}

// Prevents: a sound for a conversation that is off, and an approval nobody hears
// of once it is on again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_off_rings_once_when_it_is_switched_on() {
    let Some(bench) = Bench::start(WorkerConfig::default()).await else {
        return;
    };
    let switches = Switches::connect(&bench, Some("silent")).await;
    let desk = Console::open(&bench, "desk", 0).await;

    bench.gate.hold().await;
    until("it is asked", 10 * SECOND, || {
        !switches.asked.lock().unwrap().is_empty()
    })
    .await;
    let asked = switches.asked.lock().unwrap()[0].clone();
    assert_eq!(
        (&asked["session_id"], &asked["topic"]),
        (&json!(CHAT), &json!("needs-you"))
    );
    tokio::time::sleep(2 * SECOND).await;
    assert_eq!(desk.heard(), Vec::<Value>::new());

    // Called by hand, the target is not believed.
    let by_hand = json!({ "observer_id": "o", "activation_id": "a", "function_id": SWITCHED_FN,
                          "invocation_id": "i", "outcome": "ok", "output": {} });
    let answer = desk.client.call(CallRequest {
        function_id: harness::notices::ON_SWITCHED_ID.into(),
        payload: by_hand,
        action: None,
        timeout_ms: Some(5_000),
    });
    assert_ne!(answer.await.unwrap_or_default()["ok"], true);

    switches.switch("loud").await;
    desk.hears(1, 10 * SECOND).await;
    desk.says_it_showed(&desk.heard()[0]["notice"]).await;
    switches.switch("loud").await;
    tokio::time::sleep(4 * SECOND).await;
    assert_eq!(rings(&desk.heard()), ["desk"]);

    // Off again: it goes from the console.
    switches.switch("silent").await;
    desk.hears(2, 10 * SECOND).await;
    assert_eq!(desk.heard()[1]["op"], "take-back");
}

// Prevents: a worker that hangs, and an approval that waits in silence for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_an_answer_it_rings_all_the_same() {
    let Some(bench) = Bench::start(WorkerConfig::default()).await else {
        return;
    };
    let _switches = Switches::connect(&bench, None).await;
    let desk = Console::open(&bench, "desk", 0).await;
    bench.gate.hold().await;
    desk.hears(1, 6 * SECOND).await;
    let event = &desk.heard()[0];
    assert_eq!(rings(&desk.heard()), ["desk"]);
    assert!(event["notice"].get("quiet").is_none());
}
