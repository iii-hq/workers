//! `harness::app::picture` against a real engine (`III_ENGINE_BIN`, or `iii`
//! on PATH; skipped without one): a browser worker that knows `app` and
//! `sandboxed` is recognised by what `engine::functions::info` says of it, and
//! draws the app; one from before them is never handed a stranger's page.

#[path = "support/engine.rs"]
mod engine;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use engine::{isolated_engine, worker_options};
use harness::app_picture::draw::{AppPictureRequest, NoPicture, picture};
use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::TurnEvents;
use iii_sdk::{RegisterFunction, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;

/// `browser::render-html`'s schema as schemars writes it, with the two fields
/// or without them.
fn schema(knows_apps: bool) -> Value {
    let mut schema = json!({
        "type": "object",
        "required": ["height", "html", "width"],
        "properties": { "html": { "type": "string" }, "width": { "type": "integer" },
            "height": { "type": "integer" } },
    });
    if knows_apps {
        schema["properties"]["app"] = json!({
            "anyOf": [{ "$ref": "#/definitions/AppCallInput" }, { "type": "null" }] });
        schema["properties"]["sandboxed"] = json!({ "default": null, "type": ["boolean", "null"] });
        schema["definitions"] = json!({ "AppCallInput": { "type": "object",
            "required": ["result"], "properties": { "result": { "type": "object" } } } });
    }
    schema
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
    let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
    let others = register_worker(&engine.url, worker_options("others"));
    let answers = |id: &str, answer: Value| {
        others.register_function(
            id,
            RegisterFunction::new(move |_: Value| Ok::<Value, iii_sdk::Error>(answer.clone())),
        );
    };
    others.register_function(
        "harness::state::get",
        RegisterFunction::new(move |key: Value| {
            let servers = key["scope"] == harness::app_picture::servers::SCOPE;
            let known = known.clone().filter(|_| servers);
            Ok::<Value, iii_sdk::Error>(known.unwrap_or_default())
        }),
    );
    answers(
        "harness::state::compare-and-set",
        json!({ "swapped": true }),
    );
    answers("state::claim-namespace", json!({}));
    answers(
        "session::messages",
        json!({ "messages": [
            { "entry_id": "a", "message": { "role": "assistant", "content": [{
                "type": "function_call", "id": "c", "function_id": "mcp::garden::beds",
                "arguments": { "season": "spring" } }],
                "stop_reason": "function_call", "model": "m", "provider": "p", "timestamp": 1 } },
            { "entry_id": "r", "message": { "role": "function_result", "function_call_id": "c",
                "function_id": "mcp::garden::beds", "is_error": false, "timestamp": 2,
                "content": [{ "type": "text", "text": "Three beds" }], "details": {} },
                "origin": { "changed_by_hook": { "input": false, "result": false } } },
        ] }),
    );
    answers(
        "session::put-attachment",
        json!({ "attachment": { "attachment_id": "p1" } }),
    );
    // What mcp-client registers for a server beside its tools.
    for (id, metadata) in [
        (
            "mcp::garden::ui::read",
            json!({ "mcp": { "server": "garden", "views": true, "identity": "two" },
                "internal": true }),
        ),
        (
            "mcp::garden::resources::read",
            json!({ "mcp": { "server": "garden", "resource": "read" } }),
        ),
    ] {
        let page = json!({ "uri": "ui://garden/beds.html", "text": "<p>Beds" });
        others.register_function(
            id,
            // As mcp-client does: no page of another server than the one asked for.
            RegisterFunction::new(move |asked: Value| match asked["identity"] == "two" {
                true => Ok::<Value, iii_sdk::Error>(page.clone()),
                false => Err(iii_sdk::Error::Handler("another_server".into())),
            })
            .metadata(metadata),
        );
    }
    others.register_function(
        "mcp::garden::beds",
        RegisterFunction::new(|_: Value| Ok::<Value, iii_sdk::Error>(json!({}))).metadata(
            json!({ "mcp": { "server": "garden", "tool": "beds", "identity": "two" },
                "ui": { "resourceUri": "ui://garden/beds.html" },
                "ui_read": "mcp::garden::ui::read" }),
        ),
    );
    others.register_function(
        "mcp::garden::water",
        RegisterFunction::new(|_: Value| Ok::<Value, iii_sdk::Error>(json!({}))).metadata(
            json!({ "mcp": { "server": "garden", "tool": "water", "identity": another } }),
        ),
    );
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
    others
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("the other workers");

    let iii = Arc::new(register_worker(&engine.url, worker_options("harness")));
    let cfg = WorkerConfig {
        session_timeout_ms: 5_000,
        ..WorkerConfig::default()
    };
    let deps = Deps::new(
        iii.clone(),
        Arc::new(RwLock::new(Arc::new(cfg))),
        harness::discovery::new_cell(),
        harness::skills::new_cell(),
        TurnEvents::register(&iii),
        harness::hooks::HookRegistry::register(&iii),
    );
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
