//! Whoever used the Rust worker finds the same functions in the one in iii: the same names and descriptions, the same
//! arguments, and the same of them needed.

use std::collections::BTreeMap;

use iii_sdk::{CallRequest, IIIClient, register_worker};
use serde_json::{Value, json};

#[path = "../../../../../llm-router/tests/support/engine_fixture.rs"]
mod engine_fixture;
use engine_fixture::*;

async fn call(iii: &IIIClient, id: &str, payload: Value) -> Value {
    let request = CallRequest {
        function_id: id.into(),
        payload,
        action: None,
        timeout_ms: Some(5000),
    };
    iii.call(request)
        .await
        .unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// The arguments of a function: each name, and whether it is needed.
fn arguments(schema: &Value) -> BTreeMap<String, bool> {
    let needed = |n: &str| {
        schema["required"]
            .as_array()
            .is_some_and(|r| r.iter().any(|r| r == n))
    };
    schema["properties"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(n, _)| (n.clone(), needed(n)))
        .collect()
}

async fn functions(iii: &IIIClient) -> BTreeMap<String, Value> {
    let listed = call(
        iii,
        "engine::functions::list",
        json!({"include_internal": true}),
    )
    .await;
    let mut out = BTreeMap::new();
    for f in listed["functions"].as_array().expect("functions") {
        let id = f["function_id"].as_str().expect("an id");
        // How a worker hears of its settings and of the router, and where it keeps what it was asked, are its own matter.
        let own = ["config", "on_router_ready", "join_router", "keep_request"];
        if id.starts_with("provider::anthropic::") && !own.iter().any(|o| id.contains(o)) {
            let info = call(iii, "engine::functions::info", json!({"function_id": id})).await;
            out.insert(id.to_string(), info);
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn the_functions_are_those_of_the_rust_worker() {
    let engine = engine_or_skip!();
    let iii = register_worker(&engine.url, test_init_options());
    real::register::register_provider(iii.clone())
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let rust = functions(&iii).await;
    iii.shutdown_async().await;
    drop(engine);

    let engine = engine_or_skip!();
    let iii = register_worker(&engine.url, test_init_options());
    provider_anthropic::register::register_provider(iii.clone())
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let ours = functions(&iii).await;

    let names = |f: &BTreeMap<String, Value>| f.keys().cloned().collect::<Vec<_>>();
    assert_eq!(names(&rust), names(&ours));
    let mut wrong = vec![];
    for (id, old) in &rust {
        let mut new = ours[id].clone();
        // `refresh_models` also says here whether the list came from Anthropic.
        if let Some(p) = new["response_schema"]["properties"].as_object_mut() {
            p.remove("discovery");
        }
        let mut same = |what: &str, a: String, b: String| {
            if a != b {
                wrong.push(format!("{id}: {what}\n  rust: {a}\n  iii:  {b}"))
            }
        };
        for what in ["description", "metadata"] {
            same(what, old[what].to_string(), new[what].to_string());
        }
        for what in ["request_schema", "response_schema"] {
            same(
                what,
                format!("{:?}", arguments(&old[what])),
                format!("{:?}", arguments(&new[what])),
            );
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
