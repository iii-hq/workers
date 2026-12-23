//! Who a call is from, as a real engine says it (`III_ENGINE_BIN`; skipped when unset): the queue, an observer, the CLI,
//! another worker and a screen. With `QUEUE_BIN` (`cargo build` in `../queue`) the queue is the real worker, and with
//! `CRON_BIN` and `STATE_BIN` so are the schedules.

mod support;

use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_cloud::config::Config;
use iii_cloud::ctx::{Ctx, IiiPlatform};
use iii_cloud::functions::register_all;
use iii_cloud::power::{Caller, Reach, persons_call};
use iii_cloud::store::Store;
use iii_sdk::{Error, IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};
use support::live::*;
use support::real_engine::{RealEngine, call};
use tokio::sync::RwLock;

/// Killed by its handle when the test ends.
struct Worker(Child, #[allow(dead_code)] tempfile::TempDir);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn queue(engine: &RealEngine) -> Option<Worker> {
    worker(engine, "QUEUE_BIN")
}

/// The real worker whose binary this variable names, in a folder of its own.
fn worker(engine: &RealEngine, variable: &str) -> Option<Worker> {
    let binary = std::env::var_os(variable)?;
    let dir = tempfile::tempdir().unwrap();
    let child = Command::new(binary)
        .args(["--url", &engine.url])
        .current_dir(dir.path())
        .env("HOME", dir.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    Some(Worker(child, dir))
}

fn code(r: Result<Value, Error>) -> String {
    match r {
        Ok(_) => "yes".into(),
        Err(Error::Remote { code, .. }) => code,
        Err(e) => e.to_string(),
    }
}

/// As the harness makes an agent's call: with the mark.
async fn marked(
    iii: &IIIClient,
    chat: &str,
    function: &str,
    payload: Value,
) -> Result<Value, Error> {
    let request = iii_sdk::CallRequest {
        function_id: function.into(),
        payload,
        action: None,
        timeout_ms: Some(10_000),
    };
    iii.call(request.metadata(json!({"__harness_session": chat})))
        .await
}

type Seen = Arc<Mutex<Vec<(Caller, String)>>>;

/// `test::who`, in the worker itself: who the call it serves is from, and what `persons_call` says of it.
async fn who(engine: &RealEngine, iii: &Arc<IIIClient>) -> (Seen, tempfile::TempDir) {
    who_at(engine, iii, "test::who").await
}

async fn who_at(
    engine: &RealEngine,
    iii: &Arc<IIIClient>,
    function: &'static str,
) -> (Seen, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        data_dir: dir.path().to_string_lossy().into_owned(),
        ..Config::default()
    };
    let store = Arc::new(Store::open(&cfg.data_path()));
    let ctx = Ctx::with_tick(
        Arc::new(RwLock::new(Arc::new(cfg))),
        store,
        Arc::new(IiiPlatform { iii: iii.clone() }),
        Some(Duration::from_millis(10)),
    );
    let seen = Seen::default();
    let sink = seen.clone();
    iii.register_function(
        function,
        RegisterFunction::new_async(move |_: Value| {
            let (ctx, sink) = (ctx.clone(), sink.clone());
            async move {
                let caller = Caller::now();
                let says = match persons_call(&ctx, "iii-cloud::deploy", &caller).await {
                    Ok(()) => "yes".into(),
                    Err(e) => e.code,
                };
                sink.lock().unwrap().push((caller, says));
                Ok::<Value, Error>(json!({}))
            }
        }),
    );
    engine.function(iii, function).await;
    (seen, dir)
}

