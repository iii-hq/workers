//! What only an engine can say: who calls, who may observe, and what is kept in its traces. Needs `III_ENGINE_BIN`, and
//! is skipped without it. One test, since the SDK's telemetry is one for the whole process.
mod support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, ObserveRejection, Observer, RegisterFunction, Source};
use oauth::api::ids;
use oauth::callers::{Callers, Directory};
use oauth::config::Live;
use oauth::error::codes;
use oauth::functions::{self, Ctx};
use oauth::provider::{ProviderClient, REQUEST_TIMEOUT};
use oauth::secret::Secret;
use oauth::store::Vault;
use oauth::worker::Worker;
use serde_json::{Value, json};
use support::engine::{Engine, call, code, wait_for};
use support::{APP_SECRET, MARK, MemoryVault, StandIn, part, settings};
use url::Url;

/// `secrets` on the engine, over a vault in memory.
fn serve_secrets(iii: &IIIClient, vault: &Arc<MemoryVault>) {
    let gone = || Error::Remote {
        code: "SECRET_NOT_FOUND".into(),
        message: "no such secret".into(),
        stacktrace: None,
    };
    let own = vault.clone();
    iii.register_function(
        "secrets::resolve",
        RegisterFunction::new_async(move |request: Value| {
            let own = own.clone();
            async move {
                let reference = request["ref"].as_str().unwrap_or_default();
                match own.read(reference).await {
                    Ok(Some(value)) => Ok::<Value, Error>(json!({ "value": value })),
                    _ => Err(gone()),
                }
            }
        }),
    );
    let own = vault.clone();
    iii.register_function(
        "secrets::compare-and-set",
        RegisterFunction::new_async(move |request: Value| {
            let own = own.clone();
            async move {
                assert_eq!(request["consumers"], json!(["oauth"]));
                let name = request["name"].as_str().unwrap_or_default();
                let expected = request["expected"].as_str().map(Secret::new);
                let value = Secret::new(request["value"].as_str().unwrap_or_default());
                let swapped = own.swap(name, expected.as_ref(), &value).await;
                Ok::<Value, Error>(json!({ "swapped": swapped.unwrap() }))
            }
        }),
    );
}

/// The http worker's side of its routes: the observers, to call through.
fn serve_http(iii: &IIIClient) -> Arc<Mutex<Vec<Observer>>> {
    let routes = Arc::new(Mutex::new(Vec::new()));
    let kept = routes.clone();
    iii.on_observer_added_for("http::on-request", move |observer: Observer| {
        let kept = kept.clone();
        async move {
            kept.lock().unwrap().push(observer);
            Ok::<(), ObserveRejection>(())
        }
    });
    iii.register_function(
        "http::on-request",
        RegisterFunction::new(|request: Value| Ok::<Value, Error>(request))
            .args_format_value(json!({ "type": "object" }))
            .private(),
    );
    iii.register_function(
        "http::status",
        RegisterFunction::new(|_: Value| Ok::<Value, Error>(json!({ "port": 3111 }))),
    );
    routes
}

async fn request(
    http: &IIIClient,
    routes: &Mutex<Vec<Observer>>,
    path: &str,
    frame: Value,
) -> Value {
    let route = routes
        .lock()
        .unwrap()
        .iter()
        .find(|route| route.args::<Value>().is_ok_and(|args| args["path"] == path))
        .cloned()
        .expect("the route is served");
    http.call(CallRequest::observer(&route, frame))
        .await
        .expect("the page answers")
}

/// Every trace the engine kept, as text.
async fn traces(probe: &IIIClient) -> String {
    let list = call(probe, "engine::traces::list", json!({}))
        .await
        .expect("the engine lists its traces");
    let mut text = list.to_string();
    let mut ids = Vec::new();
    trace_ids(&list, &mut ids);
    ids.sort();
    ids.dedup();
    for id in ids {
        let spans = call(probe, "engine::traces::spans", json!({ "trace_id": id }))
            .await
            .expect("the engine reads a trace");
        text.push_str(&spans.to_string());
    }
    text
}

