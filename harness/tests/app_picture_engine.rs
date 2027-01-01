//! `harness::app::picture` against a real engine (`III_ENGINE_BIN`, or `iii`
//! on PATH; skipped without one): a browser worker that knows `app` and
//! `sandboxed` is recognised by what `engine::functions::info` says of it, and
//! draws the app; one from before them is never handed a stranger's page.

#[path = "support/engine.rs"]
mod engine;
#[path = "app_picture_engine/real_client.rs"]
mod real_client;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use engine::{isolated_engine, worker_options};
use harness::app_picture::draw::{AppPictureRequest, NoPicture, picture};
use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::TurnEvents;
use iii_sdk::{IIIClient, RegisterFunction, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;

/// What mcp-client registers for a server with an app.
const AS_REGISTERED: &str = include_str!("../../mcp-client/tests/fixtures/server_with_an_app.json");

/// `browser::render-html`'s schema as the browser worker's own test wrote it
/// down, without the two fields for apps, or with them. Where that worker has
/// none yet, they stand here as schemars writes them.
fn schema(knows_apps: bool) -> Value {
    const WRITTEN: &str =
        include_str!("../../browser/tests/golden/schemas/browser.render-html.json");
    let written: Value = serde_json::from_str(WRITTEN).unwrap();
    let mut schema = written["request_schema"].clone();
    let fields = schema["properties"].as_object_mut().unwrap();
    if !knows_apps {
        fields.remove("app");
        fields.remove("sandboxed");
    } else if !fields.contains_key("app") {
        fields.insert("app".into(), json!({ "type": ["object", "null"] }));
        fields.insert(
            "sandboxed".into(),
            json!({ "default": null, "type": ["boolean", "null"] }),
        );
    }
    schema
}

fn answer(others: &IIIClient, id: &str, value: Value) {
    others.register_function(
        id,
        RegisterFunction::new(move |_: Value| Ok::<_, iii_sdk::Error>(value.clone())),
    );
}

fn session(others: &IIIClient, arguments: Value, result: Value) {
    answer(
        others,
        "session::messages",
        json!({ "messages": [
            { "entry_id": "a", "message": { "role": "assistant", "content": [{
                "type": "function_call", "id": "c", "function_id": "mcp::garden::beds",
                "arguments": arguments }],
                "stop_reason": "function_call", "model": "m", "provider": "p", "timestamp": 1 } },
            { "entry_id": "r", "message": { "role": "function_result", "function_call_id": "c",
                "function_id": "mcp::garden::beds", "is_error": false, "timestamp": 2,
                "content": result["content"], "details": result },
                "origin": { "changed_by_hook": { "input": false, "result": false } } },
        ] }),
    );
    answer(
        others,
        "session::put-attachment",
        json!({ "attachment": { "attachment_id": "p1" } }),
    );
}

fn browser(others: &IIIClient, knows_apps: bool) -> Arc<Mutex<Vec<Value>>> {
    let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
    let seen = asked.clone();
    others.register_function(
        "browser::render-html",
        RegisterFunction::new(move |request: Value| {
            seen.lock().unwrap().push(request);
            Ok::<Value, iii_sdk::Error>(json!({ "data": "AA==", "mime": "image/webp",
                "width": 1520, "height": 600, "page": { "width": 760, "height": 300 },
                "measured": true, "errors": [] }))
        })
        .request_format(schema(knows_apps)),
    );
    asked
}

fn dependencies(iii: &Arc<IIIClient>) -> Deps {
    let cfg = WorkerConfig {
        session_timeout_ms: 5_000,
        ..WorkerConfig::default()
    };
    Deps::new(
        iii.clone(),
        Arc::new(RwLock::new(Arc::new(cfg))),
        harness::discovery::new_cell(),
        harness::skills::new_cell(),
        TurnEvents::register(iii),
        harness::hooks::HookRegistry::register(iii),
    )
}

/// The picture of a stored call of `mcp::garden::beds`, and what the browser
/// worker was asked for. `known`: what is noted of the servers so far.
/// `another`: which server a second tool of the same name says it is of.
async fn drawn_by(
    knows_apps: bool,
    known: Option<Value>,
    another: &str,
) -> Option<(Value, Vec<Value>)> {
    let engine = isolated_engine().await?;
    let others = register_worker(&engine.url, worker_options("others"));
    others.register_function(
        "harness::state::get",
        RegisterFunction::new(move |key: Value| {
            let servers = key["scope"] == harness::app_picture::servers::SCOPE;
            let known = known.clone().filter(|_| servers);
            Ok::<Value, iii_sdk::Error>(known.unwrap_or_default())
        }),
    );
    answer(
        &others,
        "harness::state::compare-and-set",
        json!({ "swapped": true }),
    );
    answer(&others, "state::claim-namespace", json!({}));
    session(
        &others,
        json!({ "season": "spring" }),
        json!({ "content": [{ "type": "text", "text": "Three beds" }] }),
    );
    // The server's functions as mcp-client registers them, by its own test.
    let registered: Vec<Value> = serde_json::from_str(AS_REGISTERED).unwrap();
    for function in registered {
        let id = function["id"].as_str().unwrap().to_string();
        let mut metadata = function["metadata"].clone();
        if let Some(identity) = metadata["mcp"].get_mut("identity") {
            *identity = json!(if id == "mcp::garden::water" {
                another
            } else {
                "two"
            });
        }
        let takes = function["request_format"].clone();
        let page = json!({ "uri": "ui://garden/beds.html", "text": "<p>Beds" });
        let answer = move |asked: Value| {
            // As mcp-client does: only what it says it takes, and no page of
            // another server than the one asked for.
            let known = takes["properties"].as_object().cloned().unwrap_or_default();
            let asked = asked.as_object().cloned().unwrap_or_default();
            // The engine adds who calls, as `_caller_worker_id`.
            let mut given = asked.keys().filter(|field| !field.starts_with('_'));
            let unknown = given.find(|field| !known.contains_key(*field));
            match (unknown, asked.get("identity")) {
                (Some(field), _) => Err(iii_sdk::Error::Handler(format!("unknown: {field}"))),
                (None, Some(identity)) if identity == "two" => Ok(page.clone()),
                _ => Err(iii_sdk::Error::Handler("another_server".into())),
            }
        };
        others.register_function(
            &id,
            RegisterFunction::new(answer)
                .request_format(function["request_format"].clone())
                .metadata(metadata),
        );
    }
    let asked = browser(&others, knows_apps);
    others
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("the other workers");

    let iii = Arc::new(register_worker(&engine.url, worker_options("harness")));
    let deps = dependencies(&iii);
    let request = AppPictureRequest {
        session_id: "s".into(),
        entry_id: "r".into(),
        dark: false,
        again: false,
    };
    let answer = picture(&deps, request).await.expect("an answer");
    let answer = answer.expect("the call brought an app");
    let asked = asked.lock().unwrap().clone();
    Some((serde_json::to_value(answer).unwrap(), asked))
}

#[tokio::test]
async fn a_browser_worker_that_knows_apps_is_recognised_and_draws() {
    let Some((answer, asked)) = drawn_by(true, None, "two").await else {
        return;
    };
    assert_eq!(answer["picture"]["attachment_id"], "p1", "{answer}");
    let [asked] = asked.as_slice() else {
        panic!("drawn {} times", asked.len());
    };
    assert_eq!(asked["sandboxed"], true);
    assert_eq!(asked["app"]["arguments"], json!({ "season": "spring" }));
    assert_eq!(asked["app"]["result"]["content"][0]["text"], "Three beds");
}

#[tokio::test]
async fn one_from_before_apps_never_gets_the_page() {
    let Some((answer, asked)) = drawn_by(false, None, "two").await else {
        return;
    };
    assert_eq!(
        answer["reason"],
        serde_json::to_value(NoPicture::NoBrowser).unwrap()
    );
    assert!(asked.is_empty(), "{asked:?}");
}

#[tokio::test]
async fn another_server_behind_a_known_name_is_asked_about_and_not_drawn() {
    let known = json!({ "servers": { "default/garden": { "identity": "one" } } });
    let Some((answer, asked)) = drawn_by(true, Some(known), "two").await else {
        return;
    };
    assert_eq!(answer["reason"], "server_changed", "{answer}");
    assert_eq!(
        answer["changed"],
        json!({ "identity": "two", "read": true })
    );
    assert!(asked.is_empty(), "{asked:?}");
}

#[tokio::test]
async fn a_server_whose_tools_disagree_about_which_it_is_is_not_drawn() {
    let Some((answer, asked)) = drawn_by(true, None, "one").await else {
        return;
    };
    assert_eq!(answer["reason"], "unread", "{answer}");
    assert!(asked.is_empty(), "{asked:?}");
}