async fn next(seen: &Seen) -> (Caller, String) {
    for _ in 0..200 {
        if let Some(x) = seen.lock().unwrap().pop() {
            return x;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("nobody called test::who");
}

fn skipped() {
    eprintln!("skipped: III_ENGINE_BIN unset (the real-engine test did not run)");
}

/// C1. An agent asks the queue to say the person's word for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_queue_takes_the_mark_off_and_gives_nothing() {
    let Some(engine) = RealEngine::start().await else {
        return skipped();
    };
    let Some(_queue) = queue(&engine) else {
        eprintln!("skipped: QUEUE_BIN unset (the real queue did not run)");
        return;
    };
    let s = setup().await;
    let made = s.start(fix()).await;
    let (id, chat) = (made.id, made.session_id.unwrap());
    let iii = engine.client("iii-cloud").await;
    register_all(&iii, &s.h.ctx);
    let (seen, _dir) = who(&engine, &iii).await;
    let harness = engine.client("harness").await;
    for f in [
        "iii-cloud::handoff::reach",
        "iii-cloud::api::write",
        "engine::queue::enqueue",
        "queue::define",
    ] {
        engine.function(&harness, f).await;
    }
    let ask = |function: &'static str, payload: Value| marked(&harness, &chat, function, payload);
    let production = json!({"handoff_id": id, "reach": "production"});
    let direct = ask("iii-cloud::handoff::reach", production.clone()).await;
    assert_eq!(code(direct), "PERSON_ONLY");

    ask("queue::define", json!({"queue": "q"})).await.unwrap();
    let mut n = 0;
    let mut later = |function: &str, data: Value| {
        n += 1;
        ask(
            "engine::queue::enqueue",
            json!({"queue": "q", "function_id": function, "data": data, "messageReceiptId": format!("r-{n}")}),
        )
    };
    later("iii-cloud::handoff::reach", production)
        .await
        .unwrap();
    later(
        "iii-cloud::api::write",
        json!({"method": "POST", "path": format!("/environments/{COURIER}/deployments/{V1}/rollback"), "body": {}}),
    )
    .await
    .unwrap();
    // The queue does call what it is given, in its own name, and in the order it was given.
    later("test::who", json!({})).await.unwrap();
    let (caller, says) = next(&seen).await;
    assert_eq!(caller, Caller::Relay("queue".into()));
    assert_eq!(says, "PERSON_ONLY");
    tokio::time::sleep(Duration::from_secs(2)).await;
    let h = s.handoff(&id);
    assert_eq!(h.live.reach, Some(Reach::Prepare));
    assert!(h.live.given.is_empty(), "{:?}", h.live.given);
    let back = json!({"handoff_id": id, "deployment_id": V1, "why": "x", "expected_serving": V2});
    assert_eq!(
        code(ask("iii-cloud::auto::rollback", back).await),
        "PRODUCTION_IS_THE_PERSONS"
    );
    assert!(s.writes().is_empty(), "{:?}", s.writes());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_engine_says_who_and_a_screen_is_the_only_one_that_gives_production() {
    let Some(engine) = RealEngine::start().await else {
        return skipped();
    };
    let s = setup().await;
    let made = s.start(fix()).await;
    let id = made.id;
    let iii = engine.client("iii-cloud").await;
    register_all(&iii, &s.h.ctx);
    let (seen, _dir) = who(&engine, &iii).await;
    engine.function(&iii, "iii-cloud::handoff::reach").await;
    let to = |reach: &str| json!({"handoff_id": id, "reach": reach});
    for name in [
        "queue",
        "cron",
        "http",
        "code-runner",
        "sandbox-code-runner:8c2f",
        "my-worker",
        "browser",
    ] {
        let other = engine.client(name).await;
        let says = call(&other, "iii-cloud::handoff::reach", to("production")).await;
        assert_eq!(code(says), "PERSON_ONLY", "{name}");
        assert_eq!(s.handoff(&id).live.reach, Some(Reach::Prepare), "{name}");
        // It may take away what it can't give.
        let less = call(&other, "iii-cloud::handoff::reach", to("prepare")).await;
        assert_eq!(code(less), "yes", "{name}");
        other.shutdown_async().await;
    }
    for name in [
        "browser:0a1b2c3d",
        "ide-android-4f2a9c1e7b30-0a1b2c3d",
        "ide-apple-4F2A9C1E7B30-0a1b2c3d",
        "iii-desktop-0a1b2c3d",
    ] {
        let screen = engine.client(name).await;
        let says = call(&screen, "iii-cloud::handoff::reach", to("production")).await;
        assert_eq!(code(says), "yes", "{name}");
        let given = s.handoff(&id).live.given;
        assert_eq!(given.last().unwrap().by, name);
        let less = call(&screen, "iii-cloud::handoff::reach", to("prepare")).await;
        assert_eq!(code(less), "yes", "{name}");
        call(&screen, "test::who", json!({})).await.unwrap();
        assert_eq!(
            next(&seen).await,
            (Caller::Screen(name.into()), "yes".into())
        );
        screen.shutdown_async().await;
    }

    // The CLI, from an agent's shell or the person's: as before for the person's functions, and no reach.
    let home = tempfile::tempdir().unwrap();
    let cli = |args: &[&str]| {
        let out = Command::new(RealEngine::binary().unwrap())
            .args(["call", "--engine", &engine.url])
            .args(args)
            .env("HOME", home.path())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.success(), text)
    };
    let this = format!("handoff_id={id}");
    let (ok, text) = cli(&["iii-cloud::handoff::reach", &this, "reach=production"]);
    assert!(!ok && text.contains("only on a screen"), "{text}");
    assert_eq!(s.handoff(&id).live.reach, Some(Reach::Prepare));
    let (ok, text) = cli(&["test::who"]);
    assert!(ok, "{text}");
    let (caller, says) = next(&seen).await;
    assert!(
        matches!(&caller, Caller::Other(Some(name)) if name.contains(':')),
        "{caller:?}"
    );
    assert_eq!(says, "yes");
    let (ok, text) = cli(&["iii-cloud::handoff::reach", &this, "reach=look"]);
    assert!(ok, "{text}");
    assert_eq!(s.handoff(&id).live.reach, Some(Reach::Look));
}

/// The engine calls an observer's target in its own name: who made the observer is asked of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_is_whoever_made_it_on_a_real_engine() {
    let Some(engine) = RealEngine::start().await else {
        return skipped();
    };
    let iii = engine.client("iii-cloud").await;
    let (seen, _dir) = who(&engine, &iii).await;
    let source = engine.client("source").await;
    source.register_function(
        "test::tick",
        RegisterFunction::new_async(|_: Value| async { Ok::<Value, Error>(json!({})) }),
    );
    engine.function(&source, "test::tick").await;
    for (name, says) in [
        ("harness", "PERSON_ONLY"),
        ("code-runner", "PERSON_ONLY"),
        ("sandbox-code-runner:8c2f", "PERSON_ONLY"),
        ("my-worker", "yes"),
        (SCREEN, "yes"),
    ] {
        let maker = engine.client(name).await;
        let observer = maker.observe(Source::function("test::tick"), "test::who");
        tokio::time::timeout(Duration::from_secs(10), observer.ready())
            .await
            .unwrap()
            .unwrap();
        call(&source, "test::tick", json!({})).await.unwrap();
        let (caller, said) = next(&seen).await;
        // Also one a page made: nobody pressed anything, so it gives no production.
        assert!(matches!(caller, Caller::Observer(_)), "{name}: {caller:?}");
        assert_eq!(said, says, "{name}");
        drop(observer);
        maker.shutdown_async().await;
    }
}

