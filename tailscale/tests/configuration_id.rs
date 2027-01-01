//! Boot the worker against a stand-in engine and call a function with the settings it loaded.

use std::fs;
use std::path::Path;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::process::Command;
use tokio::time::timeout;
use tokio_tungstenite::{accept_async, tungstenite::Message};

const FUNCTION: &str = "tailscale::configuration-id";
const ADD: &str = "tailscale::serve::add";
const ENTRY: &str = "project-tailscale";
const INVOCATION: &str = "00000000-0000-4000-8000-000000000001";
const BROKEN: &str = "node_guard: {ports: [443]}\ndefault_https_port: pasted-secret";
const WAIT: Duration = Duration::from_secs(20);

#[derive(Default)]
struct Engine {
    stored: Option<Value>,
    no_service: bool,
    delete_on_ensure: bool,
    calls: Vec<String>,
    registered: bool,
    registration: Value,
    answer: Value,
    log: String,
}

#[tokio::test]
async fn a_renamed_entry_is_the_one_registered_and_the_one_reported() {
    let engine = boot(Engine::default(), Seed::None, FUNCTION).await;
    assert_eq!(
        engine.calls,
        ["configuration::ensure", "configuration::get"]
    );
    assert_eq!(engine.registration["metadata"]["internal"], true);
    assert_eq!(engine.answer["result"], json!({ "id": ENTRY }));
}

#[tokio::test]
async fn an_unusable_seed_stops_before_any_registration() {
    for (seed, reason) in [
        (Seed::File(BROKEN), "default_https_port"),
        (Seed::File("api: {api_key: pasted-secret}"), "api.api_key"),
        (Seed::File("api: [pasted-secret"), "invalid YAML"),
        (Seed::File("tailscale: []"), "expected a map"),
        (Seed::Missing, "cannot read seed file"),
    ] {
        let engine = boot(Engine::default(), seed, ADD).await;
        assert_eq!(engine.calls, ["configuration::get"]);
        assert!(!engine.registered);
        assert!(engine.log.contains("seed.yaml"), "{}", engine.log);
        assert!(engine.log.contains(reason), "{}", engine.log);
    }
}

#[tokio::test]
async fn null_is_absent_and_a_missing_service_is_a_failure() {
    for engine in [
        Engine {
            stored: Some(Value::Null),
            ..Engine::default()
        },
        Engine {
            no_service: true,
            ..Engine::default()
        },
    ] {
        let engine = boot(engine, Seed::File(BROKEN), ADD).await;
        assert_eq!(engine.calls, ["configuration::get"]);
        assert!(!engine.registered);
        assert!(engine.log.contains("default_https_port"));
        assert_eq!(engine.log.contains("function_not_found"), engine.no_service);
    }
}

#[tokio::test]
async fn a_broken_seed_leaves_the_stored_settings_in_force() {
    let engine = Engine {
        stored: Some(json!({"default_https_port": 8443, "node_guard": {}})),
        ..Engine::default()
    };
    let engine = boot(engine, Seed::File(BROKEN), ADD).await;
    assert!(engine.log.contains("default_https_port"));
    assert!(engine.log.contains("using stored settings"));
    assert!(engine.answer["error"].to_string().contains("port 8443"));
}

#[tokio::test]
async fn a_concurrent_delete_cannot_install_defaults_or_start_the_worker() {
    let engine = Engine {
        stored: Some(json!({"node_guard": {}})),
        delete_on_ensure: true,
        ..Engine::default()
    };
    let engine = boot(engine, Seed::File(BROKEN), ADD).await;
    assert_eq!(
        engine.calls,
        [
            "configuration::get",
            "configuration::ensure",
            "configuration::get"
        ]
    );
    assert!(!engine.registered);
    assert!(engine.log.contains("no stored tailscale settings"));
}

#[tokio::test]
async fn a_good_seed_goes_straight_to_ensure() {
    let seed = Seed::File("tailscale:\n  default_https_port: 9443\n  node_guard: {}");
    let engine = boot(Engine::default(), seed, ADD).await;
    assert_eq!(
        engine.calls,
        ["configuration::ensure", "configuration::get"]
    );
    assert!(engine.answer["error"].to_string().contains("port 9443"));
}

