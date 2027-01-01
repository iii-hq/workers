//! `github::items::on-change` as a page hears it, against
//! `tests/fixtures/demo-gh.py`: at once after a write, with the item's id, and
//! only what the page chose.

#[path = "support/webhook_engine.rs"]
#[allow(dead_code)]
mod engine;
mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use engine::{Engine, wait};
use github::config::Config;
use github::configuration::config_cell;
use github::items::on_change::{ItemsChanged, ON_CHANGE_FN, OnChangeArgs, register};
use iii_sdk::{CallRequest, Capture, Error, IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};

/// The event its handler returns, and the args of its observers.
#[test]
fn the_schemas_match_their_goldens() {
    let event = schemars::schema_for!(ItemsChanged);
    let event = serde_json::to_string_pretty(&event).unwrap() + "\n";
    support::check_golden("schemas/github.items.on-change.event.json", &event).unwrap();
    let args = schemars::schema_for!(OnChangeArgs);
    let args = serde_json::to_string_pretty(&args).unwrap() + "\n";
    support::check_golden("schemas/github.items.on-change.args.json", &args).unwrap();
}

/// A page that observes with these args, and what it has heard.
async fn page(console: &Arc<IIIClient>, target: &str, args: Value) -> Arc<Mutex<Vec<Value>>> {
    let heard: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = heard.clone();
    console.register_function(
        target,
        RegisterFunction::new_async(move |event: Value| {
            let log = log.clone();
            async move {
                log.lock().unwrap().push(event);
                Ok::<_, Error>(Value::Null)
            }
        }),
    );
    let source = Source::function(ON_CHANGE_FN)
        .namespace("github")
        .args(args)
        .capture([Capture::Input]);
    let observer = console.observe(source, target);
    tokio::time::timeout(Duration::from_secs(10), observer.ready())
        .await
        .expect("the observer is answered")
        .expect("the observer is accepted");
    heard
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_write_reaches_the_pages_that_show_it() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state.json");
    std::fs::write(&state, r#"{"now":"2026-12-18T17:26:00Z"}"#).unwrap();
    let config = Config {
        gh_executable: format!("{}/tests/fixtures/demo-gh.py", env!("CARGO_MANIFEST_DIR")),
        token: state.to_str().unwrap().into(),
        ..Config::default()
    };
    let cell = config_cell(config);
    let mut engine = Engine::start().await;
    let iii = engine.client("github").await;
    let console = engine.client("console").await;
    let called = github::events::register_on_called(&iii);
    github::functions::register_all(&iii, &cell, &called);
    register(&iii, &cell).await;
    for function in [
        ON_CHANGE_FN,
        "github::pr::comment",
        "github::pr::create",
        "github::pr::reviewers",
        "github::pr::edit",
        "github::comment::react",
        "github::branch::create",
    ] {
        engine.function("github", function).await;
    }
    let frames = engine.frames();
    let registered = frames
        .iter()
        .find(|f| f["type"] == "registerfunction" && f["id"] == ON_CHANGE_FN);
    let registered = registered.unwrap();
    assert_eq!(registered["private"], true);
    assert_eq!(registered["args_format"]["title"], "OnChangeArgs");

    let comment = |number: u64| {
        let payload = json!({ "repo": "acme/shop", "number": number, "body": "Soon." });
        let request = CallRequest::new("github::pr::comment", payload);
        console.call(request.namespace("github").timeout(Duration::from_secs(20)))
    };
    let calls = || {
        let frames = engine.frames().into_iter();
        let calls = frames.filter(|f| f["type"] == "invokefunction");
        calls.filter(|f| f["function_id"] == ON_CHANGE_FN).count()
    };
    // Nobody observes it: a write calls nothing, and GitHub hears of nothing
    // but the write.
    comment(482).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(calls(), 0);
    let asked = |state: &std::path::Path| {
        let text = std::fs::read_to_string(state).unwrap();
        let state: Value = serde_json::from_str(&text).unwrap();
        state["calls"].as_array().unwrap().len()
    };
    assert_eq!(asked(&state), 1);

    let of = |scope: &str| json!({ "places": [{ "host": "github.com", "scope": scope }], "kinds": ["pull_request"] });
    let shop = page(&console, "console::shop", of("acme/shop")).await;
    let docs = page(&console, "console::docs", of("acme/docs")).await;
    // Whoever observes is looked for at once, and not two minutes later.
    wait(|| {
        let text = std::fs::read_to_string(&state).unwrap_or_default();
        let state: Value = serde_json::from_str(&text).unwrap_or_default();
        let calls = state["calls"].as_array().into_iter().flatten();
        let looks = calls.filter(|call| call.to_string().contains("graphql"));
        looks.count() >= 2
    })
    .await;
    comment(482).await.unwrap();
    // A look that runs meanwhile may see the same change at GitHub.
    let written = |heard: &Arc<Mutex<Vec<Value>>>| -> Vec<Value> {
        let heard = heard.lock().unwrap().clone().into_iter();
        heard.filter(|e| e["input"]["by"] == "worker").collect()
    };
    wait(|| !written(&shop).is_empty()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let heard = written(&shop);
    assert_eq!(heard.len(), 1, "{heard:?}");
    let event: ItemsChanged = serde_json::from_value(heard[0]["input"].clone()).unwrap();
    assert_eq!(event.items, ["pull_request:github.com/acme/shop#482"]);
    assert_eq!(event.places[0].scope, "acme/shop");
    let event = serde_json::to_value(&event).unwrap();
    assert_eq!(event["by"], "worker");
    assert!(!event.to_string().contains("Soon."), "nothing of the text");
    assert!(docs.lock().unwrap().is_empty(), "it chose another place");

    // So does a write that is no gh command. A comment does not say what it is
    // on, and a branch is no item.
    let pull = "pull_request:github.com/acme/shop#482";
    let either = json!(["issue:github.com/acme/shop#482", pull]);
    let heart = json!({ "number": 482, "node_id": "PR_shop_482", "reaction": "heart", "on": true });
    let writes = [
        (
            "github::pr::reviewers",
            json!({ "number": 482, "add": ["leo"] }),
            json!([pull]),
        ),
        (
            "github::pr::edit",
            json!({ "number": 482, "add_assignees": ["leo"] }),
            json!([pull]),
        ),
        ("github::comment::react", heart, either),
        (
            "github::branch::create",
            json!({ "branch": "x" }),
            json!([]),
        ),
    ];
    // One was heard before these.
    for (heard, (function, more, items)) in (2..).zip(writes) {
        let mut payload = more;
        payload["repo"] = json!("acme/shop");
        let request = CallRequest::new(function, payload).namespace("github");
        let done = console.call(request.timeout(Duration::from_secs(20))).await;
        assert!(done.is_ok(), "{function}: {done:?}");
        wait(|| written(&shop).len() == heard).await;
        let last = written(&shop).pop().unwrap();
        assert_eq!(last["input"]["items"], items, "{function}");
    }

    // Only the github worker calls it.
    let forged = CallRequest::new(ON_CHANGE_FN, event).namespace("github");
    let refused = console.call(forged.timeout(Duration::from_secs(5))).await;
    assert!(refused.unwrap_err().to_string().contains("FORBIDDEN"));
    engine.shutdown().await;
}