/// C1. The cron worker calls in its own name: a schedule the person made works as before, and one that came another way
/// reaches nothing of theirs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_schedule_of_the_persons_works_and_no_other_does() {
    let Some(engine) = RealEngine::start().await else {
        return skipped();
    };
    let (Some(_state), Some(_cron)) = (worker(&engine, "STATE_BIN"), worker(&engine, "CRON_BIN"))
    else {
        eprintln!("skipped: STATE_BIN or CRON_BIN unset (the real cron did not run)");
        return;
    };
    let iii = engine.client("iii-cloud").await;
    let (seen, _dir) = who_at(&engine, &iii, "iii-cloud::deploy").await;
    engine.function(&iii, "cron::schedules::create").await;
    tokio::time::timeout(Duration::from_secs(30), async {
        let list = || call(&iii, "cron::schedules::list", json!({}));
        while list().await.is_ok_and(|l| l["store"] != "ready") {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    let schedule = json!({
        "name": "Deploy at three", "expression": "0 0 3 1 1 *",
        "target": {"function_id": "iii-cloud::deploy", "input": {}},
    });
    let make = async |by: &IIIClient| {
        let made = call(by, "cron::schedules::create", schedule.clone()).await;
        made.unwrap()["schedule"]["id"].clone()
    };
    let fires = async |id: &Value| {
        call(&iii, "cron::schedules::run", json!({"id": id}))
            .await
            .unwrap();
        let (caller, says) = next(&seen).await;
        assert_eq!(caller, Caller::Other(Some("cron".into())));
        says
    };
    let person = engine.client("anas-laptop:4242").await;
    let of_person = make(&person).await;
    assert_eq!(fires(&of_person).await, "yes");

    // An agent's, straight: cron keeps none that its harness did not check.
    let harness = engine.client("harness").await;
    let made = marked(
        &harness,
        "a-chat",
        "cron::schedules::create",
        schedule.clone(),
    )
    .await;
    assert_ne!(code(made), "yes");
    // Through the queue there is no mark, and the schedule says that the queue made it. Which of the two calls can't be
    // told, so neither reaches it.
    let queue = engine.client("queue").await;
    let of_queue = make(&queue).await;
    assert_eq!(fires(&of_queue).await, "PERSON_ONLY");
    assert_eq!(fires(&of_person).await, "PERSON_ONLY");
    call(&iii, "cron::schedules::delete", json!({"id": of_queue}))
        .await
        .unwrap();
    assert_eq!(fires(&of_person).await, "yes");
}

/// L3, through the functions as they are registered: a check has its hand-off's id.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_check_read_by_another_agent_has_no_id_of_the_hand_off() {
    let Some(engine) = RealEngine::start().await else {
        return skipped();
    };
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let check = found_ready(&s, &id, &s.v2);
    let iii = engine.client("iii-cloud").await;
    register_all(&iii, &s.h.ctx);
    let harness = engine.client("harness").await;
    engine.function(&harness, "iii-cloud::check::get").await;
    let read = async |chat: &str| {
        let ask = json!({"id": check});
        let out = marked(&harness, chat, "iii-cloud::check::get", ask).await;
        out.unwrap().to_string()
    };
    assert!(read(&chat).await.contains(&id));
    let other = read("s-other").await;
    assert!(!other.contains(&id[..8]), "{other}");
}