fn trace_ids(value: &Value, ids: &mut Vec<String>) {
    match value {
        Value::Object(fields) => {
            ids.extend(
                fields
                    .get("trace_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            );
            fields.values().for_each(|value| trace_ids(value, ids));
        }
        Value::Array(items) => items.iter().for_each(|value| trace_ids(value, ids)),
        _ => {}
    }
}

async fn traces_with(probe: &IIIClient, text: &str) -> String {
    let start = Instant::now();
    loop {
        let all = traces(probe).await;
        if all.contains(text) {
            return all;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "{text} never got into the traces"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// As in main(), the SDK records no payloads, and that is said before there is any thread: in a process of its own.
/// That the engine keeps them otherwise is shown in `end_to_end.rs`.
#[test]
fn o2_o4_o5_o7_o8_callers_observers_and_traces() {
    const OFF: &str = "III_DISABLE_TRACE_PAYLOADS";
    if std::env::var(OFF).as_deref() != Ok("1") {
        let own = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["o2_o4_o5_o7_o8_callers_observers_and_traces", "--exact"])
            .arg("--nocapture")
            .env(OFF, "1")
            .status()
            .unwrap();
        assert!(own.success());
        return;
    }
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
        .block_on(callers_observers_and_traces());
}

async fn callers_observers_and_traces() {
    let Some(engine) = Engine::start().await else {
        eprintln!("SKIPPED: III_ENGINE_BIN is unset, so no caller and no trace was checked");
        return;
    };
    let probe = engine.client("control", None).await;
    probe.register_function(
        "control::echo",
        RegisterFunction::new(|payload: Value| Ok::<Value, Error>(payload)),
    );
    wait_for(&probe, "control::echo").await;
    let page = engine.client("browser:0a1b2c3d", None).await;

    let provider = StandIn::start().await;
    let vault = Arc::new(MemoryVault::default());
    vault.put("APP", APP_SECRET);
    let secrets = engine.client("secrets", None).await;
    serve_secrets(&secrets, &vault);
    let http = engine.client("http", None).await;
    let routes = serve_http(&http);
    wait_for(&probe, "secrets::compare-and-set").await;
    wait_for(&probe, "http::on-request").await;

    let iii = engine.client("oauth", None).await;
    let live = Arc::new(Live::default());
    live.apply(&settings(&provider.uri()));
    let events = iii.clone();
    let worker = Worker::new(
        live,
        iii.clone(),
        ProviderClient::new(REQUEST_TIMEOUT),
        Arc::new(move |token: &str| functions::tell_changed(&events, token)),
    );
    let ctx = Ctx::new(worker, Callers::new(iii.clone(), iii.namespace()));
    functions::register(&iii, &ctx);
    functions::serve_pages(&iii, &ctx);
    for id in ids::UNOBSERVABLE {
        wait_for(&probe, id).await;
    }
    let since = Instant::now();
    while routes.lock().unwrap().len() < 2 {
        assert!(since.elapsed() < Duration::from_secs(30), "no two routes");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // A person signs in on a page.
    let begun = call(&page, ids::START, json!({ "token": "mail" }))
        .await
        .unwrap();
    let link = begun["url"].as_str().unwrap().rsplit('/').next().unwrap();
    let frame = json!({ "path_params": { "link": link } });
    let straight = call(&page, ids::START_PAGE, frame.clone()).await;
    assert_eq!(code(straight), codes::INVALID_REQUEST, "only through http");
    let reply = request(&http, &routes, "/oauth/start/:link", frame).await;
    let address = Url::parse(reply["headers"]["location"].as_str().unwrap()).unwrap();
    let cookie = reply["headers"]["set-cookie"].as_str().unwrap();
    let frame = json!({
        "path_params": { "provider": "google" },
        "query_params": { "state": part(&address, "state"), "code": format!("code-{MARK}") },
        "headers": { "cookie": cookie.split(';').next().unwrap() },
    });
    let reply = request(&http, &routes, "/oauth/callback/:provider", frame).await;
    assert!(
        reply["body"].as_str().unwrap().contains("Signed in"),
        "{reply}"
    );
    let status = json!({ "login_id": begun["login_id"] });
    let status = call(&page, ids::STATUS, status).await.unwrap();
    assert_eq!(status["state"], "done", "{status}");

    // Its reader gets the token, and nobody else does.
    let email = engine.client("email", None).await;
    let ask = json!({ "provider": "mail" });
    let got = call(&email, ids::GET_TOKEN, ask.clone()).await.unwrap();
    assert_eq!(got["type"], "oauth");
    assert_eq!(got["access_token"], format!("access-{MARK}-1"));
    assert!(got["expires_at"].is_i64(), "{got}");
    assert_eq!(got.as_object().unwrap().len(), 3);
    let unknown = json!({ "provider": "openai-codex" });
    let nothing = call(&email, ids::GET_TOKEN, unknown).await.unwrap();
    assert!(nothing.is_null());

    let marked = CallRequest::new(ids::GET_TOKEN, ask.clone())
        .metadata(json!({ "__harness_session": "a-chat" }));
    assert_eq!(code(email.call(marked).await), codes::TOKEN_FORBIDDEN, "O4");
    let key = json!({ "provider": "mail", "bind_key": "a-made-up-public-key-as-text-only" });
    let persons = json!({ "login_id": begun["login_id"] });
    for name in ["web", "fp", "queue"] {
        let other = engine.client(name, None).await;
        for (id, payload) in [
            (ids::GET_TOKEN, &ask),
            (ids::GET_ID_TOKEN, &ask),
            (ids::SIGN_IN_FOR, &key),
        ] {
            let refused = call(&other, id, payload.clone()).await;
            assert_eq!(code(refused), codes::TOKEN_FORBIDDEN, "{name} {id}");
        }
        // A worker may ask how its own sign-in stands, and learns nothing of the person's.
        let refused = call(&other, ids::SIGN_IN_RESULT, persons.clone()).await;
        let expected = match name {
            "web" => codes::UNKNOWN_SIGN_IN,
            _ => codes::TOKEN_FORBIDDEN,
        };
        assert_eq!(code(refused), expected, "{name}");
    }
    let namesake = engine.client("email", Some("elsewhere")).await;
    let across = CallRequest::new(ids::GET_TOKEN, ask.clone()).namespace("default");
    assert_eq!(
        code(namesake.call(across).await),
        codes::TOKEN_FORBIDDEN,
        "O7"
    );

    // An ID token goes the same way, and this one has none.
    assert_eq!(
        code(call(&email, ids::GET_ID_TOKEN, ask.clone()).await),
        codes::INVALID_REQUEST
    );
    for (id, payload) in [
        (ids::GET_ID_TOKEN, &ask),
        (ids::SIGN_IN_FOR, &key),
        (ids::SIGN_IN_RESULT, &persons),
    ] {
        let marked = CallRequest::new(id, payload.clone())
            .metadata(json!({ "__harness_session": "a-chat" }));
        assert_eq!(
            code(email.call(marked).await),
            codes::TOKEN_FORBIDDEN,
            "{id}"
        );
    }

    // The list is for the page and the terminal, and holds no value.
    let refused = call(&email, ids::LIST, json!({})).await;
    assert_eq!(code(refused), codes::PERSON_ONLY);
    let terminal = engine.client("iii-cli:call", None).await;
    let list = call(&terminal, ids::LIST, json!({})).await.unwrap();
    assert_eq!(list["tokens"][0]["state"], "works", "{list}");
    assert!(!list.to_string().contains(MARK), "{list}");

    // The engine says so when it knows no such name. No answer is something else.
    let who = |name: &str| probe.ask("engine::workers::info", json!({ "name": name }));
    assert!(matches!(who("browser:0a1b2c3d").await, Ok(None)));
    assert!(matches!(who("email").await, Ok(Some(_))));
    let nothing = probe.ask("made-up::nobody", json!({})).await;
    assert!(nothing.is_err(), "{nothing:?}");

    // `iii call` without telemetry has no name, and is the terminal all the same. A program without one that offers
    // functions is a worker: it neither removes a sign-in nor starts one.
    let said = engine.nameless_cli(ids::LIST).await;
    assert!(said.contains("\"tokens\""), "{said}");
    let worker = engine.client("laptop:4711", None).await;
    worker.register_function(
        "made-up::function",
        RegisterFunction::new(|payload: Value| Ok::<Value, Error>(payload)),
    );
    wait_for(&probe, "made-up::function").await;
    for id in [ids::REMOVE, ids::START, ids::LIST] {
        let refused = call(&worker, id, json!({ "token": "mail" })).await;
        assert_eq!(code(refused), codes::PERSON_ONLY, "{id}");
    }
    let still = call(&email, ids::GET_TOKEN, ask.clone()).await.unwrap();
    assert_eq!(still["access_token"], format!("access-{MARK}-1"));

    // Nobody observes any of it.
    email.register_function(
        "email::sink",
        RegisterFunction::new(|payload: Value| Ok::<Value, Error>(payload)),
    );
    wait_for(&probe, "email::sink").await;
    for id in ids::UNOBSERVABLE {
        let observer = email.observe(Source::function(id), "email::sink");
        let ready = tokio::time::timeout(Duration::from_secs(10), observer.ready()).await;
        let refused = ready.expect("the engine answers").map(|()| Value::Null);
        assert_eq!(code(refused), "NOT_OBSERVABLE", "{id}");
    }

    // Everything above has a trace by the time this last call does, and none of them holds a value.
    call(&page, "control::echo", json!({})).await.unwrap();
    tokio::time::sleep(Duration::from_secs(6)).await;
    let all = traces_with(&probe, ids::GET_TOKEN).await;
    let verifier = &provider.asked()[0]["code_verifier"];
    for secret in [MARK, verifier.as_str(), link] {
        assert!(!all.contains(secret), "a value is in the traces");
    }
}
