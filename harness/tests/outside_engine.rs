//! `harness::outside::*` on a real engine (iii 0.28 or later, as
//! `isolated_engine_028` finds it; skipped without one, but not in CI): a call
//! for a conversation while none of its turns makes it, the person's answer to
//! what such a call asks, and what is observed meanwhile.
//!
//! The harness is the real one. The worker of the widgets, `cockpit`, is not: a
//! connection makes the calls that the real one makes
//! (`cockpit/src/widgets/others.rs`, `cockpit/src/widgets/feed.rs`), since that
//! one is a crate of its own, with a compiler, and this suite would have to
//! build it. `cockpit/tests/widgets/whole.rs` has the other half: the real worker, with a harness that stands in, or with
//! a real one that `WIDGETS_TEST_HARNESS` names. The state and session-manager
//! stand in here too: they hold two conversations.

#[path = "support/engine.rs"]
mod engine;

use engine::{Engine, isolated_engine_028, worker_options};

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::TurnEvents;
use harness::functions::FUNCTION_CALL_ID;
use harness::functions::outside::feed::FEED_ID;
use harness::functions::outside::{ANSWER_ID, ASKED_ID, CALL_ID};
use iii_sdk::protocol::Capture;
use iii_sdk::{
    CallRequest, Error, IIIClient, ObserverHandle, ObserverOptions, RegisterFunction, Source,
    register_worker,
};
use serde_json::{Value, json};
use tokio::sync::RwLock;

const ANA: &str = "s_ana";
const LEO: &str = "s_leo";
const WIDGET: &str = "widget:w1@1";

async fn connect(engine: &Engine, name: &str, register: impl FnOnce(&IIIClient)) -> Arc<IIIClient> {
    let iii = Arc::new(register_worker(&engine.url, worker_options(name)));
    register(&iii);
    let registered = iii.wait_until_registered(Duration::from_secs(10)).await;
    registered.unwrap_or_else(|error| panic!("{name}: {error}"));
    iii
}

/// The state, with the record of the last turn of each conversation, and the
/// session of each.
fn conversations(iii: &IIIClient) {
    let record = |session: &str| {
        json!({ "turn_id": "t", "session_id": session, "status": "completed", "step": 0,
            "turn_count": 0, "depth": 0, "created_at": 1, "updated_at": 1,
            "options": { "model": "m", "max_turns": 16, "functions": {
                "allow": ["photos::list", "harness::observe", "harness::outside::*"],
                "ask": ["photos::*"], "deny": ["photos::burn"] } } })
    };
    let key = |data: &Value| (data["scope"].to_string(), data["key"].to_string());
    let records = [ANA, LEO].map(|session| {
        let at = json!({ "scope": harness::state::TURN_SCOPE, "key": session });
        (key(&at), record(session))
    });
    let store = Arc::new(Mutex::new(BTreeMap::from(records)));
    for id in ["state::get", "harness::state::get"] {
        let held = store.clone();
        iii.register_function(
            id,
            RegisterFunction::new(move |data: Value| {
                let value = held.lock().unwrap().get(&key(&data)).cloned();
                Ok::<_, Error>(value.unwrap_or(Value::Null))
            }),
        );
    }
    // Nobody filled a private form in: an answer that `secrets` did not check is
    // held back while that cannot be told.
    iii.register_function(
        "harness::state::list",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!([]))),
    );
    iii.register_function(
        "harness::state::compare-and-set",
        RegisterFunction::new(move |data: Value| {
            let mut store = store.lock().unwrap();
            let current = store.get(&key(&data)).cloned().unwrap_or(Value::Null);
            let swapped = current == data["expected"];
            if swapped {
                store.insert(key(&data), data["value"].clone());
            }
            Ok::<_, Error>(json!({ "swapped": swapped, "current": current }))
        }),
    );
    iii.register_function(
        "session::get",
        RegisterFunction::new(|data: Value| {
            if ![ANA, LEO].map(Value::from).contains(&data["session_id"]) {
                return Ok::<_, Error>(Value::Null);
            }
            let meta = json!({ "session_id": data["session_id"], "metadata": {} });
            Ok(json!({ "meta": meta }))
        }),
    );
}

