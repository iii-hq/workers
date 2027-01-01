//! The functions of this worker against a fake engine that is slow: they are not
//! there before whoever observes `secrets::form::on-changed` was taken in, by the
//! engine's own word. By that the harness hears that this worker came, and it has to
//! before a worker can have a value from here.
mod support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use secrets::access::CallerDirectory;
use secrets::api::ids;
use secrets::backend::EngineCaller;
use secrets::detect::Detector;
use secrets::form::forms::Forms;
use secrets::form::ids as form;
use secrets::keys::EnvKey;
use secrets::manager::ManagerToken;
use secrets::{Ctx, Store, StorePaths};
use serde_json::{Value, json};

/// How long this engine takes to read that the observer was taken in.
const SLOW: Duration = Duration::from_millis(400);

/// What the engine saw, and when.
#[derive(Default)]
struct Saw {
    taken_in: Option<Instant>,
    /// It said that the observer is active.
    said: Option<Instant>,
    functions: Vec<(String, Instant)>,
}

/// Register against an engine where `observer` observes the forms, in the words of
/// `engine::observers::list`. `null`: nobody does. Without a state it is `pending`
/// until the worker takes it in, and `SLOW` longer.
async fn register(observer: Value) -> (Duration, Saw) {
    let saw: Arc<Mutex<Saw>> = Arc::default();
    let seen = saw.clone();
    let engine = support::fake_engine(move |frame| {
        let mut saw = seen.lock().unwrap();
        match frame["type"].as_str().unwrap_or_default() {
            "registerfunction" => {
                let id = frame["id"].as_str().unwrap().to_owned();
                saw.functions.push((id.clone(), Instant::now()));
                let listed = id == form::ON_CHANGED && !observer.is_null();
                let observers =
                    listed.then(|| json!({ "id": "harness", "target": "harness::heard" }));
                let observers: Vec<Value> = observers.into_iter().collect();
                vec![
                    json!({ "type": "functionregistered", "id": id, "namespace": "default",
                    "revision": 1, "local_dispatch": false, "observers": observers }),
                ]
            }
            "observerack" => {
                saw.taken_in.get_or_insert_with(Instant::now);
                Vec::new()
            }
            "invokefunction" if frame["function_id"] == "engine::observers::list" => {
                assert_eq!(frame["data"]["function_id"], form::ON_CHANGED);
                let mut row = observer.clone();
                if !row.is_null() && row["state"].is_null() {
                    let active = saw.taken_in.is_some_and(|at| at.elapsed() > SLOW);
                    row["state"] = json!(if active { "active" } else { "pending" });
                    if active {
                        saw.said.get_or_insert_with(Instant::now);
                    }
                }
                let rows: Vec<Value> = (!row.is_null()).then_some(row).into_iter().collect();
                vec![
                    json!({ "type": "invocationresult", "invocation_id": frame["invocation_id"],
                    "function_id": frame["function_id"], "result": { "observers": rows } }),
                ]
            }
            _ => Vec::new(),
        }
    })
    .await;
    let root = tempfile::tempdir().unwrap();
    let iii = Arc::new(support::connect(&engine.url, "secrets").await);
    let paths = StorePaths {
        data_dir: root.path().join("data/secrets"),
        key_file: None,
        key_dir: None,
        project_dir: None,
        dotenv: None,
    };
    let store = Arc::new(Store::new(paths, EnvKey::from_value(None)));
    let ctx = Arc::new(Ctx {
        iii: iii.clone(),
        forms: Forms::new(store.clone(), Arc::new(EngineCaller(iii.clone()))),
        store,
        callers: CallerDirectory::new(iii.clone()),
        manager: ManagerToken::new(None, None),
        detector: Detector {
            process_env: false,
            dotenv: None,
            shell: None,
            shell_timeout: Duration::from_secs(1),
        },
        env_watch: Default::default(),
    });
    let began = Instant::now();
    secrets::register(&ctx).await;
    let took = began.elapsed();
    let all = 2 + ids::ALL_FUNCTIONS.len() + form::ALL_FUNCTIONS.len();
    while saw.lock().unwrap().functions.len() < all {
        assert!(began.elapsed() < Duration::from_secs(10), "{all} functions");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    iii.shutdown_async().await;
    (took, std::mem::take(&mut *saw.lock().unwrap()))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_gives_a_value_out_before_the_engine_says_that_the_observer_is_active() {
    let (took, saw) = register(json!({ "id": "harness" })).await;
    let (taken_in, said) = (saw.taken_in.unwrap(), saw.said.unwrap());
    assert!(
        said - taken_in >= SLOW && took < Duration::from_secs(2),
        "{took:?}"
    );
    for (id, at) in &saw.functions {
        let event = [ids::ON_CHANGED, form::ON_CHANGED].contains(&id.as_str());
        assert_eq!(*at < said, event, "{id}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn who_this_worker_cannot_take_in_is_not_waited_for() {
    let reason = |code: &str| json!({ "code": code, "message": "" });
    for observer in [
        Value::Null,
        json!({ "id": "a", "state": "active" }),
        json!({ "id": "a", "state": "pending", "reason": reason("TARGET_UNAVAILABLE") }),
        json!({ "id": "a", "state": "suspended", "reason": reason("OBSERVER_DISCONNECTED") }),
        json!({ "id": "a", "state": "error", "reason": reason("OBSERVE_REJECTED") }),
    ] {
        let (took, _) = register(observer.clone()).await;
        assert!(took < Duration::from_millis(500), "{observer}: {took:?}");
    }
}

/// It starts late, and it does start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_seconds_are_waited_and_no_more() {
    for reason in [
        Value::Null,
        json!({ "code": "OWNER_UNAVAILABLE", "message": "" }),
    ] {
        let never = json!({ "id": "a", "state": "pending", "reason": reason });
        let (took, _) = register(never).await;
        let took = took.as_millis();
        assert!((2_000..3_000).contains(&took), "{took} ms");
    }
}
