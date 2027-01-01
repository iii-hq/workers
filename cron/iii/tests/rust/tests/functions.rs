//! Whoever used the Rust worker finds the same functions in the one in iii: the same names, titles and descriptions,
//! the same arguments, and the same of them needed.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::{CallRequest, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};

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
        // How a worker takes its settings over is its own matter.
        if !id.starts_with("cron::") || id == "cron::native-ui" {
            continue;
        }
        let info = call(iii, "engine::functions::info", json!({"function_id": id})).await;
        out.insert(id.to_string(), info);
    }
    out
}

fn connect(url: &str, name: &str) -> Arc<IIIClient> {
    let metadata = iii_sdk::runtime::WorkerMetadata {
        name: name.into(),
        ..Default::default()
    };
    Arc::new(register_worker(
        url,
        InitOptions {
            metadata: Some(metadata),
            ..Default::default()
        },
    ))
}

#[tokio::test]
async fn the_functions_are_those_of_the_rust_worker() {
    let Ok(url) = std::env::var("III_ENGINE_WS_URL") else {
        return;
    };
    let iii = connect(&url, "cron-rust");
    let boot = real::boot::start(iii.clone());
    tokio::time::sleep(Duration::from_millis(300)).await;
    let rust = functions(&iii).await;
    boot.shutdown().await;
    iii.shutdown_async().await;

    let iii = connect(&url, "cron-iii-asks");
    let boot = iii_cron::boot::start(iii.clone());
    tokio::time::sleep(Duration::from_millis(300)).await;
    let ours = functions(&iii).await;
    boot.shutdown().await;
    iii.shutdown_async().await;

    let names = |f: &BTreeMap<String, Value>| f.keys().cloned().collect::<Vec<_>>();
    assert_eq!(names(&rust), names(&ours));
    let titled: iii_function_titles::Functions = ours
        .iter()
        .map(|(id, f)| (id.clone(), f["metadata"].clone()))
        .collect();
    assert_eq!(iii_function_titles::problems(&titled), [""; 0]);
    let mut wrong = vec![];
    for (id, old) in &rust {
        let new = &ours[id];
        let mut same = |what: &str, a: String, b: String| {
            if a != b {
                wrong.push(format!("{id}: {what}\n  rust: {a}\n  iii:  {b}"))
            }
        };
        same(
            "description",
            old["description"].to_string(),
            new["description"].to_string(),
        );
        for m in ["title", "internal"] {
            same(
                m,
                old["metadata"][m].to_string(),
                new["metadata"][m].to_string(),
            )
        }
        let (mut asked, mut given) = (
            arguments(&old["request_schema"]),
            arguments(&old["response_schema"]),
        );
        // The Rust worker takes an `authority` here too and leaves it out, and does not say so.
        if ["pause", "resume", "skip", "delete"]
            .iter()
            .any(|n| *id == format!("cron::schedules::{n}"))
        {
            asked.insert("authority".into(), false);
        }
        // The engine puts it there, and no caller is to say it.
        asked.remove("_caller_worker_id");
        // What an answer always has, the one in iii also says so.
        let now = arguments(&new["response_schema"]);
        for (n, sure) in &mut given {
            *sure |= now.get(n) == Some(&true)
        }
        if id.starts_with("cron::on-") {
            asked = given.clone()
        }
        same(
            "arguments",
            format!("{asked:?}"),
            format!("{:?}", arguments(&new["request_schema"])),
        );
        same("answer", format!("{given:?}"), format!("{now:?}"));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
