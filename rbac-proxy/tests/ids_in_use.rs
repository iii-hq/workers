//! What the proxy does when another worker holds its function ids: it stops at
//! startup, and keeps serving when it finds out after a reconnect. The binary
//! runs against a stand-in engine, so this needs no `iii`.

use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::Message;

/// What the engine does with the proxy's registrations.
#[derive(Clone, Copy, PartialEq)]
enum Ids {
    Accepted,
    /// Accepted, but every call after them fails.
    AcceptedThenBusy,
    /// Another worker holds them.
    Refused,
    /// Another worker has the proxy's name: the worker itself is refused.
    NameTaken,
    /// The same, told only once the proxy asks for its configuration.
    NameTakenLate,
}

struct Engine {
    url: String,
    ids: Arc<Mutex<Ids>>,
    /// Every function id registered, over all connections.
    registered: Arc<Mutex<Vec<String>>>,
    drop_connection: Arc<Notify>,
}

// The handshake callback's error type is tungstenite's.
#[allow(clippy::result_large_err)]
async fn engine(ids: Ids) -> Engine {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let engine = Engine {
        url: format!("ws://{}", listener.local_addr().unwrap()),
        ids: Arc::new(Mutex::new(ids)),
        registered: Arc::default(),
        drop_connection: Arc::default(),
    };
    let (ids, registered) = (engine.ids.clone(), engine.registered.clone());
    let dropped = engine.drop_connection.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (ids, registered, dropped) = (ids.clone(), registered.clone(), dropped.clone());
            tokio::spawn(async move {
                let mut path = String::new();
                let upgrade = |req: &tokio_tungstenite::tungstenite::handshake::server::Request,
                               res| {
                    path = req.uri().path().to_string();
                    Ok(res)
                };
                let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, upgrade).await else {
                    return;
                };
                // The SDK's telemetry connection.
                if path == "/otel" {
                    while ws.next().await.is_some() {}
                    return;
                }
                let hello = json!({ "type": "workerregistered", "worker_id": "w",
                    "features": ["observe.v1", "observe.v2", "observe.capture"] });
                let refused = json!({ "type": "registrationrejected", "namespace": "default",
                    "code": "WORKER_NAMESPACE_CONFLICT", "worker_name": "rbac-proxy",
                    "owner_worker_id": "other" });
                let name_taken = *ids.lock().unwrap() == Ids::NameTaken;
                let first = if name_taken { &refused } else { &hello };
                let _ = ws.send(Message::text(first.to_string())).await;
                loop {
                    let message = tokio::select! {
                        _ = dropped.notified() => return,
                        message = ws.next() => message,
                    };
                    let Some(Ok(message)) = message else { return };
                    let Message::Text(text) = message else {
                        continue;
                    };
                    let frame: Value = serde_json::from_str(&text).unwrap();
                    let now = *ids.lock().unwrap();
                    if frame["type"] == "registerfunction" {
                        let id = frame["id"].as_str().unwrap().to_string();
                        if now == Ids::Refused {
                            let refusal = json!({ "type": "registrationrejected",
                                "code": "FUNCTION_NAMESPACE_CONFLICT", "namespace": "default",
                                "function_id": id, "owner_worker_id": "other" });
                            let _ = ws.send(Message::text(refusal.to_string())).await;
                        }
                        registered.lock().unwrap().push(id);
                    }
                    if frame["type"] != "invokefunction" || frame["invocation_id"].is_null() {
                        continue;
                    }
                    if now == Ids::NameTakenLate && frame["function_id"] == "configuration::get" {
                        let _ = ws.send(Message::text(refused.to_string())).await;
                        continue;
                    }
                    let mut answer = json!({ "type": "invocationresult",
                        "invocation_id": frame["invocation_id"],
                        "function_id": frame["function_id"] });
                    match frame["function_id"].as_str().unwrap() {
                        _ if now == Ids::AcceptedThenBusy
                            && !registered.lock().unwrap().is_empty() =>
                        {
                            answer["error"] = json!({ "code": "BUSY", "message": "try later" });
                        }
                        "configuration::get" => {
                            answer["result"] =
                                json!({ "value": { "host": "127.0.0.1", "port": 0 } });
                        }
                        _ => answer["result"] = json!({}),
                    }
                    let _ = ws.send(Message::text(answer.to_string())).await;
                }
            });
        }
    });
    engine
}

