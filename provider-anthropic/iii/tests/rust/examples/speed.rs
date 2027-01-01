//! How fast a provider worker is by itself: this program stands in for the engine, the router, whoever reads the answer, and
//! Anthropic, so nothing else is in the numbers. `cpu` is what the worker itself used.
//! `ONLY`: the loads with this in their name.
//! `cargo run --release --example speed -- rust=../../../target/release/provider-anthropic iii=../../build/provider-anthropic`

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::{
    accept_hdr_async,
    tungstenite::{
        Message,
        handshake::server::{ErrorResponse, Request, Response},
    },
};

/// What Anthropic says to everyone: `deltas` pieces of text, in writes of `each` of them.
fn answer(deltas: usize, each: usize) -> Vec<Vec<u8>> {
    let event = |v: Value| format!("event: {}\ndata: {v}\n\n", v["type"].as_str().unwrap());
    let mut out = vec![
        event(
            json!({"type": "message_start", "message": {"id": "msg_1", "usage": {"input_tokens": 3}}}),
        ) + &event(
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        ),
    ];
    let one = event(
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "a few words"}}),
    );
    let mut left = deltas;
    while left > 0 {
        let n = left.min(each);
        out.push(one.repeat(n));
        left -= n;
    }
    out.push(
        event(json!({"type": "content_block_stop", "index": 0}))
            + &event(json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 2}}))
            + &event(json!({"type": "message_stop"})),
    );
    let head =
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n";
    let mut pieces: Vec<Vec<u8>> = out
        .iter()
        .map(|p| format!("{:x}\r\n{p}\r\n", p.len()).into_bytes())
        .collect();
    pieces.insert(0, head.into());
    pieces.last_mut().unwrap().extend(b"0\r\n\r\n");
    pieces
}
async fn anthropic(listener: TcpListener, says: Arc<Mutex<Arc<Vec<Vec<u8>>>>>) {
    while let Ok((mut sock, _)) = listener.accept().await {
        let _ = sock.set_nodelay(true);
        let says = says.clone();
        tokio::spawn(async move {
            let (mut rest, mut chunk) = (vec![], vec![0u8; 1 << 16]);
            loop {
                let end = loop {
                    if let Some(end) = rest.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&rest[..end]).to_ascii_lowercase();
                        let n: usize = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .map_or(0, |n| n.trim().parse().unwrap());
                        if rest.len() >= end + 4 + n {
                            break end + 4 + n;
                        }
                    }
                    match sock.read(&mut chunk).await {
                        Ok(n) if n > 0 => rest.extend_from_slice(&chunk[..n]),
                        _ => return,
                    }
                };
                let models = rest.starts_with(b"GET");
                rest.drain(..end);
                if models {
                    let _ = sock
                        .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 11\r\n\r\n{\"data\":[]}")
                        .await;
                    continue;
                }
                let all = says.lock().unwrap().clone();
                for p in all.iter() {
                    if sock.write_all(p).await.is_err() {
                        return;
                    }
                }
            }
        });
    }
}

