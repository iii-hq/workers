//! Which functions say that a person must allow each call an agent makes
//! (`metadata.needs_human`), read from the registrations the engine receives.

#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use iii_sdk::{CallRequest, InitOptions, register_worker};
use serde_json::{Value, json};
use tailscale::config::WorkerConfig;

const NEEDS_HUMAN: &[&str] = &[
    "tailscale::accounts::switch",
    "tailscale::cert",
    "tailscale::connect",
    "tailscale::devices::authorize",
    "tailscale::devices::delete",
    "tailscale::devices::expire",
    "tailscale::devices::ip::set",
    "tailscale::devices::key-expiry::set",
    "tailscale::devices::rename",
    "tailscale::devices::routes::set",
    "tailscale::devices::tags::set",
    "tailscale::disconnect",
    "tailscale::drive::share",
    "tailscale::exit-node::set",
    "tailscale::file::send",
    "tailscale::keys::create",
    "tailscale::keys::delete",
    "tailscale::login",
    "tailscale::logout",
    "tailscale::prefs::set",
    "tailscale::serve::add",
    "tailscale::share",
];

const NEEDS_NO_HUMAN: &[&str] = &[
    "tailscale::accounts::list",
    "tailscale::configuration",
    "tailscale::dns::status",
    "tailscale::drive::list",
    "tailscale::exit-node::suggest",
    "tailscale::lock::status",
    "tailscale::metrics",
    "tailscale::netcheck",
    "tailscale::prefs::get",
    "tailscale::serve::list",
    "tailscale::status",
    "tailscale::version",
];

const NOT_MARKED: &[&str] = &[
    "tailscale::bugreport",
    "tailscale::devices::get",
    "tailscale::devices::list",
    "tailscale::devices::routes::list",
    "tailscale::dns::query",
    "tailscale::drive::unshare",
    "tailscale::exit-node::list",
    "tailscale::file::receive",
    "tailscale::file::targets",
    "tailscale::ip",
    "tailscale::keys::get",
    "tailscale::keys::list",
    "tailscale::peers::list",
    "tailscale::ping",
    "tailscale::serve::remove",
    "tailscale::serve::reset",
    "tailscale::share::stop",
    "tailscale::update",
    "tailscale::whois",
];

#[tokio::test]
async fn every_function_carries_exactly_its_mark() {
    let registered: Arc<Mutex<BTreeMap<String, Value>>> = Arc::default();
    let log = registered.clone();
    let engine = fake_engine::start(move |message| match message["type"].as_str() {
        Some("registerfunction") => {
            log.lock().unwrap().insert(
                message["id"].as_str().unwrap().to_string(),
                message["metadata"]["needs_human"].clone(),
            );
            Vec::new()
        }
        Some("invokefunction") if message["invocation_id"].is_string() => {
            vec![json!({ "type": "invocationresult",
                "invocation_id": message["invocation_id"],
                "function_id": message["function_id"], "result": null })]
        }
        _ => Vec::new(),
    })
    .await;
    let iii = register_worker(&engine.url, InitOptions::default());
    let config = Arc::new(arc_swap::ArcSwap::from_pointee(WorkerConfig::default()));
    tailscale::functions::register_all(&iii, config);
    // Sent after the registrations, so its answer means all of them arrived.
    iii.call(CallRequest {
        function_id: "test::registered".into(),
        payload: Value::Null,
        action: None,
        timeout_ms: Some(10_000),
    })
    .await
    .unwrap();

    let expected: BTreeMap<String, Value> = [
        (NEEDS_HUMAN, json!(true)),
        (NEEDS_NO_HUMAN, json!(false)),
        (NOT_MARKED, Value::Null),
    ]
    .into_iter()
    .flat_map(|(ids, mark)| ids.iter().map(move |id| (id.to_string(), mark.clone())))
    .collect();
    assert_eq!(*registered.lock().unwrap(), expected);
    iii.shutdown_async().await;
}
