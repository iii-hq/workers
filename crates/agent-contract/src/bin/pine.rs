//! Scripted agent and adapter for examples/pine.json.
#[path = "pine/agent.rs"]
mod agent;
#[path = "pine/features.rs"]
mod features;
#[path = "pine/lifecycle.rs"]
mod lifecycle;

use anyhow::Result;
use iii_sdk::{IIIClient, InitOptions, RegisterFunction, errors::Error, register_worker};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env,
    sync::{Arc, Mutex},
};
use tokio::{
    sync::{mpsc, oneshot},
    time::{Duration, sleep},
};

struct Input {
    action: String,
    data: Value,
    taken: oneshot::Sender<()>,
}
type Runs = Arc<Mutex<HashMap<String, (mpsc::UnboundedSender<Input>, bool)>>>;

#[tokio::main]
async fn main() -> Result<()> {
    let fault = env::args().nth(1).unwrap_or_default();
    let meta = iii_sdk::runtime::WorkerMetadata {
        name: "pine".into(),
        ..Default::default()
    };
    let client = Arc::new(register_worker(
        &env::var("III_URL")?,
        InitOptions {
            metadata: Some(meta),
            ..Default::default()
        },
    ));
    let runs = Runs::default();
    lifecycle::recover(&client, &fault).await?;
    for action in [
        "models", "turn", "cancel", "steer", "answer", "release", "describe",
    ] {
        let name = format!("pine::harness::{action}");
        let (worker, active, fault) = (client.clone(), runs.clone(), fault.clone());
        client.register_function(
            name,
            RegisterFunction::new_async(move |req: Value| {
                let (worker, active, fault) = (worker.clone(), active.clone(), fault.clone());
                async move {
                    let reply = dispatch(worker, active, &fault, action, req).await;
                    Ok::<_, Error>(reply)
                }
            })
            .metadata(json!({"internal":true})),
        );
    }
    std::future::pending::<()>().await;
    Ok(())
}

fn message(req: &Value) -> &str {
    req["message"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
}

async fn dispatch(
    client: Arc<IIIClient>,
    runs: Runs,
    fault: &str,
    action: &str,
    req: Value,
) -> Value {
    let id = req["turn_id"].as_str().unwrap_or_default().to_owned();
    match action {
        "models" => features::models(),
        "release" => lifecycle::release(&req, fault),
        "describe" => {
            json!({"id":if fault=="wrong-namespace"{"oak"}else{"pine"},"name":"Pine","state":"ready",
            "capabilities":{"stop":true,"steer":true,"model":true,"effort":true,"attachments":true,"switch_from":true,"switch_to":true}})
        }
        "turn" => {
            if message(&req) == "Refuse" {
                return json!({"accepted":false,"reason":"Cannot start"});
            }
            if fault == "late-accept" {
                sleep(Duration::from_secs(11)).await;
                return json!({"accepted":true});
            }
            let (tx, rx) = mpsc::unbounded_channel();
            {
                let mut active = runs.lock().unwrap();
                if active.contains_key(&id) {
                    return json!({"accepted":true});
                }
                active.insert(id.clone(), (tx, message(&req) == "Listen"));
            }
            let fault = fault.to_owned();
            tokio::spawn(async move {
                if let Err(e) = agent::run(&client, &req, rx, &runs, &fault).await {
                    eprintln!("Pine: {e}");
                    runs.lock().unwrap().remove(&id);
                }
            });
            json!({"accepted":true})
        }
        "cancel" if fault == "stop-ignored" => json!({"cancelling":true}),
        _ => {
            let (taken, receipt) = oneshot::channel();
            let sent = runs
                .lock()
                .unwrap()
                .get(&id)
                .is_some_and(|(tx, listening)| {
                    (action != "steer" || *listening)
                        && tx
                            .send(Input {
                                action: action.to_owned(),
                                data: req,
                                taken,
                            })
                            .is_ok()
                });
            let delivered = sent && receipt.await.is_ok();
            match action {
                "cancel" => json!({"cancelling":delivered}),
                "answer" => json!({"delivered":delivered}),
                // The stand-in takes messages while listening. Other turns queue them.
                _ => json!({"accepted":delivered}),
            }
        }
    }
}