/// What came on one channel: how many frames, and whether the last one was `done`.
type Read = (usize, bool, Instant);
struct Engine {
    to: mpsc::UnboundedSender<Message>,
    waits: Arc<Mutex<HashMap<String, oneshot::Sender<Read>>>>,
    functions: Arc<Mutex<Vec<String>>>,
    process: std::process::Child,
    started: Duration,
    next: u128,
}
impl Engine {
    async fn new(program: &str, api_url: &str) -> Engine {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let began = Instant::now();
        let process = std::process::Command::new(program)
            .env("III_URL", &url)
            .env("III_TELEMETRY_ENABLED", "false")
            .env("RUST_LOG", "off")
            .env_remove("HTTPS_PROXY")
            .env_remove("HTTP_PROXY")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect(program);
        let (to, mut from) = mpsc::unbounded_channel::<Message>();
        let waits: Arc<Mutex<HashMap<String, oneshot::Sender<Read>>>> = Default::default();
        let functions: Arc<Mutex<Vec<String>>> = Default::default();
        let (socket, _) = listener.accept().await.unwrap();
        let worker = upgrade(socket).await.0;
        let (mut out, mut inp) = worker.split();
        tokio::spawn(async move {
            while let Some(m) = from.recv().await {
                if out.send(m).await.is_err() {
                    return;
                }
            }
        });
        let (t, f, api) = (to.clone(), functions.clone(), api_url.to_string());
        let _ = to.send(Message::text(json!({"type": "workerregistered", "worker_id": "11111111-1111-4111-8111-111111111111"}).to_string()));
        tokio::spawn(async move {
            while let Some(Ok(m)) = inp.next().await {
                let Message::Text(text) = m else { continue };
                let frame: Value = serde_json::from_str(&text).unwrap();
                match frame["type"].as_str() {
                    Some("registerfunction") => {
                        f.lock().unwrap().push(frame["id"].as_str().unwrap().into())
                    }
                    Some("invokefunction") if !frame["invocation_id"].is_null() => {
                        let result = match frame["function_id"].as_str().unwrap() {
                            "router::provider::resolve" => {
                                json!({"configured": true, "source": "config", "credential": {"type": "api_key", "key": "sk-1"}, "api_url": api})
                            }
                            "router::models::get" => json!({"model": null}),
                            "state::get" => json!("token"),
                            "router::provider::register" => {
                                json!({"ok": true, "registration_token": "token"})
                            }
                            _ => json!({"workers": [], "functions": [], "observers": []}),
                        };
                        let _ = t.send(Message::text(json!({"type": "invocationresult", "invocation_id": frame["invocation_id"], "function_id": frame["function_id"], "result": result}).to_string()));
                    }
                    _ => {}
                }
            }
        });
        let w = waits.clone();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let w = w.clone();
                tokio::spawn(async move {
                    let (mut channel, path) = upgrade(socket).await;
                    let id = path
                        .split("/channels/")
                        .nth(1)
                        .unwrap_or("")
                        .split('?')
                        .next()
                        .unwrap()
                        .to_string();
                    let (mut n, mut done) = (0, false);
                    let (mut last, mut end) = (String::new(), None);
                    while let Some(m) = channel.next().await {
                        let m = match m {
                            Ok(m) => m,
                            Err(e) => {
                                end = Some(e.to_string());
                                break;
                            }
                        };
                        if let Message::Text(t) = m {
                            n += 1;
                            last = t.chars().take(60).collect();
                            done = t.starts_with("{\"type\":\"done\"")
                                || t.contains("\"type\":\"done\"");
                            if done {
                                break;
                            }
                            if t.contains("\"type\":\"error\"") {
                                println!("{t}");
                            }
                        }
                    }
                    if !done {
                        println!(
                            "  {n} frames and no last one: the line ended with {end:?} after {last}"
                        );
                    }
                    if let Some(w) = w.lock().unwrap().remove(&id) {
                        let _ = w.send((n, done, Instant::now()));
                    }
                    while let Some(Ok(_)) = channel.next().await {}
                });
            }
        });
        let started = loop {
            if functions.lock().unwrap().len() >= 5 {
                break began.elapsed();
            }
            tokio::time::sleep(Duration::from_micros(100)).await;
        };
        tokio::time::sleep(Duration::from_millis(500)).await;
        Engine {
            to,
            waits,
            functions,
            process,
            started,
            next: 0,
        }
    }
    /// One call; what it gives is there when the last frame is.
    fn stream(&mut self, body: &Value) -> oneshot::Receiver<Read> {
        self.next += 1;
        let id =
            uuid::Uuid::from_u128(0x10000000_0000_4000_8000_000000000000 + self.next).to_string();
        let (tx, rx) = oneshot::channel();
        self.waits.lock().unwrap().insert(id.clone(), tx);
        let mut data = body.clone();
        data["writer_ref"] = json!({"channel_id": id, "access_key": "key", "direction": "write"});
        let _ = self.to.send(Message::text(json!({"type": "invokefunction", "invocation_id": id, "function_id": "provider::anthropic::stream", "data": data}).to_string()));
        rx
    }
    /// Seconds of the processor, and megabytes of memory now.
    fn used(&self) -> (f64, f64) {
        let pid = self.process.id();
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let f: Vec<&str> = stat
            .rsplit_once(')')
            .unwrap()
            .1
            .split_whitespace()
            .collect();
        let ticks: f64 = f[11].parse::<f64>().unwrap() + f[12].parse::<f64>().unwrap();
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
        let kb: f64 = status
            .lines()
            .find(|l| l.starts_with("VmRSS"))
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        (ticks / 100.0, kb / 1024.0)
    }
}
async fn upgrade(socket: TcpStream) -> (tokio_tungstenite::WebSocketStream<TcpStream>, String) {
    let _ = socket.set_nodelay(true);
    let mut path = String::new();
    #[allow(clippy::result_large_err)]
    let note = |r: &Request, answer: Response| -> Result<Response, ErrorResponse> {
        path = r.uri().to_string();
        Ok(answer)
    };
    let s = accept_hdr_async(socket, note).await.unwrap();
    (s, path)
}