struct Proxy {
    child: Child,
    engine: Engine,
    dir: std::path::PathBuf,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Proxy {
    async fn start(ids: Ids) -> Self {
        let engine = engine(ids).await;
        // The engine's port is this run's own.
        let (_, port) = engine.url.rsplit_once(':').unwrap();
        let dir = std::env::temp_dir().join(format!("rbac-proxy-ids-{port}"));
        std::fs::create_dir_all(&dir).unwrap();
        let log = std::fs::File::create(dir.join("log")).unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_rbac-proxy"))
            .args(["--url", &engine.url])
            .env_remove("RBAC_PROXY_INSTANCE")
            .env_remove("III_WORKER_NAME")
            .env_remove("III_NAMESPACE")
            // Hides the SDK's own warning: the proxy must notice all the same.
            .env("RUST_LOG", "error,rbac_proxy=info")
            // The SDK writes `iii ps` markers under $HOME/.iii/run.
            .env("HOME", &dir)
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        Self { child, engine, dir }
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("log")).unwrap()
    }

    async fn logs(&self, text: &str) {
        let found = async {
            while !self.log().contains(text) {
                sleep(Duration::from_millis(50)).await;
            }
        };
        let found = timeout(Duration::from_secs(20), found).await;
        assert!(found.is_ok(), "no {text:?} in: {}", self.log());
    }

    /// The log of a proxy that stopped by itself with a failure.
    async fn stopped(&mut self) -> String {
        for _ in 0..200 {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(!status.success(), "{}", self.log());
                return self.log();
            }
            sleep(Duration::from_millis(50)).await;
        }
        panic!("still running: {}", self.log());
    }

    /// Wait until `n` registrations reached the engine, over all connections.
    async fn registrations(&self, n: usize) {
        let arrived = async {
            while self.engine.registered.lock().unwrap().len() < n {
                sleep(Duration::from_millis(50)).await;
            }
        };
        let arrived = timeout(Duration::from_secs(20), arrived).await;
        assert!(arrived.is_ok(), "not {n} registrations: {}", self.log());
    }

    async fn assert_serving(&mut self) {
        let status = self.child.try_wait().unwrap();
        assert!(status.is_none(), "stopped: {}", self.log());
        // It bound a port of its own choice, and logs which.
        let log = self.log();
        let (_, bound) = log.split_once("public listener bound").unwrap();
        let (_, port) = bound.split_once("127.0.0.1:").unwrap();
        let port: String = port.chars().take_while(char::is_ascii_digit).collect();
        let port: u16 = port.parse().unwrap();
        TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    }
}

#[tokio::test]
async fn ids_in_use_at_startup_stop_the_proxy() {
    let mut proxy = Proxy::start(Ids::Refused).await;
    let log = proxy.stopped().await;
    assert!(log.contains("already holds rbac-proxy::status"), "{log}");
    assert!(log.contains("--instance <name>"), "{log}");
    // It never competed for the other two.
    let registered = proxy.engine.registered.lock().unwrap().clone();
    assert_eq!(registered, ["rbac-proxy::status"]);
}

#[tokio::test]
async fn a_worker_name_in_use_stops_the_proxy_and_names_what_a_second_needs() {
    for ids in [Ids::NameTaken, Ids::NameTakenLate] {
        let log = Proxy::start(ids).await.stopped().await;
        for name in ["III_WORKER_NAME", "III_CONFIG_NAME", "--instance <name>"] {
            assert!(log.contains(name), "no {name}: {log}");
        }
    }
}

#[tokio::test]
async fn ids_lost_over_a_reconnect_are_logged_and_the_proxy_keeps_serving() {
    let mut proxy = Proxy::start(Ids::Accepted).await;
    proxy.registrations(3).await;

    // A break that costs nothing says nothing.
    proxy.engine.drop_connection.notify_one();
    proxy.registrations(6).await;
    sleep(Duration::from_millis(1500)).await;
    proxy.assert_serving().await;
    assert!(!proxy.log().contains("already holds"), "{}", proxy.log());

    *proxy.engine.ids.lock().unwrap() = Ids::Refused;
    proxy.engine.drop_connection.notify_one();
    proxy.logs("already holds rbac-proxy::").await;
    sleep(Duration::from_millis(1500)).await;
    proxy.assert_serving().await;
    let log = proxy.log();
    assert!(log.contains("--instance <name>"), "{log}");
}

#[tokio::test]
async fn a_worker_name_lost_over_a_reconnect_is_logged_and_the_proxy_keeps_serving() {
    let mut proxy = Proxy::start(Ids::Accepted).await;
    proxy.registrations(3).await;
    *proxy.engine.ids.lock().unwrap() = Ids::NameTaken;
    proxy.engine.drop_connection.notify_one();
    proxy.logs("already has this worker's name").await;
    proxy.assert_serving().await;
}

#[tokio::test]
async fn a_failed_call_is_not_a_refusal() {
    let mut proxy = Proxy::start(Ids::AcceptedThenBusy).await;
    proxy.registrations(3).await;
    proxy.logs("rbac-proxy ready").await;
    proxy.assert_serving().await;
}