enum Seed {
    None,
    Missing,
    File(&'static str),
}

async fn boot(mut engine: Engine, seed: Seed, function: &str) -> Engine {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let url = format!("ws://{address}");
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "seed-{}-{}",
        std::process::id(),
        address.port()
    ));
    fs::create_dir(&folder).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_tailscale"));
    if !matches!(seed, Seed::None) {
        let file = folder.join("seed.yaml");
        if let Seed::File(contents) = seed {
            fs::write(&file, contents).unwrap();
        }
        command.arg("--config").arg(file);
    }
    let log = folder.join("log");
    let out = fs::File::create(&log).unwrap();
    let mut worker = command
        .kill_on_drop(true)
        .env("HOME", &folder)
        // A test must never find a real CLI.
        .env("PATH", &folder)
        .env("III_URL", &url)
        .env("III_ENGINE_WS_URL", &url)
        .env("III_CONFIG_NAME", ENTRY)
        .env_remove("III_TAILSCALE_NODE_GUARD")
        .env("RUST_LOG", "warn")
        .env("OTEL_ENABLED", "false")
        .stdout(out.try_clone().unwrap())
        .stderr(out)
        .spawn()
        .unwrap();
    drop(command);
    timeout(WAIT, ask(listener, &mut engine, function))
        .await
        .expect("the worker answers or exits");
    if engine.answer.is_null() {
        let status = timeout(WAIT, worker.wait()).await.unwrap().unwrap();
        assert!(!status.success());
    } else {
        worker.kill().await.unwrap();
    }
    engine.log = fs::read_to_string(log).unwrap();
    fs::remove_dir_all(folder).unwrap();
    assert!(!engine.log.contains("pasted-secret"));
    engine
}

async fn ask(listener: TcpListener, engine: &mut Engine, function: &str) {
    let (stream, _) = listener.accept().await.unwrap();
    let mut socket = accept_async(stream).await.unwrap();
    let hello = json!({
        "type": "workerregistered",
        "worker_id": "stand-in",
        "features": ["observe.v1", "observe.v2"],
    });
    socket.send(Message::text(hello.to_string())).await.unwrap();
    while let Some(Ok(frame)) = socket.next().await {
        let Message::Text(text) = frame else {
            continue;
        };
        let frame: Value = serde_json::from_str(&text).unwrap();
        let reply = match frame["type"].as_str() {
            Some("invocationresult") if frame["invocation_id"] == INVOCATION => {
                engine.answer = frame;
                return;
            }
            Some("registerfunction") => {
                let id = frame["id"].as_str().unwrap();
                engine.registered |= id.starts_with("tailscale::");
                if id != function {
                    continue;
                }
                engine.registration = frame;
                let mut data = json!({ "_caller_worker_id": "ade" });
                if function == ADD {
                    data["target"] = json!("3000");
                }
                json!({
                    "type": "invokefunction",
                    "invocation_id": INVOCATION,
                    "function_id": function,
                    "data": data,
                })
            }
            Some("invokefunction") if frame["invocation_id"].is_string() => engine.reply(&frame),
            _ => continue,
        };
        socket.send(Message::text(reply.to_string())).await.unwrap();
    }
}

impl Engine {
    fn reply(&mut self, frame: &Value) -> Value {
        let mut reply = json!({
            "type": "invocationresult",
            "invocation_id": frame["invocation_id"],
            "function_id": frame["function_id"],
        });
        let function = frame["function_id"].as_str().unwrap();
        let data = &frame["data"];
        if function.starts_with("configuration::") {
            self.calls.push(function.to_string());
            assert_eq!(data["id"], ENTRY);
        }
        match function {
            "configuration::ensure" => {
                if self.delete_on_ensure {
                    self.stored = None;
                }
                let action = if self.calls.len() == 1 {
                    assert!(data["initial_value"].is_object());
                    self.stored = Some(data["initial_value"].clone());
                    "seeded"
                } else {
                    assert!(data.get("initial_value").is_none());
                    if self.stored.is_some() {
                        "preserved"
                    } else {
                        self.stored = Some(Value::Null);
                        "registered"
                    }
                };
                reply["result"] = json!({
                    "action": action,
                    "entry": { "id": ENTRY, "value": self.stored },
                });
            }
            "configuration::get" => {
                let raw = data["raw"].as_bool().unwrap_or_default();
                assert_eq!(raw, self.calls.len() == 1);
                if self.no_service {
                    reply["error"] = json!({
                        "code": "function_not_found",
                        "message": "no service",
                    });
                } else if let Some(value) = &self.stored {
                    reply["result"] = json!({ "value": value });
                } else {
                    reply["error"] = json!({"code": "NOT_FOUND", "message": "no entry"});
                }
            }
            _ => reply["result"] = json!({}),
        }
        reply
    }
}
