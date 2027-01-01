//! Run the binary against a loopback engine. No provider, vault or project is needed.
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    process::{Child, Command, Stdio},
    time::Duration,
};
use tokio::net::TcpListener;
use tokio_tungstenite::{accept_async, tungstenite::Message};

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn registers_typed_functions_and_serves_status_without_running_a_backup() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut worker = Worker(
        Command::new(env!("CARGO_BIN_EXE_backup"))
            .env_clear()
            .env("HOME", home.path())
            .env(
                "III_URL",
                format!("ws://{}", listener.local_addr().unwrap()),
            )
            .env("OTEL_ENABLED", "false")
            // Blank, so the entry keeps its built-in name.
            .env("III_CONFIG_NAME", " ")
            .current_dir(home.path())
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    );
    tokio::time::timeout(Duration::from_secs(30), async {
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = accept_async(stream).await.unwrap();
        let registered = json!({
            "type":"workerregistered","worker_id":"backup-test",
            "features":["observe.v1","observe.v2","local-dispatch.v1"]
        });
        socket.send(Message::Text(registered.to_string().into())).await.unwrap();
        let mut seen = iii_function_titles::Functions::new();
        let mut ensured = false;
        let id = "00000000-0000-0000-0000-000000000001";
        loop {
            let Message::Text(text) = socket.next().await.unwrap().unwrap() else {
                continue;
            };
            let frame: Value = serde_json::from_str(&text).unwrap();
            let reply = match frame["type"].as_str().unwrap() {
                "invokefunction" if frame["invocation_id"].is_string() => {
                    let result = match frame["function_id"].as_str().unwrap() {
                        "configuration::ensure" => {
                            let settings = &frame["data"]["initial_value"];
                            assert_eq!(settings["destination"], "local");
                            assert_eq!(settings["daily_at"], "03:00");
                            assert_eq!(settings["keep_days"], 14);
                            assert_eq!(frame["data"]["metadata"]["ui_form"], "backup");
                            assert_eq!(frame["data"]["id"], "backup");
                            ensured = true;
                            json!({"action":"seeded","entry":{"id":"backup","value":settings}})
                        }
                        "configuration::get" => json!({"value":{"daily_at":""}}),
                        other => panic!("unexpected startup call: {other}"),
                    };
                    json!({"type":"invocationresult","invocation_id":frame["invocation_id"],
                           "function_id":frame["function_id"],"result":result})
                }
                "registerfunction" if frame["id"].as_str().unwrap().starts_with("backup::") => {
                    assert!(ensured);
                    assert_ne!(frame["private"], true);
                    assert!(frame.get("args_format").is_none());
                    assert_eq!(frame["request_format"]["type"], "object");
                    if frame["metadata"]["internal"] == true {
                        continue;
                    }
                    assert!(frame["response_format"]["properties"]["running"].is_object());
                    seen.insert(frame["id"].as_str().unwrap().to_owned(), frame["metadata"].clone());
                    if seen.len() != 5 {
                        continue;
                    }
                    assert_eq!(iii_function_titles::problems(&seen), [""; 0]);
                    assert_eq!(seen.keys().cloned().collect::<BTreeSet<_>>(), BTreeSet::from(["backup::run","backup::prepare","backup::finish",
                                      "backup::rehearse","backup::status"].map(String::from)));
                    json!({"type":"invokefunction","invocation_id":id,"function_id":"backup::status",
                           "data":{"_caller_worker_id":"caller"}})
                }
                "invocationresult" if frame["invocation_id"] == id => {
                    assert_eq!(frame["result"]["running"], false);
                    assert_eq!(frame["result"]["last_backup"], 0);
                    assert_eq!(frame["result"]["local_only"], true);
                    break;
                }
                _ => continue,
            };
            socket.send(Message::Text(reply.to_string().into())).await.unwrap();
        }
        assert!(Command::new("kill").arg("-TERM").arg(worker.0.id().to_string()).status().unwrap().success());
        loop {
            if let Some(exit) = worker.0.try_wait().unwrap() {
                assert!(exit.success());
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }).await.expect("backup worker timed out");
}
