//! Notices against a real iii engine: approval-gate's event reaches the harness
//! as an observed call, the harness decides, and every console hears it as an
//! observer of `harness::notices::on-changed`. With nobody at a device, a
//! function of another worker brings it to the phone.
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

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::TurnEvents;
use harness::needs_you::approvals::{CREATED_FN, LIST_PENDING_FN, RESOLVED_FN};
use harness::notices::{
    LIST_ID, NoticesConfig, ON_CHANGED_FN, PRESENT_ID, PhoneChoice, SCOPE, SHOWN_ID,
};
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
    let answer = try_call(client, function_id, payload).await;
    answer.unwrap_or_else(|error| panic!("{function_id}: {error}"))
}

async fn try_call(
    client: &IIIClient,
    function_id: &str,
    payload: Value,
) -> Result<Value, iii_sdk::Error> {
    let request = CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(10_000),
    };
    client.call(request).await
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

    /// A call in [`CHAT`] waits for the person, from the time in the answer on.
    async fn hold(&self) -> u64 {
        let since = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap();
        let since = u64::try_from(since.as_millis()).unwrap();
        let record = json!({ "session_id": CHAT, "function_call_id": "fc_1",
                             "function_id": "orders::refund", "pending_at": since });
        self.held.lock().unwrap().push(record.clone());
        call(&self.client, CREATED_FN, record).await;
        since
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
    store: Store,
    gate: Gate,
    _harness: Arc<IIIClient>,
    _backends: IIIClient,
}

impl Bench {
    async fn start(cfg: WorkerConfig) -> Option<Self> {
        Self::start_with(cfg, false).await
    }

    /// `catalogue`: the harness knows which functions there are, as after its
    /// own start; without, it learns from a call that one is missing.
    async fn start_with(cfg: WorkerConfig, catalogue: bool) -> Option<Self> {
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
        let functions = harness::discovery::new_cell();
        if catalogue {
            let changes = tokio::sync::Notify::new();
            harness::discovery::seed(&iii, &functions, 5_000, &changes).await;
            harness::discovery::observe_function_changes(&iii, functions.clone(), 5_000);
        }
        let deps = Arc::new(Deps::new(
            iii.clone(),
            Arc::new(RwLock::new(Arc::new(cfg))),
            functions,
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
        // What waits before it has read what it had told counts as told.
        let end = Instant::now() + 10 * SECOND;
        while try_call(&gate.client, LIST_ID, json!({})).await.is_err() {
            assert!(Instant::now() < end, "the notices did not start");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Some(Self {
            engine,
            store,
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
        let present = json!({ "device_id": device, "used_at_ms_ago": used_at_ms_ago });
        assert_eq!(call(&client, PRESENT_ID, present).await["ok"], true);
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
            "event_id": format!("{}:{}:show:desk:all", notice["id"].as_str().unwrap(), notice["revision"]),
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

const PHONE_FN: &str = "test-phone::notify";
/// A little more than the pause before a call that was refused is made again.
const AGAIN: Duration = Duration::from_secs(30);

fn with_a_phone() -> WorkerConfig {
    WorkerConfig {
        notices: NoticesConfig {
            phone_function: Some(PHONE_FN.into()),
            phone: PhoneChoice::NeedsYou,
            quiet_hours: None,
        },
        ..WorkerConfig::default()
    }
}

/// The worker that offers the phone function: it writes down its calls and
/// gives `answers`, then always `sent`.
struct Phone {
    _client: IIIClient,
    calls: Calls,
}

impl Phone {
    async fn connect(bench: &Bench, answers: &[&'static str]) -> Self {
        let client = register_worker(&bench.engine.url, worker_options("test-phone"));
        let calls = Calls::default();
        let writes = calls.clone();
        let answers = Mutex::new(VecDeque::from(answers.to_vec()));
        client.register_function(
            PHONE_FN,
            RegisterFunction::new(move |mut call: Value| {
                // The engine's own stamp on a call.
                call.as_object_mut().unwrap().remove("_caller_worker_id");
                writes.lock().unwrap().push(call);
                let result = answers.lock().unwrap().pop_front().unwrap_or("sent");
                Ok::<_, iii_sdk::Error>(json!({ "result": result }))
            }),
        );
        client
            .wait_until_registered(5 * SECOND)
            .await
            .expect("phone registered");
        Self {
            _client: client,
            calls,
        }
    }

    async fn is_called(&self, times: usize, most: Duration) -> Vec<Value> {
        let calls = || self.calls.lock().unwrap().clone();
        let what = format!("{times} calls of the phone function");
        until(&what, most, || calls().len() >= times).await;
        calls()
    }
}

// Prevents: a phone that refused and is never asked again, one that rings for
// another revision than it refused, a word of the held call on its way there,
// and a notice that stays on the phone after it was settled.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_that_refused_is_asked_again_and_told_to_take_it_back() {
    let Some(bench) = Bench::start(with_a_phone()).await else {
        return;
    };
    let phone = Phone::connect(&bench, &["refused"]).await;

    let since = bench.gate.hold().await;
    let send = phone.is_called(1, 10 * SECOND).await[0].clone();
    assert!(send["id"].is_string() && send["revision"].is_u64());
    assert_eq!(
        send,
        json!({
            "op": "send", "id": send["id"], "revision": send["revision"],
            "kind": "needs-you", "session_id": CHAT,
            "items": [{ "id": "ny_a_6_s_main.fc_1", "kind": "approval", "raised_at": since }],
        })
    );
    assert_eq!(phone.is_called(2, AGAIN).await[1], send);

    bench.gate.resolve().await;
    let calls = phone.is_called(3, 10 * SECOND).await;
    let gone = &calls[2];
    assert!(gone["revision"].as_u64() > send["revision"].as_u64());
    assert_eq!(
        *gone,
        json!({
            "op": "take-back", "id": send["id"], "revision": gone["revision"],
            "kind": "needs-you", "session_id": CHAT,
        })
    );
    assert_eq!(calls.len(), 3);
}

// Prevents: a notice that is lost because the phone's worker restarts just then:
// the call finds no function.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_function_a_call_does_not_find_gets_the_notice_later() {
    the_phone_comes_later(false).await;
}

// Prevents: a notice that is lost because the phone's worker starts after the
// harness, which knows from the engine's list that it isn't there, and that it
// came.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_function_that_is_not_listed_yet_gets_the_notice_later() {
    the_phone_comes_later(true).await;
}

async fn the_phone_comes_later(catalogue: bool) {
    let Some(bench) = Bench::start_with(with_a_phone(), catalogue).await else {
        return;
    };
    bench.gate.hold().await;
    until(
        "the harness knows that the phone has nothing",
        10 * SECOND,
        || {
            let store = bench.store.lock().unwrap();
            let state = store.get(&(SCOPE.to_owned(), "state".to_owned()));
            let lines = state.and_then(|state| state["phone"].as_object());
            lines.is_some_and(|lines| lines.values().any(|line| line["failed"] == true))
        },
    )
    .await;

    let phone = Phone::connect(&bench, &[]).await;
    let calls = phone.is_called(1, AGAIN).await;
    assert_eq!(calls[0]["op"], "send");
    assert_eq!(calls[0]["session_id"], CHAT);
}
