//! A loopback engine for the real `computer` binary, and a desktop for it to
//! drive: neither an engine nor a screen of this machine is touched.

#![allow(dead_code)]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

/// Where the sandbox types from.
pub const FOLDER: &str = "/tmp/.iii-computer.AbCdEf0123";

/// Every frame the worker sent: the path of its connection, and its bytes.
pub type Wire = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

pub struct Engine {
    pub port: u16,
    pub wire: Wire,
    /// Frames for the worker's bus connection.
    pub to_worker: mpsc::UnboundedSender<Value>,
    answers: Arc<Mutex<std::collections::HashMap<String, Value>>>,
    pub registered: Arc<Mutex<Vec<String>>>,
    calls: Mutex<u64>,
    /// The sandbox types nothing.
    pub cannot_type: AtomicBool,
    /// What the worker wrote down before it started again.
    pub records: Mutex<Value>,
    /// Who observes `.0` since before then: told as soon as it is registered,
    /// as the engine does.
    pub observers: Mutex<Vec<(String, Value)>>,
}

/// The worker, ended with the test however that ends.
pub struct Worker(pub Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// What the workers `computer` depends on would answer.
fn reply(function_id: &str, data: &Value, port: u16, cannot_type: bool) -> Value {
    match function_id {
        "engine::channels::create" => {
            let end = |direction: &str| json!({ "channel_id": format!("chan-{port}"), "access_key": "k", "direction": direction });
            json!({ "writer": end("write"), "reader": end("read") })
        }
        "sandbox::create" => json!({ "sandbox_id": "7d3f1f0e-0000-4000-8000-000000000001" }),
        "sandbox::exec" => {
            let runs = data.to_string();
            let failed = cannot_type && runs.contains("xdotool");
            json!({
                "stdout": if runs.contains("mktemp") { format!("{FOLDER}\n") } else { String::new() },
                "exit_code": i32::from(failed),
                "success": !failed,
            })
        }
        "sandbox::fs::write" => json!({ "bytes_written": 1, "path": data["path"] }),
        _ => json!({}),
    }
}

impl Engine {
    pub async fn start() -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (to_worker, from_test) = mpsc::unbounded_channel();
        let engine = Arc::new(Self {
            port: listener.local_addr().unwrap().port(),
            wire: Wire::default(),
            to_worker,
            answers: Arc::default(),
            registered: Arc::default(),
            calls: Mutex::new(0),
            cannot_type: AtomicBool::new(false),
            records: Mutex::new(json!([])),
            observers: Mutex::default(),
        });
        let from_test = Arc::new(tokio::sync::Mutex::new(from_test));
        let accepting = engine.clone();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                tokio::spawn(accepting.clone().serve(tcp, from_test.clone()));
            }
        });
        engine
    }

    async fn serve(
        self: Arc<Self>,
        tcp: TcpStream,
        from_test: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<Value>>>,
    ) {
        let mut path = String::new();
        #[allow(clippy::result_large_err)]
        let seen = |request: &Request, response: Response| {
            path = request.uri().path().to_string();
            Ok(response)
        };
        let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, seen).await else {
            return;
        };
        let bus = path == "/" || path.is_empty();
        if bus {
            let hello = json!({
                "type": "workerregistered",
                "worker_id": "computer-test",
                "features": ["observe.v1", "observe.v2"],
            });
            ws.send(WsMessage::Text(hello.to_string().into()))
                .await
                .unwrap();
        }
        let mut from_test = if bus {
            Some(from_test.lock().await)
        } else {
            None
        };
        loop {
            let inbound = tokio::select! {
                outbound = async { from_test.as_mut().unwrap().recv().await }, if bus => {
                    let Some(outbound) = outbound else { return };
                    let _ = ws.send(WsMessage::Text(outbound.to_string().into())).await;
                    continue;
                }
                inbound = ws.next() => inbound,
            };
            let Some(Ok(message)) = inbound else { return };
            let bytes = match &message {
                WsMessage::Text(text) => text.as_bytes().to_vec(),
                WsMessage::Binary(bytes) => bytes.to_vec(),
                _ => continue,
            };
            self.wire
                .lock()
                .unwrap()
                .push((path.clone(), bytes.clone()));
            let Ok(frame) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            if !bus {
                continue;
            }
            match frame["type"].as_str() {
                Some("registerfunction") => {
                    let id = frame["id"].as_str().unwrap().to_string();
                    let known: Vec<Value> = {
                        let observers = self.observers.lock().unwrap();
                        let here = observers.iter().filter(|(of, _)| *of == id);
                        here.map(|(_, added)| added.clone()).collect()
                    };
                    for added in known {
                        let _ = ws.send(WsMessage::Text(added.to_string().into())).await;
                    }
                    self.registered.lock().unwrap().push(id);
                }
                Some("observerack") => {
                    let id = frame["id"].as_str().unwrap().to_string();
                    self.answers.lock().unwrap().insert(id, frame);
                }
                Some("invocationresult") => {
                    let id = frame["invocation_id"].as_str().unwrap().to_string();
                    self.answers.lock().unwrap().insert(id, frame);
                }
                Some("invokefunction") if frame["invocation_id"].is_string() => {
                    let function_id = frame["function_id"].as_str().unwrap();
                    let cannot_type = self.cannot_type.load(Ordering::SeqCst);
                    let result = match function_id {
                        "state::list" => self.records.lock().unwrap().clone(),
                        _ => reply(function_id, &frame["data"], self.port, cannot_type),
                    };
                    let answer = json!({
                        "type": "invocationresult",
                        "invocation_id": frame["invocation_id"],
                        "function_id": function_id,
                        "result": result,
                    });
                    let _ = ws.send(WsMessage::Text(answer.to_string().into())).await;
                }
                _ => {}
            }
        }
    }

    pub async fn registered(&self, function_id: &str) {
        for _ in 0..600 {
            if self
                .registered
                .lock()
                .unwrap()
                .iter()
                .any(|f| f == function_id)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{function_id} never registered");
    }

    /// The real worker on this engine: its log in `log`, what it keeps under
    /// `project`.
    pub async fn worker(&self, log: &Path, project: &Path) -> Worker {
        let out = std::fs::File::create(log).unwrap();
        std::fs::create_dir_all(project).unwrap();
        let worker = Command::new(env!("CARGO_BIN_EXE_computer"))
            .env("III_URL", format!("ws://127.0.0.1:{}", self.port))
            // Asked to keep payloads and to log more: neither may bring them back.
            .env("III_DISABLE_TRACE_PAYLOADS", "0")
            .env("RUST_LOG", "debug")
            .env("HOME", env!("CARGO_TARGET_TMPDIR"))
            .env("III_COMPOSE_DIR", project)
            .stdout(Stdio::from(out.try_clone().unwrap()))
            .stderr(Stdio::from(out))
            .spawn()
            .expect("spawn computer");
        let worker = Worker(worker);
        self.registered("computer::journal::keep").await;
        worker
    }

    /// Calls the worker as anybody on the bus does; the whole answer.
    pub async fn call(&self, function_id: &str, data: Value) -> Value {
        self.call_as(json!({}), function_id, data).await
    }

    /// The same with `more` on the call: its `baggage`, its `metadata`.
    pub async fn call_as(&self, more: Value, function_id: &str, data: Value) -> Value {
        let id = format!("00000000-0000-4000-8000-{:012}", self.count());
        let mut call = json!({
            "type": "invokefunction",
            "invocation_id": id,
            "function_id": function_id,
            "data": data,
        });
        call.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        self.to_worker.send(call).unwrap();
        self.answer(&id, function_id).await
    }

    /// Observes one of the worker's functions as `target`; its acknowledgement.
    pub async fn observe(&self, function_id: &str, args: Value, target: &str) -> Value {
        let (id, added) = self.added(function_id, args, target);
        self.to_worker.send(added).unwrap();
        self.answer(&id, function_id).await
    }

    /// The same by somebody who observed it before the worker started; its id.
    pub fn observed(&self, function_id: &str, args: Value, target: &str) -> String {
        let (id, added) = self.added(function_id, args, target);
        let of = function_id.to_string();
        self.observers.lock().unwrap().push((of, added));
        id
    }

    fn added(&self, function_id: &str, args: Value, target: &str) -> (String, Value) {
        let count = self.count();
        let id = format!("observer-{count}");
        let added = json!({
            "type": "observeradded",
            "function_id": function_id,
            "revision": count,
            "observer": { "id": id, "args": args, "filters": {}, "target": target },
        });
        (id, added)
    }

    fn count(&self) -> u64 {
        let mut calls = self.calls.lock().unwrap();
        *calls += 1;
        *calls
    }

    /// What came back for `id`.
    pub async fn answer(&self, id: &str, whose: &str) -> Value {
        for _ in 0..600 {
            if let Some(answer) = self.answers.lock().unwrap().remove(id) {
                return answer;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{whose} never answered");
    }
}

/// A desktop behind the guest-executor wire. It refuses a text that starts
/// with `refuse`, repeating it; what it was asked goes to the returned list.
pub async fn desktop() -> (u16, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = asked.clone();
    let screen = {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(64, 40, image::Rgb([30, 60, 90]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        base64::engine::general_purpose::STANDARD.encode(png.into_inner())
    };
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (log, screen) = (log.clone(), screen.clone());
            tokio::spawn(async move {
                let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
                while let Some(Ok(message)) = ws.next().await {
                    let WsMessage::Text(text) = message else {
                        continue;
                    };
                    let request: Value = serde_json::from_str(&text).unwrap();
                    let text = request["params"]["text"].as_str().unwrap_or_default();
                    let answer = if request["command"] == "get_screen_size" {
                        json!({ "success": true, "size": { "width": 640, "height": 400 } })
                    } else if request["command"] == "screenshot" {
                        json!({ "success": true, "image_data": screen })
                    } else if text.starts_with("refuse") {
                        json!({ "success": false, "error": format!("cannot type {text:?}") })
                    } else {
                        json!({ "success": true })
                    };
                    log.lock().unwrap().push(request);
                    let _ = ws.send(WsMessage::Text(answer.to_string().into())).await;
                }
            });
        }
    });
    (port, asked)
}