fn question(messages: usize, tools: usize) -> Value {
    let text = "some words that somebody wrote, and some more of them. ".repeat(40);
    let all: Vec<Value> = (0..messages)
        .map(|i| match i % 3 {
            0 => json!({"role": "user", "content": [{"type": "text", "text": text}], "timestamp": i}),
            1 => json!({"role": "assistant", "content": [{"type": "text", "text": text}, {"type": "function_call", "id": format!("c{i}"), "function_id": "shell::run", "arguments": {"command": "ls", "text": text}}], "stop_reason": "function_call", "model": "claude-opus-5", "provider": "anthropic", "timestamp": i}),
            _ => json!({"role": "function_result", "function_call_id": format!("c{}", i - 1), "function_id": "shell::run", "content": [{"type": "text", "text": text}], "details": null, "is_error": false, "timestamp": i}),
        })
        .collect();
    let tools: Vec<Value> = (0..tools)
        .map(|i| json!({"name": format!("w::f{i}"), "description": text, "parameters": {"type": "object", "properties": {"a": {"type": "string", "description": "one"}, "b": {"type": "integer"}}, "required": ["a"]}}))
        .collect();
    json!({"model": "claude-opus-5", "messages": all, "tools": tools, "system_prompt": text, "model_meta": {"id": "claude-opus-5", "provider": "anthropic", "context_window": 200000, "max_output_tokens": 64000}})
}

#[tokio::main]
async fn main() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/messages", listener.local_addr().unwrap());
    let says = Arc::new(Mutex::new(Arc::new(answer(1, 1))));
    tokio::spawn(anthropic(listener, says.clone()));
    for arg in std::env::args().skip(1) {
        let (name, program) = arg.split_once('=').expect("name=program");
        let mut e = Engine::new(program, &url).await;
        println!(
            "{name}: {} functions after {:.1} ms, {:.1} MB",
            e.functions.lock().unwrap().len(),
            e.started.as_secs_f64() * 1e3,
            e.used().1
        );

        let many_times: usize = std::env::var("TIMES")
            .ok()
            .and_then(|t| t.parse().ok())
            .unwrap_or(1);
        let only = std::env::var("ONLY").unwrap_or_default();
        // One after the other.
        for (what, q, n) in [
            ("a short answer", question(1, 0), 2000),
            (
                "a long conversation (300 messages, 60 functions)",
                question(300, 60),
                100,
            ),
        ] {
            if !what.contains(&only) {
                continue;
            }
            *says.lock().unwrap() = Arc::new(answer(5, 5));
            let mut lost = 0;
            for _ in 0..20 {
                lost += usize::from(!e.stream(&q).await.unwrap().1);
            }
            let (cpu, _) = e.used();
            let mut times = vec![];
            for _ in 0..n {
                let began = Instant::now();
                let (_, done, at) = e.stream(&q).await.unwrap();
                if done {
                    times.push(at - began);
                } else {
                    lost += 1;
                }
            }
            if lost > 0 {
                println!("{name}: {what}: {lost} of {} answers never came", n + 20);
            }
            times.sort();
            let n = times.len();
            let us = |t: Duration| t.as_secs_f64() * 1e6;
            println!(
                "{name}: {what}: median {:.0} us, 99% {:.0} us, cpu {:.0} us each",
                us(times[n / 2]),
                us(times[n * 99 / 100]),
                (e.used().0 - cpu) * 1e6 / n as f64
            );
        }
        // Many at the same time, each delta in a write of its own.
        for (what, many, deltas, each) in [
            ("200 answers at once of 1,000 pieces", 200, 1000, 1),
            ("one answer of 300,000 pieces", 1, 300_000 * many_times, 20),
            ("2,000 answers at once of 20 pieces", 2000, 20, 1),
        ] {
            if !what.contains(&only) {
                continue;
            }
            *says.lock().unwrap() = Arc::new(answer(deltas, each));
            let q = question(1, 0);
            let ((cpu, _), began) = (e.used(), Instant::now());
            let all: Vec<_> = (0..many).map(|_| e.stream(&q)).collect();
            let (mut frames, mut lost) = (0, 0);
            let mut most: f64 = 0.0;
            for r in all {
                tokio::pin!(r);
                let (n, done, _) = loop {
                    tokio::select! {
                        got = &mut r => break got.unwrap(),
                        _ = tokio::time::sleep(Duration::from_millis(20)) => most = most.max(e.used().1),
                    }
                };
                lost += usize::from(!done || n < deltas);
                frames += n;
            }
            let took = began.elapsed().as_secs_f64();
            println!(
                "{name}: {what}: {:.0} ms, {:.0} frames a second, cpu {:.2} us a frame, {:.0} MB at most, {:.0} MB after{}",
                took * 1e3,
                frames as f64 / took,
                (e.used().0 - cpu) * 1e6 / frames as f64,
                most.max(e.used().1),
                e.used().1,
                if lost > 0 {
                    format!(", {lost} without their end")
                } else {
                    String::new()
                }
            );
        }
        let _ = e.process.kill();
        let _ = e.process.wait();
    }
}
