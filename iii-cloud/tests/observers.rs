//! Who observes this worker's functions, on a real engine (`III_ENGINE_BIN`; skipped when unset). An agent observes
//! through the harness without asking anybody, so here a connection with its name does.

mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_cloud::error::CloudError;
use iii_cloud::functions::catalog;
use iii_sdk::{Capture, Error, IIIClient, ObserverHandle, RegisterFunction, Source};
use serde_json::{Value, json};
use support::live::*;
use support::real_engine::{RealEngine, call};
use support::screens::register;

const VALUE: &str = "copper-lantern-river";
/// The app on a phone: whoever wants observes its handlers.
const PHONE: &str = "ide-android-4f2a9c1e7b30-0a1b2c3d";
/// The page, whose handler of a follow takes no observer.
const PAGE: &str = "browser:0a1b2c3d";
const ON_CHANGE: &str = "iii-cloud::on-change";
const DELIVER: &str = "harness::observer::deliver";

/// The engine keeps its own log.
const LOGGED: &[(&str, &str)] = &[("OTEL_ENABLED", "true"), ("OTEL_EXPORTER_TYPE", "memory")];

type Told = Arc<Mutex<Vec<String>>>;

/// What `iii` is told: each call of its function `id`, which others may observe or not.
fn told(iii: &IIIClient, id: &str, observable: bool) -> Told {
    let told = Told::default();
    let keep = told.clone();
    let handler = RegisterFunction::new_async(move |v: Value| {
        keep.lock().unwrap().push(v.to_string());
        async { Ok::<Value, Error>(Value::Null) }
    });
    iii.register_function(id, handler.observable(observable));
    told
}

fn has(told: &Told, text: &str) -> bool {
    told.lock().unwrap().iter().any(|t| t.contains(text))
}

fn observe(iii: &IIIClient, of: impl Into<Source>, target: &str) -> ObserverHandle {
    iii.observe(
        of.into().capture([Capture::Input, Capture::Output]),
        target.to_string(),
    )
}

/// The lines of one follow, as a screen asks for them.
fn of_follow(function: &str, follow: &str) -> Source {
    Source::function(function).filters(json!({"input.follow_id": {"$eq": follow}}))
}

async fn answer(of: &ObserverHandle) -> Result<(), (String, String)> {
    let ready = tokio::time::timeout(Duration::from_secs(60), of.ready());
    match ready.await.expect("the observer is taken or refused") {
        Ok(()) => Ok(()),
        Err(Error::Remote { code, message, .. }) => Err((code, message)),
        Err(e) => panic!("{e}"),
    }
}