/// What ran: the function, its album, and the conversation it ran for.
type Ran = Arc<Mutex<Vec<(&'static str, Value, Value)>>>;

fn photos(iii: &IIIClient, ran: &Ran) {
    for id in ["photos::list", "photos::move", "photos::burn"] {
        let ran = ran.clone();
        let serve = move |given: Value| {
            let metadata = iii_sdk::current_invocation().and_then(|call| call.metadata);
            let session = metadata.map_or(Value::Null, |all| all["__harness_session"].clone());
            let album = given["album"].clone();
            ran.lock().unwrap().push((id, album.clone(), session));
            Ok::<_, Error>(json!({ "album": album, "photos": 12 }))
        };
        iii.register_function(id, RegisterFunction::new(serve));
    }
}

struct Stack {
    /// The worker of the widgets.
    widgets: Arc<IIIClient>,
    /// The person's own app.
    app: Arc<IIIClient>,
    ran: Ran,
    /// What each observer of `widgets` was given, by the conversation.
    heard: Arc<Mutex<Vec<(String, Value)>>>,
    _others: [Arc<IIIClient>; 3],
    _engine: Engine,
}

impl Stack {
    async fn start() -> Option<Self> {
        let engine = isolated_engine_028().await?;
        let ran = Ran::default();
        let heard: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
        let stand_ins = connect(&engine, "conversations", conversations).await;
        let photos = connect(&engine, "photos", |iii| photos(iii, &ran)).await;
        let harness = Arc::new(register_worker(&engine.url, worker_options("harness")));
        let deps = Arc::new(Deps::new(
            harness.clone(),
            Arc::new(RwLock::new(Arc::new(WorkerConfig::default()))),
            harness::discovery::new_cell(),
            harness::skills::new_cell(),
            TurnEvents::register(&harness),
            harness::hooks::HookRegistry::register(&harness),
        ));
        harness::functions::register_all(&harness, &deps);
        let registered = harness.wait_until_registered(Duration::from_secs(10));
        registered.await.expect("the harness is registered");
        let sink = heard.clone();
        let widgets = connect(&engine, "cockpit", |iii| {
            let hears = move |observed: Value| {
                let observer = observed["observer_id"].as_str().unwrap_or_default();
                let event = observed["output"]["event"].clone();
                sink.lock().unwrap().push((observer.to_string(), event));
                Ok::<_, Error>(json!({}))
            };
            iii.register_function("cockpit::widgets::on-event", RegisterFunction::new(hears));
        });
        let widgets = widgets.await;
        Some(Self {
            widgets,
            app: connect(&engine, "app", |_| ()).await,
            ran,
            heard,
            _others: [stand_ins, photos, harness],
            _engine: engine,
        })
    }

    /// A widget of the conversation `session` calls `function_id`.
    async fn calls(&self, session: &str, function_id: &str, yes: Option<&Value>) -> Value {
        let asked = json!({ "session_id": session, "by": WIDGET, "function_id": function_id,
            "arguments": { "album": "Lisbon" }, "may_ask": true, "yes": yes });
        call(&self.widgets, CALL_ID, asked).await.unwrap()
    }

    /// What ran, whose it was, and nothing else since the last time.
    fn ran(&self) -> Vec<(&'static str, Value, Value)> {
        std::mem::take(&mut *self.ran.lock().unwrap())
    }

    async fn observes(&self, session: &str) -> ObserverHandle {
        let args = json!({ "session_id": session, "by": WIDGET, "function_id": "photos::list" });
        let source = Source::function(FEED_ID)
            .args(args)
            .capture([Capture::Output]);
        let options = ObserverOptions::default().id(session);
        let observer = (self.widgets).observe_with(source, "cockpit::widgets::on-event", options);
        observer.ready().await.unwrap();
        observer
    }

    /// The albums that the observer of `session` heard of, by their names.
    fn heard(&self, session: &str) -> Vec<String> {
        let heard = self.heard.lock().unwrap();
        let own = heard.iter().filter(|(observer, _)| observer == session);
        let mut albums: Vec<_> = own.map(|(_, event)| event["album"].to_string()).collect();
        albums.sort();
        albums
    }
}

/// As the engine takes it, which needs a moment to know of a new function.
async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let answer = iii
            .call(CallRequest::new(function_id, payload.clone()))
            .await;
        match &answer {
            Err(Error::Remote { code, .. })
                if code == "function_not_found" && Instant::now() < deadline =>
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            _ => return answer,
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_outside_a_turn_runs_by_the_conversations_rules_and_says_whose_it_is() {
    let Some(stack) = Stack::start().await else {
        return;
    };
    let done = stack.calls(ANA, "photos::list", None).await;
    assert_eq!(done["outcome"], "done", "{done}");
    assert_eq!(done["value"], json!({ "album": "Lisbon", "photos": 12 }));
    assert_eq!(stack.ran(), [("photos::list", json!("Lisbon"), json!(ANA))]);

    for (session, function_id, code) in [
        (ANA, "photos::burn", "not_allowed"),
        (ANA, "mail::send", "not_allowed"),
        (ANA, ANSWER_ID, "not_allowed"),
        ("s_gone", "photos::list", "no_conversation"),
    ] {
        let refused = stack.calls(session, function_id, None).await;
        assert_eq!(refused["outcome"], "refused", "{function_id}: {refused}");
        assert_eq!(refused["code"], code, "{function_id}: {refused}");
    }
    assert_eq!(stack.ran(), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_call_asks_is_answered_by_the_person_and_by_nobody_else() {
    let Some(stack) = Stack::start().await else {
        return;
    };
    let asks = stack.calls(ANA, "photos::move", None).await;
    assert_eq!(asks["outcome"], "asks", "{asks}");
    let ask_id = &asks["ask_id"];
    let asked = async || {
        let asked = call(&stack.app, ASKED_ID, json!({ "ask_id": ask_id })).await;
        asked.unwrap()
    };
    let shown = asked().await;
    assert_eq!(shown["session_id"], ANA);
    assert_eq!(shown["card"]["tool"], "photos::move", "{shown}");

    // The worker that asks says yes to itself.
    let yes = json!({ "ask_id": ask_id, "allow": true });
    let own = call(&stack.widgets, ANSWER_ID, yes.clone()).await;
    let own = own.unwrap_err().to_string();
    assert!(own.contains("not_the_person"), "{own}");
    // The agent does, whose lists reach the function.
    let agents = json!({ "session_id": ANA,
        "call": { "id": "fc_1", "function_id": ANSWER_ID, "arguments": yes } });
    let agents = call(&stack.app, FUNCTION_CALL_ID, agents).await.unwrap();
    assert!(agents.to_string().contains("\"is_error\":true"), "{agents}");

    assert_eq!(asked().await["waiting"], true);
    let early = stack.calls(ANA, "photos::move", Some(ask_id)).await;
    assert_eq!(early["code"], "yes_gone", "{early}");
    assert_eq!(stack.ran(), []);

    // The person does, from their app: for this call, and once.
    let kept = call(&stack.app, ANSWER_ID, yes).await.unwrap();
    assert_eq!(kept, json!({ "kept": true }));
    let others = stack.calls(LEO, "photos::move", Some(ask_id)).await;
    assert_eq!(others["code"], "yes_gone", "{others}");
    let done = stack.calls(ANA, "photos::move", Some(ask_id)).await;
    assert_eq!(done["outcome"], "done", "{done}");
    let again = stack.calls(ANA, "photos::move", Some(ask_id)).await;
    assert_eq!(again["code"], "yes_gone", "{again}");
    assert_eq!(stack.ran(), [("photos::move", json!("Lisbon"), json!(ANA))]);
}

/// Every call that the harness makes leaves on one connection, so the engine tells
/// its observer of the calls of both conversations.
#[tokio::test(flavor = "multi_thread")]
async fn a_feed_hears_nothing_of_another_conversation() {
    let Some(stack) = Stack::start().await else {
        return;
    };
    let _observers = [stack.observes(ANA).await, stack.observes(LEO).await];
    for (session, album) in [(LEO, "Porto"), (ANA, "Lisbon")] {
        let asked = json!({ "session_id": session, "by": WIDGET, "function_id": "photos::list",
            "arguments": { "album": album } });
        let done = call(&stack.widgets, CALL_ID, asked).await.unwrap();
        assert_eq!(done["outcome"], "done", "{done}");
    }
    // Nobody's conversation: a call of the person's app.
    let own = json!({ "album": "Faro" });
    call(&stack.app, "photos::list", own).await.unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    while [ANA, LEO].iter().any(|one| stack.heard(one).len() < 2) {
        let heard = stack.heard.lock().unwrap().clone();
        assert!(Instant::now() < deadline, "only {heard:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(stack.heard(ANA), [r#""Faro""#, r#""Lisbon""#]);
    assert_eq!(stack.heard(LEO), [r#""Faro""#, r#""Porto""#]);
}
