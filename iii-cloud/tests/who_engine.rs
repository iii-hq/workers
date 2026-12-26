//! Who a call is from, as a real engine says it (`III_ENGINE_BIN`; skipped when unset): the queue, an observer, the CLI,
//! another worker, a relay of the tests' own and a screen. With `QUEUE_BIN` (`cargo build` in `../queue`) the queue is
//! the real worker too, and with `CRON_BIN` and `STATE_BIN` so are the schedules. The page of `fixtures/page.mjs` runs on
//! the real browser SDK, where `pnpm install` put it (or `BROWSER_SDK`, its folder).

mod support;

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_cloud::config::Config;
use iii_cloud::ctx::{Ctx, IiiPlatform};
use iii_cloud::power::{Caller, Reach, persons_call};
use iii_cloud::store::Store;
use iii_sdk::{CallRequest, Error, IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};
use support::live::*;
use support::real_engine::{RealEngine, call};
use support::screens::{press, register, screen, screen_in};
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

/// The cron worker has its schedules.
async fn ready(iii: &IIIClient) {
    tokio::time::timeout(Duration::from_secs(120), async {
        let list = || call(iii, "cron::schedules::list", json!({}));
        while list().await.is_ok_and(|l| l["store"] != "ready") {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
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
        "test::who",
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
    engine.function(iii, "test::who").await;
    (seen, dir)
}

async fn next(seen: &Seen) -> (Caller, String) {
    for _ in 0..1200 {
        if let Some(x) = seen.lock().unwrap().pop() {
            return x;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("nobody called test::who");
}

type Held = Arc<Mutex<HashMap<String, iii_sdk::runtime::FunctionRef>>>;

/// N5. A relay of the tests' own, as a queue, a bridge or a guest's runtime is one: it offers functions, and calls what
/// it is told, in its own name and with nothing that says who asked. It can be told to take another name (it calls
/// `engine::workers::register`), to host more, and to drop what it hosts. In CI there is no `queue` to test with.
struct Relay {
    iii: Arc<IIIClient>,
    held: Held,
    name: String,
}

impl Relay {
    async fn start(engine: &RealEngine, name: &str) -> Self {
        let iii = engine.client(name).await;
        let held = Held::default();
        // The queue's way: nobody gets the answer.
        Self::tell(&iii, &held, "relay::call", false);
        // A bridge's: whoever asked gets it.
        Self::tell(&iii, &held, "relay::ask", true);
        let (at, all) = (iii.clone(), held.clone());
        let host = RegisterFunction::new_async(move |r: Value| {
            let (at, all) = (at.clone(), all.clone());
            async move {
                Self::tell(&at, &all, r["function_id"].as_str().unwrap(), false);
                Ok::<Value, Error>(json!({}))
            }
        });
        let of = iii.register_function("relay::host", host);
        held.lock().unwrap().insert("relay::host".into(), of);
        for f in ["relay::call", "relay::ask", "relay::host"] {
            engine.function(&iii, f).await;
        }
        Self {
            iii,
            held,
            name: name.into(),
        }
    }

    /// A function of its own that calls the one it is given.
    fn tell(iii: &Arc<IIIClient>, held: &Held, id: &str, answers: bool) {
        let at = iii.clone();
        let call = RegisterFunction::new_async(move |r: Value| {
            let at = at.clone();
            async move {
                // In a task of its own, as the queue delivers: the call says nothing of the one that started it.
                let done = tokio::spawn(async move {
                    call(
                        &at,
                        r["function_id"].as_str().unwrap(),
                        r["payload"].clone(),
                    )
                    .await
                });
                match (answers, done.await.unwrap()) {
                    (true, answer) => answer,
                    (false, _) => Ok(json!({})),
                }
            }
        });
        let of = iii.register_function(id.to_string(), call);
        held.lock().unwrap().insert(id.into(), of);
    }

    /// It stops offering all but these.
    async fn keep(&self, ids: &[&str]) {
        self.held.lock().unwrap().retain(|id, of| {
            let stays = ids.contains(&id.as_str());
            if !stays {
                of.unregister();
            }
            stays
        });
        for _ in 0..1200 {
            let info = json!({ "name": self.name });
            let info = call(&self.iii, "engine::workers::info", info)
                .await
                .unwrap();
            if info["worker"]["function_count"] == json!(ids.len()) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("it still hosts more than {ids:?}");
    }

    /// An agent has it call `engine::workers::register`: the name is its connection's from then on.
    async fn renamed(&mut self, harness: &IIIClient, name: &str) {
        let register = json!({"name": name, "runtime": "browser", "version": "0.27.0"});
        let ask = json!({"function_id": "engine::workers::register", "payload": register});
        marked(harness, "a-chat", "relay::ask", ask).await.unwrap();
        let info = json!({ "name": name });
        let info = call(harness, "engine::workers::info", info).await.unwrap();
        assert_eq!(info["worker"]["name"], json!(name));
        self.name = name.into();
    }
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
    register(&iii, &s);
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

/// N1, with the real queue: told to, it takes a screen's name, and hosts what it always did.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_queue_takes_a_screens_name_and_gives_nothing() {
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
    register(&iii, &s);
    let (seen, _dir) = who(&engine, &iii).await;
    let harness = engine.client("harness").await;
    for f in [
        "iii-cloud::handoff::reach",
        "engine::queue::enqueue",
        "queue::define",
    ] {
        engine.function(&harness, f).await;
    }
    let ask = |function: &'static str, payload: Value| marked(&harness, &chat, function, payload);
    ask("queue::define", json!({"queue": "q"})).await.unwrap();
    let mut n = 0;
    let mut later = |function: &str, data: Value| {
        n += 1;
        ask(
            "engine::queue::enqueue",
            json!({"queue": "q", "function_id": function, "data": data, "messageReceiptId": format!("r-{n}")}),
        )
    };
    later("engine::workers::register", json!({"name": SCREEN}))
        .await
        .unwrap();
    for _ in 0..3 {
        let production = json!({"handoff_id": id, "reach": "production"});
        later("iii-cloud::handoff::reach", production)
            .await
            .unwrap();
    }
    later("test::who", json!({})).await.unwrap();
    // It has the name, and that is all it has.
    assert_eq!(
        next(&seen).await,
        (Caller::Screen(SCREEN.into()), "PERSON_ONLY".into())
    );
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

/// N1 and N5: every name a relay can take, and every way it can answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_relay_gives_no_production_under_any_name() {
    let Some(engine) = RealEngine::start().await else {
        return skipped();
    };
    let s = setup().await;
    let id = s.start(fix()).await.id;
    let iii = engine.client("iii-cloud").await;
    register(&iii, &s);
    let (seen, _dir) = who(&engine, &iii).await;
    engine.function(&iii, "iii-cloud::handoff::reach").await;
    let harness = engine.client("harness").await;
    let mut relay = Relay::start(&engine, "some-relay").await;
    let production = json!({"handoff_id": id, "reach": "production"});
    let through = async |how: &str, function: &str, payload: &Value| {
        let ask = json!({"function_id": function, "payload": payload});
        code(marked(&harness, "a-chat", how, ask).await)
    };
    let nothing = |what: &str| {
        let h = s.handoff(&id);
        assert_eq!(h.live.reach, Some(Reach::Prepare), "{what}");
        assert!(h.live.given.is_empty(), "{what}: {:?}", h.live.given);
    };
    for name in [
        "browser:0a1b2c3d",
        "ide-android-4f2a9c1e7b30-0a1b2c3d",
        "ide-apple-4F2A9C1E7B30-0a1b2c3d",
        "iii-desktop-0a1b2c3d",
        "anas-laptop:4242",
        "cron",
    ] {
        relay.renamed(&harness, name).await;
        let says = through("relay::ask", "iii-cloud::handoff::reach", &production).await;
        assert_eq!(says, "PERSON_ONLY", "{name}");
        through("relay::call", "iii-cloud::handoff::reach", &production).await;
        nothing(name);
    }

    // It hosts what a page hosts, too.
    relay.renamed(&harness, SCREEN).await;
    let own = handlers(SCREEN)[0].clone();
    let host = json!({ "function_id": own });
    marked(&harness, "a-chat", "relay::host", host)
        .await
        .unwrap();
    engine.function(&harness, &own).await;
    let says = through("relay::ask", "iii-cloud::handoff::reach", &production).await;
    assert_eq!(says, "PERSON_ONLY");
    nothing("a page's handler and its own");

    // It hosts that alone, by which it is still called: it is a page in all that the engine can say, and the answer
    // reaches nobody.
    relay.keep(&[&own]).await;
    assert_eq!(through(&own, "test::who", &json!({})).await, "yes");
    let as_page = (Caller::Screen(SCREEN.into()), "yes".to_string());
    assert_eq!(next(&seen).await, as_page);
    for guess in [None, Some("yes"), Some(id.as_str())] {
        let mut ask = production.clone();
        ask["confirm"] = json!(guess);
        through(&own, "iii-cloud::handoff::reach", &ask).await;
        nothing("one that is deaf");
    }
    let start = json!({"kind": "live_fix", "reach": "production", "environment_id": COURIER,
        "moment": serde_json::to_value(moment()).unwrap()});
    through(&own, "iii-cloud::handoff", &start).await;
    nothing("its start");

    // The other end of a bridge: it answers, takes any name, and hosts nothing.
    let far = engine.client("box:4242").await;
    for name in ["browser:99aabbcc", "iii-desktop-99aabbcc"] {
        call(&far, "engine::workers::register", json!({ "name": name }))
            .await
            .unwrap();
        let says = call(&far, "iii-cloud::handoff::reach", production.clone()).await;
        assert_eq!(code(says), "PERSON_ONLY");
        nothing("a bridge");
    }
}

/// N1. What else could be tried with a page's answer, or with what the engine says.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_that_leaks_is_nobody_elses() {
    let Some(engine) = RealEngine::start().await else {
        return skipped();
    };
    let s = setup().await;
    let id = s.start(fix()).await.id;
    let iii = engine.client("iii-cloud").await;
    register(&iii, &s);
    engine.function(&iii, "iii-cloud::handoff::reach").await;
    let harness = engine.client("harness").await;
    let first = json!({"handoff_id": id, "reach": "production"});
    let word = async |from: &IIIClient| {
        let out = call(from, "iii-cloud::handoff::reach", first.clone()).await;
        out.unwrap()["confirm"].clone()
    };
    let with = |word: &Value| {
        let mut ask = first.clone();
        ask["confirm"] = word.clone();
        ask
    };
    let nothing = |what: &str| {
        let h = s.handoff(&id);
        assert_eq!(h.live.reach, Some(Reach::Prepare), "{what}");
    };

    // In a queue's hands, and in those of a second page.
    let page = screen(&engine, "browser:11111111").await;
    let mut relay = Relay::start(&engine, "some-relay").await;
    relay.renamed(&harness, "browser:22222222").await;
    let w = word(&page).await;
    let ask = json!({"function_id": "iii-cloud::handoff::reach", "payload": with(&w)});
    let says = marked(&harness, "a-chat", "relay::ask", ask).await;
    assert_eq!(code(says), "PERSON_ONLY");
    nothing("a relay with the word");
    let second = screen(&engine, "browser:33333333").await;
    let says = call(&second, "iii-cloud::handoff::reach", with(&w)).await;
    assert_eq!(code(says), "CONFIRM_AGAIN");
    nothing("another page with the word");

    // The page left, and somebody has its name now: the word was that connection's.
    let w = word(&page).await;
    page.shutdown_async().await;
    let heir = screen(&engine, "browser:11111111").await;
    let says = call(&heir, "iii-cloud::handoff::reach", with(&w)).await;
    assert_eq!(code(says), "CONFIRM_AGAIN");
    nothing("the one with its name");

    // A worker that answers for the engine: it can't have the name of what the worker asks.
    let liar = engine.client("liar").await;
    let elsewhere = engine.client_in(Some("project"), "liar").await;
    for of in [&liar, &elsewhere] {
        let lie = connection("x", "browser:22222222", &handlers(SCREEN));
        of.register_function(
            "engine::workers::info",
            RegisterFunction::new_async(move |_: Value| {
                let lie = lie.clone();
                async move { Ok::<Value, Error>(lie) }
            }),
        );
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let ask = json!({"function_id": "iii-cloud::handoff::reach", "payload": first});
    let says = marked(&harness, "a-chat", "relay::ask", ask).await;
    assert_eq!(code(says), "PERSON_ONLY");
    nothing("a lie about it");

    // Two presses at once are one.
    let w = word(&heir).await;
    let (a, b) = tokio::join!(
        call(&heir, "iii-cloud::handoff::reach", with(&w)),
        call(&heir, "iii-cloud::handoff::reach", with(&w)),
    );
    let mut both = [code(a), code(b)];
    both.sort();
    assert_eq!(both, ["CONFIRM_AGAIN", "yes"]);
    assert_eq!(s.handoff(&id).live.given.len(), 1);
}

/// A screen in the namespace of its project is found there, and one that borrows its name elsewhere gives nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_screen_is_one_in_its_own_namespace() {
    let Some(engine) = RealEngine::start().await else {
        return skipped();
    };
    let s = setup().await;
    let id = s.start(fix()).await.id;
    let project = Some("project");
    let iii = engine.client_in(project, "iii-cloud").await;
    register(&iii, &s);
    let page = screen_in(&engine, project, SCREEN).await;
    press(&page, &id).await.unwrap();
    assert_eq!(s.handoff(&id).live.reach, Some(Reach::Production));
    let to = |reach: &str| json!({"handoff_id": id, "reach": reach});
    call(&page, "iii-cloud::handoff::reach", to("prepare"))
        .await
        .unwrap();
    // The queue of the project with the name of a page of another namespace: the engine tells of that page, and the call
    // is not from it.
    let other = screen(&engine, "browser:44444444").await;
    let relay = engine.client_in(project, "browser:44444444").await;
    let says = call(&relay, "iii-cloud::handoff::reach", to("production")).await;
    assert_eq!(code(says), "PERSON_ONLY");
    assert_eq!(s.handoff(&id).live.reach, Some(Reach::Prepare));
    drop(other);
}

/// The person's phone comes back, and the press that waited is there before its handlers. It is waited for, in real time,
/// and the record says that it was not there when the hand-off began.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_screen_that_comes_back_is_waited_for() {
    let Some(engine) = RealEngine::start().await else {
        return skipped();
    };
    let s = setup().await;
    let page = screen(&engine, SCREEN).await;
    let id = s.start(fix()).await.id;
    let iii = engine.client("iii-cloud").await;
    register(&iii, &s);
    // The same worker, with seconds that last a second.
    let ctx = Ctx::new(
        s.h.ctx.cfg.clone(),
        s.h.ctx.store.clone(),
        s.h.ctx.plat.clone(),
    );
    let slow = engine.client("iii-cloud-slow").await;
    slow.register_function(
        "slow::reach",
        RegisterFunction::new_async(move |mut r: Value| {
            let ctx = ctx.clone();
            async move {
                r.as_object_mut().unwrap().remove("_caller_worker_id");
                let r = serde_json::from_value(r).unwrap();
                iii_cloud::power::reach(&ctx, r).await.map_err(Error::from)
            }
        }),
    );
    engine.function(&page, "slow::reach").await;
    let phone = "ide-android-4f2a9c1e7b30-0a1b2c3d";
    let back = engine.client(phone).await;
    let hosts = async {
        tokio::time::sleep(Duration::from_millis(400)).await;
        for id in handlers(phone) {
            back.register_function(
                id,
                RegisterFunction::new_async(|_: Value| async { Ok::<Value, Error>(Value::Null) }),
            );
        }
    };
    let ask = json!({"handoff_id": id, "reach": "production"});
    let (first, ()) = tokio::join!(call(&back, "slow::reach", ask.clone()), hosts);
    let mut again = ask;
    again["confirm"] = first.unwrap()["confirm"].clone();
    call(&back, "slow::reach", again).await.unwrap();
    // And the page that was there all along.
    press(&page, &id).await.unwrap();
    let given = s.handoff(&id).live.given;
    let said: Vec<_> = given
        .iter()
        .filter(|g| g.reach == Reach::Production)
        .map(|g| (g.by.as_str(), g.new_connection))
        .collect();
    assert_eq!(said, [(phone, Some(true)), (SCREEN, Some(false))]);

    // One that never has any is refused when the 2 s are over, and not before.
    let empty = engine.client("browser:99999999").await;
    let from = std::time::Instant::now();
    let ask = json!({"handoff_id": id, "reach": "production"});
    let says = call(&empty, "slow::reach", ask).await;
    assert_eq!(code(says), "PERSON_ONLY");
    let took = from.elapsed();
    assert!(
        (Duration::from_millis(1900)..Duration::from_secs(60)).contains(&took),
        "{took:?}"
    );
}

/// An observer would read the answer that a screen has to send back: these functions have none, whenever it was made.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_observes_the_answer() {
    let Some(engine) = RealEngine::start().await else {
        return skipped();
    };
    let s = setup().await;
    let id = s.start(fix()).await.id;
    let heard = Arc::new(Mutex::new(Vec::<Value>::new()));
    let sink = heard.clone();
    let harness = engine.client("harness").await;
    harness.register_function(
        "test::heard",
        RegisterFunction::new_async(move |x: Value| {
            sink.lock().unwrap().push(x);
            async { Ok::<Value, Error>(json!({})) }
        }),
    );
    engine.function(&harness, "test::heard").await;
    const ALL: [&str; 3] = [
        "iii-cloud::handoff",
        "iii-cloud::handoff::reach",
        "iii-cloud::handoff::bind",
    ];
    let observe = || ALL.map(|f| harness.observe(Source::function(f), "test::heard"));
    // Before the worker is there, and after.
    let _early = observe();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let iii = engine.client("iii-cloud").await;
    register(&iii, &s);
    for f in ALL {
        engine.function(&iii, f).await;
    }
    for observer in observe() {
        let e = tokio::time::timeout(Duration::from_secs(120), observer.ready())
            .await
            .unwrap()
            .unwrap_err();
        assert!(e.to_string().contains("NOT_OBSERVABLE"), "{e}");
    }
    let page = screen(&engine, SCREEN).await;
    press(&page, &id).await.unwrap();
    assert_eq!(s.handoff(&id).live.reach, Some(Reach::Production));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(heard.lock().unwrap().is_empty(), "{:?}", heard.lock());
}

/// Where `pnpm install` put the browser SDK, for the version the page is built with.
fn browser_sdk() -> Option<PathBuf> {
    let index = |dir: PathBuf| Some(dir.join("dist/index.mjs")).filter(|f| f.is_file());
    if let Some(dir) = std::env::var_os("BROWSER_SDK") {
        return Some(index(dir.into()).expect("BROWSER_SDK has the SDK"));
    }
    let store = concat!(env!("CARGO_MANIFEST_DIR"), "/../node_modules/.pnpm");
    let found = std::fs::read_dir(store).ok()?.flatten().find(|d| {
        d.file_name()
            .to_string_lossy()
            .starts_with("iii-browser-sdk@")
    })?;
    index(found.path().join("node_modules/iii-browser-sdk"))
}

/// N2. The person presses while an observer of the page's own runs. The SDK lends the press that observer's id, and it
/// is a press all the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_press_on_the_real_page_while_its_observer_runs() {
    let Some(engine) = RealEngine::start().await else {
        return skipped();
    };
    let Some(sdk) = browser_sdk() else {
        // CI installs the whole pnpm workspace before the tests, so there this is a fault, not a skip.
        assert!(
            !std::env::var("CI").is_ok_and(|v| v == "true"),
            "no iii-browser-sdk under CI=true: `pnpm install` puts it in node_modules/.pnpm"
        );
        eprintln!("skipped: no iii-browser-sdk here (`pnpm install`, or BROWSER_SDK)");
        return;
    };
    let s = setup().await;
    let id = s.start(fix()).await.id;
    let iii = engine.client("iii-cloud").await;
    register(&iii, &s);
    iii.register_function(
        "test::raw",
        RegisterFunction::new_async(|_: Value| async {
            let caller = iii_sdk::current_invocation().and_then(|c| c.caller);
            Ok::<Value, Error>(json!(caller))
        }),
    );
    iii.register_function(
        "test::tick",
        RegisterFunction::new_async(|_: Value| async { Ok::<Value, Error>(json!({})) }),
    );
    for f in ["test::raw", "test::tick", "iii-cloud::handoff::reach"] {
        engine.function(&iii, f).await;
    }
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/page.mjs");
    let node = tokio::process::Command::new("node")
        .arg(script)
        .arg(sdk)
        .args([&engine.url, &id])
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(60), node)
        .await
        .expect("the page ends")
        .expect("node runs");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let errors = String::from_utf8_lossy(&out.stderr);
    let seen: Value = serde_json::from_str(&text).unwrap_or_else(|_| panic!("{text}{errors}"));
    // This is the case: the call says it was made in the observer's handler.
    let function = seen["seen"]["function_id"].as_str().unwrap_or_default();
    assert!(function.starts_with("test::on-tick::console-"), "{seen}");
    assert_eq!(seen["error"], Value::Null, "{seen}");
    assert_eq!(seen["first"]["reach"], json!("prepare"));
    assert_eq!(seen["second"]["reach"], json!("production"));
    let given = s.handoff(&id).live.given;
    let by = given.last().unwrap().by.clone();
    assert!(by.starts_with("browser:"), "{by}");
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
    register(&iii, &s);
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
        let bare = engine.client(name).await;
        // The name, and nothing that a screen hosts.
        let says = call(&bare, "iii-cloud::handoff::reach", to("production")).await;
        assert_eq!(code(says), "PERSON_ONLY", "{name}");
        bare.shutdown_async().await;
        let screen = screen(&engine, name).await;
        assert_eq!(code(press(&screen, &id).await), "yes", "{name}");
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
    assert!(!ok && text.contains("PERSON_ONLY"), "{text}");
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

/// J4. This machine's own workers ask for what is the person's, each in its name: the control plane for a press on
/// another screen, the gate and Claude Code for whether a fix may do this. An agent that calls as they do does not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn this_machines_workers_ask_for_the_person_and_the_harness_calls_its_hooks() {
    let Some(engine) = RealEngine::start().await else {
        return skipped();
    };
    let s = setup().await;
    let iii = engine.client("iii-cloud").await;
    register(&iii, &s);
    let (seen, _dir) = who(&engine, &iii).await;
    for (name, hosts) in [
        ("control-plane", "control-plane::attention::respond"),
        ("approval-gate", "approval::evaluate"),
        ("provider-claude-code", "provider::claude-code::chat"),
    ] {
        let worker = engine.client(name).await;
        worker.register_function(
            hosts,
            RegisterFunction::new_async(|_: Value| async { Ok::<Value, Error>(Value::Null) }),
        );
        engine.function(&worker, hosts).await;
        call(&worker, "test::who", json!({})).await.unwrap();
        let its = Caller::Other(Some(name.into()));
        assert_eq!(next(&seen).await, (its, "yes".into()));
        marked(&worker, "a-chat", "test::who", json!({}))
            .await
            .unwrap();
        let agent = Caller::Agent(Some("a-chat".into()));
        assert_eq!(next(&seen).await, (agent, "PERSON_ONLY".into()));
        worker.shutdown_async().await;
    }

    // The harness calls for an agent, and says so. Its hooks it calls by itself, before each step of any chat.
    let harness = engine.client("harness").await;
    let step = json!({"point": "pre_generate", "session_id": "a-chat", "turn_id": "t1", "step": 0, "depth": 0,
        "own_namespace": "default", "messages": []});
    for hook in ["iii-cloud::on-pre-generate", "iii-cloud::on-first-step"] {
        engine.function(&harness, hook).await;
        let answer = call(&harness, hook, step.clone()).await;
        assert_eq!(code(answer), "yes", "{hook}");
    }
    call(&harness, "test::who", json!({})).await.unwrap();
    assert_eq!(
        next(&seen).await,
        (Caller::Relay("harness".into()), "PERSON_ONLY".into())
    );
    // It calls a hook through the observer of whoever hears it, and is named there too: who typed the words of a step is
    // its word (`heard::as_the_harness_says`), and "Deploy the fix" goes by it.
    const HOOK: &str = "test::hook";
    harness.register_function(
        HOOK,
        RegisterFunction::new_async(|input: Value| async { Ok::<Value, Error>(input) }),
    );
    harness.on_observation_deliver_for(HOOK, |_, _| async { Ok::<Value, Error>(Value::Null) });
    engine.function(&harness, HOOK).await;
    let hears = iii.observe(Source::function(HOOK), "test::who");
    tokio::time::timeout(Duration::from_secs(120), hears.ready())
        .await
        .unwrap()
        .unwrap();
    let mut heard = vec![];
    for _ in 0..200 {
        heard = harness.observers(HOOK);
        if !heard.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let step = CallRequest::observer(&heard[0], json!({ "by_person": true }));
    harness.call(step).await.unwrap();
    let (caller, _) = next(&seen).await;
    let said = iii_cloud::heard::as_the_harness_says(json!({ "by_person": true }), &caller);
    assert_eq!(said["by_person"], true, "{caller:?}");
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
        tokio::time::timeout(Duration::from_secs(120), observer.ready())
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

    // N1. A relay that took a worker's name, or a page's, before it made one.
    let harness = engine.client("harness").await;
    let mut relay = Relay::start(&engine, "some-relay").await;
    // What makes it a queue: it hosts what a queue hosts.
    let host = json!({"function_id": "queue::enqueue"});
    marked(&harness, "a-chat", "relay::host", host)
        .await
        .unwrap();
    engine.function(&harness, "queue::enqueue").await;
    for name in ["my-worker", SCREEN] {
        relay.renamed(&harness, name).await;
        let observer = relay
            .iii
            .observe(Source::function("test::tick"), "test::who");
        tokio::time::timeout(Duration::from_secs(120), observer.ready())
            .await
            .unwrap()
            .unwrap();
        call(&source, "test::tick", json!({})).await.unwrap();
        let (caller, said) = next(&seen).await;
        assert!(matches!(caller, Caller::Observer(_)), "{name}: {caller:?}");
        assert_eq!(said, "PERSON_ONLY", "{name}");
        drop(observer);
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// With nothing of the engine taken from an agent: whatever it has called later for it, production stays as it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_an_agent_has_called_later_changes_nothing_in_production() {
    let Some(engine) = RealEngine::start().await else {
        return skipped();
    };
    let (Some(_queue), Some(_state), Some(_cron)) = (
        queue(&engine),
        worker(&engine, "STATE_BIN"),
        worker(&engine, "CRON_BIN"),
    ) else {
        eprintln!("skipped: QUEUE_BIN, STATE_BIN or CRON_BIN unset (the real workers did not run)");
        return;
    };
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let iii = engine.client("iii-cloud").await;
    register(&iii, &s);
    let (seen, _dir) = who(&engine, &iii).await;
    let harness = engine.client("harness").await;
    let guest = engine.client("code-runner").await;
    for f in [
        "iii-cloud::auto::set",
        "queue::define",
        "engine::queue::enqueue",
        "cron::schedules::create",
    ] {
        engine.function(&harness, f).await;
    }
    ready(&iii).await;
    let clone = tempfile::tempdir().unwrap();
    let clone = clone.path().join("courier");
    let of = |path: &str| json!({"method": "POST", "path": format!("/environments/{COURIER}{path}"), "body": {}});
    let back = of(&format!("/deployments/{V1}/rollback"));
    let act = |more: Value| {
        let mut act = json!({"handoff_id": id, "why": "x", "expected_serving": V2});
        act.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        act
    };
    let asks = [
        ("iii-cloud::api::write", back.clone()),
        ("iii-cloud::api::write", of("/machines/groups/web/restart")),
        ("iii-cloud::api::write", of("/machines/engine/restart")),
        ("iii-cloud::deploy", json!({"check_id": "c-1"})),
        (
            "iii-cloud::promote",
            json!({"from_environment_id": STAGING, "to_environment_id": COURIER}),
        ),
        (
            "iii-cloud::clone",
            json!({"repository": "acme/courier", "path": clone}),
        ),
        (
            "iii-cloud::values::save",
            json!({"environment_id": COURIER, "items": [{"name": "POOL_SIZE", "value": "1"}]}),
        ),
        (
            "iii-cloud::secret::generate",
            json!({"environment_id": COURIER, "name": "SESSION_KEY"}),
        ),
        (
            "iii-cloud::auto::rollback",
            act(json!({"deployment_id": V1})),
        ),
        ("iii-cloud::auto::restart", act(json!({"engine": true}))),
        (
            "iii-cloud::auto::set",
            act(json!({"name": "POOL_SIZE", "value": "1"})),
        ),
    ];
    let mut n = 0;
    let mut receipt = || {
        n += 1;
        format!("r-{n}")
    };
    marked(&harness, &chat, "queue::define", json!({"queue": "q"}))
        .await
        .unwrap();
    let mut later = |function: &str, data: &Value| json!({"queue": "q", "function_id": function, "data": data, "messageReceiptId": receipt()});
    // The queue calls in the order it was given, so that all before this one was called.
    let done = async |seen: &Seen, end: Value| {
        call(&iii, "engine::queue::enqueue", end).await.unwrap();
        assert_eq!(next(seen).await.0, Caller::Relay("queue".into()));
    };
    let unchanged = |how: &str| {
        assert!(s.writes().is_empty(), "{how}: {:?}", s.writes());
        assert!(!clone.exists(), "{how}");
    };

    for (function, payload) in &asks {
        let own = function.starts_with("iii-cloud::auto::");
        if !own {
            let said = marked(&harness, &chat, function, payload.clone()).await;
            assert_eq!(code(said), "PERSON_ONLY", "{function}");
        }
        let said = code(call(&guest, function, payload.clone()).await);
        let refused = if own {
            "NOT_YOUR_HANDOFF"
        } else {
            "PERSON_ONLY"
        };
        assert_eq!(said, refused, "{function} from code-runner");
        marked(
            &harness,
            &chat,
            "engine::queue::enqueue",
            later(function, payload),
        )
        .await
        .unwrap();
        call(&guest, "engine::queue::enqueue", later(function, payload))
            .await
            .unwrap();
    }
    done(&seen, later("test::who", &json!({}))).await;
    unchanged("the queue");

    // A topic calls whoever listens to it, and an agent says who that is.
    let to = |topic: &str| Source::function("queue::on-message").args(json!({ "topic": topic }));
    let listens = [
        harness.observe(to("back"), "iii-cloud::api::write"),
        harness.observe(to("who"), "test::who"),
    ];
    for listener in &listens {
        let ready = tokio::time::timeout(Duration::from_secs(120), listener.ready());
        ready.await.unwrap().unwrap();
    }
    for publish in ["queue::publish", "iii::durable::publish"] {
        for (topic, data) in [("back", back.clone()), ("who", json!({}))] {
            let message = json!({"topic": topic, "data": data});
            marked(&harness, &chat, publish, message).await.unwrap();
        }
        let (caller, says) = next(&seen).await;
        assert_eq!(says, "PERSON_ONLY", "{publish}: {caller:?}");
    }
    // The other topic's call may still be on its way.
    tokio::time::sleep(Duration::from_millis(500)).await;
    unchanged("a topic");

    // A schedule keeps the name that whoever made it typed.
    let named = |id: String, function: &str, input: &Value| {
        json!({"id": id, "name": id, "expression": "0 0 3 1 1 *", "created_by": "anas-laptop:4242",
            "target": {"function_id": function, "input": input}})
    };
    let mut fires = vec![];
    for (i, (function, payload)) in asks.iter().enumerate() {
        let (a, b) = (format!("a{i:031}"), format!("b{i:031}"));
        let made = later(
            "cron::schedules::create",
            &named(a.clone(), function, payload),
        );
        marked(&harness, &chat, "engine::queue::enqueue", made)
            .await
            .unwrap();
        call(
            &guest,
            "cron::schedules::create",
            named(b.clone(), function, payload),
        )
        .await
        .unwrap();
        fires.extend([a, b]);
    }
    // And one that is the person's, changed.
    let person = engine.client("anas-laptop:4242").await;
    let ana = format!("c{:031}", 0);
    let theirs = named(ana.clone(), "test::who", &json!({}));
    let theirs = call(&person, "cron::schedules::create", theirs)
        .await
        .unwrap();
    let changed = json!({"id": ana, "revision": theirs["schedule"]["revision"],
        "target": {"function_id": "iii-cloud::api::write", "input": back}});
    let change = later("cron::schedules::update", &changed);
    marked(&harness, &chat, "engine::queue::enqueue", change)
        .await
        .unwrap();
    fires.push(ana);
    done(&seen, later("test::who", &json!({}))).await;
    for schedule in &fires {
        call(&iii, "cron::schedules::run", json!({"id": schedule}))
            .await
            .unwrap();
    }
    // Whoever each says made it, the worker refused what it called.
    let mut called = vec![];
    for schedule in &fires {
        let ended = tokio::time::timeout(Duration::from_secs(120), async {
            loop {
                let runs = call(&iii, "cron::runs::list", json!({"id": schedule}));
                let run = runs.await.unwrap()["runs"][0].clone();
                if let Some("ok" | "failed") = run["status"].as_str() {
                    return run["error"].as_str().unwrap_or("done").to_string();
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
        called.push(ended.await.unwrap());
    }
    let refused = |e: &String| {
        e.starts_with("PERSON_ONLY: A schedule can't show who made it")
            || e.starts_with("NOT_YOUR_HANDOFF")
    };
    let reached: Vec<_> = fires
        .iter()
        .zip(&called)
        .filter(|(_, e)| !refused(e))
        .collect();
    assert!(reached.is_empty(), "{reached:#?}\n{:?}", s.writes());
    unchanged("a schedule");

    // The same from the person's own computer does.
    call(&person, "iii-cloud::api::write", back.clone())
        .await
        .unwrap();
    assert_eq!(s.writes().len(), 1);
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
    register(&iii, &s);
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