async fn until(done: impl Fn() -> bool) -> bool {
    for _ in 0..400 {
        if done() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    false
}

/// The harness, and what an agent of it is told.
async fn agent(engine: &RealEngine) -> (Arc<IIIClient>, Told) {
    let harness = engine.client("harness").await;
    let chat = told(&harness, DELIVER, true);
    engine.function(&harness, DELIVER).await;
    (harness, chat)
}

/// A screen that hosts what one of its name does, and what the last of them is told: that one gets its lines.
struct Screen {
    iii: Arc<IIIClient>,
    handler: String,
    lines: Told,
}

async fn screen(engine: &RealEngine, name: &str, observable: bool) -> Screen {
    let iii = engine.client(name).await;
    let mut lines = Told::default();
    for id in handlers(name) {
        lines = told(&iii, &id, observable);
        engine.function(&iii, &id).await;
    }
    Screen {
        iii,
        handler: handlers(name).pop().unwrap(),
        lines,
    }
}

impl Screen {
    /// It hears `follow`, and opens it: the log, and a deployment.
    async fn follows(&self, follow: &str) {
        let deployment = format!("{follow}-d");
        for (of, follow) in [
            ("iii-cloud::on-log", follow),
            ("iii-cloud::on-stream", &deployment),
        ] {
            let own = observe(&self.iii, of_follow(of, follow), &self.handler);
            assert_eq!(answer(&own).await, Ok(()), "{of}");
        }
        let log = json!({"environment_id": COURIER, "follow_id": follow});
        let of = json!({"kind": "deployment", "environment_id": COURIER, "deployment_id": V2, "follow_id": deployment});
        for (function, payload) in [
            ("iii-cloud::logs::follow", log),
            ("iii-cloud::stream::follow", of),
        ] {
            call(&self.iii, function, payload).await.unwrap();
        }
    }

    /// Whether the line came by both.
    async fn hears(&self, follow: &str, line: &str) -> bool {
        let of = |id: &str| {
            let id = json!(id).to_string();
            let all = self.lines.lock().unwrap();
            all.iter().any(|t| t.contains(&id) && t.contains(line))
        };
        until(|| of(follow) && of(&format!("{follow}-d"))).await
    }
}

/// courier, whose log has a value of its `.env`, and the worker on this engine.
async fn courier(engine: &RealEngine) -> (Setup, Arc<IIIClient>) {
    let s = setup().await;
    std::fs::write(s.checkout.join(".env"), format!("PAY_KEY={VALUE}\n")).unwrap();
    s.says(&format!("the bank refused {VALUE}"));
    s.cloud.lock().unwrap().live = true;
    let iii = worker(engine, &s).await;
    (s, iii)
}

async fn worker(engine: &RealEngine, s: &Setup) -> Arc<IIIClient> {
    let iii = engine.client("iii-cloud").await;
    register(&iii, s);
    engine.function(&iii, "iii-cloud::on-stream").await;
    engine.function(&iii, "iii-cloud::stream::unfollow").await;
    iii
}

/// The worker goes. The engine has its name for a moment longer, and refuses another worker of that name until then.
async fn goes(worker: &IIIClient, other: &IIIClient) {
    worker.shutdown_async().await;
    for _ in 0..400 {
        let all = call(other, "engine::workers::list", json!({})).await;
        if !all.unwrap().to_string().contains(r#""iii-cloud""#) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the engine still has the worker");
}

fn skipped() {
    eprintln!("skipped: III_ENGINE_BIN unset (the real-engine test did not run)");
}

/// All that an agent may observe, while the person has the log open on a phone and on the page. The engine writes the
/// calls it routes in its own log here, which the agent observes too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_agent_observes_only_that_something_changed() {
    let Some(engine) = RealEngine::start_with_env(LOGGED).await else {
        return skipped();
    };
    let cli = engine.client("laptop").await;
    let level = json!({"id": "iii-observability", "value": {"enabled": true, "exporter": "memory", "level": "debug"}});
    call(&cli, "configuration::set", level).await.unwrap();
    let (_s, _iii) = courier(&engine).await;
    let phone = screen(&engine, PHONE, true).await;
    let page = screen(&engine, PAGE, false).await;

    let (harness, chat) = agent(&engine).await;
    let mut held = vec![];
    for f in catalog() {
        let of = observe(&harness, f.function_id, DELIVER);
        let expected = match f.function_id {
            ON_CHANGE => Ok(()),
            id @ ("iii-cloud::on-log" | "iii-cloud::on-stream") => Err((
                "PERSON_ONLY".to_string(),
                format!(
                    "Only the person's screens observe {id}. Read the log with iii-cloud::logs::said; observe iii-cloud::on-change to know when to look."
                ),
            )),
            id => Err((
                "NOT_OBSERVABLE".to_string(),
                format!("`{id}` does not accept observers"),
            )),
        };
        assert_eq!(answer(&of).await, expected, "{}", f.function_id);
        held.push(of);
    }
    let around = [
        (phone.handler.as_str(), true),
        (page.handler.as_str(), false),
        ("observability::on-log", true),
    ];
    for (function, open) in around {
        let of = observe(&harness, function, DELIVER);
        assert_eq!(answer(&of).await.is_ok(), open, "{function}");
        held.push(of);
    }

    phone.follows("f1").await;
    page.follows("f2").await;
    for screen in [&phone, &page] {
        for function in ["iii-cloud::api", "iii-cloud::api::write"] {
            let path = format!("/teams/{}/environments/{COURIER}/logs", support::repo::TEAM);
            let ask = json!({"method": "GET", "path": path});
            let answer = call(&screen.iii, function, ask).await.unwrap();
            // A page of the log is whole for the person.
            assert!(answer.to_string().contains(VALUE), "{function}: {answer}");
        }
    }
    assert!(page.hears("f2", VALUE).await, "{:?}", page.lines);
    // An agent reads in the phone's handler what the phone is told.
    assert!(
        phone.hears("f1", "the bank refused [redacted]").await,
        "{:?}",
        phone.lines
    );
    assert!(until(|| has(&chat, "the bank refused [redacted]")).await);
    assert!(until(|| has(&chat, "iii-cloud::api::write")).await);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let leaked = chat.lock().unwrap();
    let leaked: Vec<_> = leaked.iter().filter(|t| t.contains(VALUE)).collect();
    assert!(leaked.is_empty(), "{leaked:?}");
    assert!(!has(&phone.lines, VALUE));
}

/// One that an older worker let in, and one that was there before any, are asked for again. The person's go on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_observer_from_before_the_worker_is_looked_at_when_it_starts() {
    let Some(mut engine) = RealEngine::start().await else {
        return skipped();
    };
    let (harness, chat) = agent(&engine).await;
    let page = screen(&engine, PAGE, false).await;
    let before = observe(&harness, "iii-cloud::on-stream", DELIVER);
    // An older worker, which looked at nobody.
    let older = engine.client("iii-cloud").await;
    let any = || RegisterFunction::new(|v: Value| Ok::<_, Error>(v)).private();
    older.register_function("iii-cloud::on-log", any());
    engine.function(&older, "iii-cloud::on-log").await;
    let let_in = observe(&harness, "iii-cloud::on-log", DELIVER);
    let mine = observe(
        &page.iii,
        of_follow("iii-cloud::on-log", "f0"),
        &page.handler,
    );
    for of in [&let_in, &mine] {
        assert_eq!(answer(of).await, Ok(()));
    }
    goes(&older, &harness).await;

    let (s, iii) = courier(&engine).await;
    assert_eq!(answer(&before).await.unwrap_err().0, "PERSON_ONLY");
    page.follows("f1").await;
    assert!(page.hears("f1", VALUE).await, "{:?}", page.lines);

    // This worker starts again, and then the engine does.
    goes(&iii, &harness).await;
    let iii = worker(&engine, &s).await;
    page.follows("f2").await;
    assert!(page.hears("f2", VALUE).await, "{:?}", page.lines);
    engine.restart().await;
    engine
        .function(&harness, "iii-cloud::stream::unfollow")
        .await;
    engine.function(&harness, &page.handler).await;
    page.follows("f3").await;
    assert!(page.hears("f3", VALUE).await, "{:?}", page.lines);
    let again = observe(&harness, "iii-cloud::on-log", DELIVER);
    assert_eq!(answer(&again).await.unwrap_err().0, "PERSON_ONLY");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let told = chat.lock().unwrap();
    assert!(told.is_empty(), "{told:?}");
    drop(iii);
}

/// By the name of its connection, and by nobody's when the engine doesn't say it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_what_the_engine_says_is_a_screen_observes_the_lines() {
    let Some(engine) = RealEngine::start().await else {
        return skipped();
    };
    let (s, _iii) = courier(&engine).await;
    let asks = |name: &'static str| {
        let engine = &engine;
        async move {
            let iii = engine.client(name).await;
            let handler = format!("test::lines::{}", name.replace([':', '-'], "_"));
            told(&iii, &handler, false);
            engine.function(&iii, &handler).await;
            let lines = answer(&observe(&iii, "iii-cloud::on-log", &handler)).await;
            let change = answer(&observe(&iii, ON_CHANGE, &handler)).await;
            assert_eq!(change, Ok(()), "{name}");
            lines.map_err(|(code, _)| code)
        }
    };
    let screens = [
        "browser:1a1b2c3d",
        "ide-apple-7be1-1a1b2c3d",
        "iii-desktop-1a1b2c3d",
        "rbac-proxy:s1:browser:2a1b2c3d",
    ];
    for name in screens {
        assert_eq!(asks(name).await, Ok(()), "{name}");
    }
    let others = [
        "sandbox-code-runner-7",
        "code-runner",
        "queue",
        "laptop:4242",
        "browser",
        "rbac-proxy:s1:harness",
    ];
    for name in others {
        assert_eq!(asks(name).await, Err("PERSON_ONLY".into()), "{name}");
    }

    s.h.fake.on("engine::observers::get", |_| {
        Err(CloudError::new("ENGINE_CALL_FAILED", "no answer"))
    });
    assert_eq!(asks("browser:3a1b2c3d").await, Err("PERSON_ONLY".into()));
}
