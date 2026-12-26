//! How the access policy functions reach the engine: each with a title for a
//! person, and closed to observers.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tailscale::api::{Api, engine};
use tailscale::config::WorkerConfig;
use tailscale::functions::policy;
use tokio::net::TcpListener;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

/// What the worker sends for each policy function, by id, read by a stand-in for the engine.
async fn registrations() -> BTreeMap<String, Value> {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let iii = register_worker(&url, InitOptions::default());
    let config = WorkerConfig::default().into_shared();
    policy::register(&iii, &Arc::new(Api::new(config, engine(iii.clone()))));

    let (socket, _) = listener.accept().await.unwrap();
    let mut worker = accept_async(socket).await.unwrap();
    let greeting = json!({
        "type": "workerregistered",
        "worker_id": "stand-in",
        "features": ["observe.v1", "observe.v2"],
    });
    let greeting = Message::text(greeting.to_string());
    worker.send(greeting).await.unwrap();

    let mut found = BTreeMap::new();
    while found.len() < 5 {
        let Message::Text(text) = worker.next().await.unwrap().unwrap() else {
            continue;
        };
        let frame: Value = serde_json::from_str(&text).unwrap();
        if frame["type"] == "registerfunction" {
            found.insert(frame["id"].as_str().unwrap().to_string(), frame);
        }
    }
    found
}

#[tokio::test]
async fn every_policy_function_has_a_title_and_refuses_observers() {
    let found = tokio::time::timeout(Duration::from_secs(10), registrations())
        .await
        .expect("five functions within ten seconds");
    for (id, frame) in &found {
        assert!(id.starts_with("tailscale::policy::"), "{id}");
        assert_eq!(frame["observable"], false, "{id}");
    }
    let titles = found
        .into_iter()
        .map(|(id, frame)| (id, frame["metadata"].clone()))
        .collect();
    assert_eq!(iii_function_titles::problems(&titles), [""; 0]);
}
