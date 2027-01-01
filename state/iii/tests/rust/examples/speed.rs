//! How fast a state worker is by itself: this program stands in for the engine, so nothing else is in the numbers.
//! `cargo run --release --example speed -- rust=../../../target/release/state iii=../../build/state`

use std::collections::HashMap;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use iii_sdk::protocol::{ENGINE_CAPABILITIES_HEADER, ENGINE_CAPABILITY_TCP_NODELAY};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
use tokio_tungstenite::{WebSocketStream, accept_hdr_async, tungstenite::{Message, handshake::server::{ErrorResponse, Request, Response}}};

struct Engine { socket: WebSocketStream<TcpStream>, functions: Vec<String>, config: Value, next: u128 }

impl Engine {
    fn frame(&mut self, id: &str, data: &str) -> (String, String) {
        self.next += 1;
        let call = uuid::Uuid::from_u128(0x10000000_0000_4000_8000_000000000000 + self.next).to_string();
        (format!(r#"{{"type":"invokefunction","invocation_id":"{call}","function_id":"{id}","data":{data}}}"#), call)
    }
    /// The next answer, by the id of its call. What the worker asks the engine is answered on the way.
    async fn answer(&mut self) -> (String, String) {
        loop {
            let text = match self.socket.next().await.expect("the worker is there").expect("a frame") { Message::Text(t) => t, _ => continue };
            if text.contains(r#""type":"invocationresult""#) {
                let at = text.find(r#""invocation_id":""#).unwrap() + 17;
                return (text[at..at + 36].to_string(), text.to_string());
            }
            let frame: Value = serde_json::from_str(&text).unwrap();
            match frame["type"].as_str() {
                Some("registerfunction") => self.functions.push(frame["id"].as_str().unwrap().into()),
                Some("invokefunction") if !frame["invocation_id"].is_null() => {
                    let result = match frame["function_id"].as_str().unwrap() { "configuration::get" => json!({"id": "state", "value": self.config}), _ => json!({"workers": [], "functions": [], "observers": []}) };
                    let answer = json!({"type": "invocationresult", "invocation_id": frame["invocation_id"], "function_id": frame["function_id"], "result": result});
                    self.socket.send(Message::text(answer.to_string())).await.unwrap();
                }
                _ => {}
            }
        }
    }
    async fn call(&mut self, id: &str, data: &str) -> String {
        let (frame, call) = self.frame(id, data);
        self.socket.send(Message::text(frame)).await.unwrap();
        loop { let (of, text) = self.answer().await; if of == call { return text } }
    }
}
/// Time on a processor so far, and memory now.
fn used(pid: u32) -> (Duration, u64) {
    // All of its threads.
    let ns: u64 = std::fs::read_dir(format!("/proc/{pid}/task")).unwrap().flatten().filter_map(|t| std::fs::read_to_string(t.path().join("schedstat")).ok()?.split(' ').next()?.parse::<u64>().ok()).sum();
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let kb = status.lines().find(|l| l.starts_with("VmRSS")).and_then(|l| l.split_whitespace().nth(1)?.parse().ok()).unwrap_or(0);
    (Duration::from_nanos(ns), kb)
}
/// As the engine: it says that it sends small frames at once, so that the worker does too.
#[allow(clippy::result_large_err)]
fn greet(_: &Request, mut answer: Response) -> Result<Response, ErrorResponse> {
    answer.headers_mut().insert(ENGINE_CAPABILITIES_HEADER, ENGINE_CAPABILITY_TCP_NODELAY.parse().unwrap());
    Ok(answer)
}
async fn run(name: &str, bin: &str) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let config = json!({"adapter": {"name": "kv", "config": {"store_method": "in_memory"}}, "events_enabled": true});
    let started = Instant::now();
    let mut process = Command::new(bin).env("III_URL", &url).env("RUST_LOG", "error").kill_on_drop(true).stdout(std::process::Stdio::null()).spawn().unwrap();
    let pid = process.id().unwrap();
    let (stream, _) = listener.accept().await.unwrap();
    stream.set_nodelay(true).unwrap();
    let mut e = Engine { socket: accept_hdr_async(stream, greet).await.unwrap(), functions: vec![], config, next: 0 };
    e.socket.send(Message::text(json!({"type": "workerregistered", "worker_id": "stand-in", "features": ["observe.v1", "observe.v2"]}).to_string())).await.unwrap();
    while !e.functions.iter().any(|f| f == "state::set") { tokio::time::timeout(Duration::from_secs(10), async { let (f, _) = e.frame("state::scopes", "{}"); e.socket.send(Message::text(f)).await.unwrap(); e.answer().await }).await.expect("it registers"); }
    let ready = started.elapsed();
    println!("{name}: {:.1} ms to its first answer, {:.1} MB, program {:.1} MB", ready.as_secs_f64() * 1e3, used(pid).1 as f64 / 1e3, std::fs::metadata(bin).unwrap().len() as f64 / 1e6);

    let value = r#"{"name":"Ada Lovelace","tags":["a","b","c"],"count":12345,"nested":{"ok":true,"price":9.5}}"#;
    let keys = 10_000;
    let set = |i: usize| ("state::set", format!(r#"{{"scope":"users","key":"k{}","value":{value}}}"#, i % keys));
    let get = |i: usize| ("state::get", format!(r#"{{"scope":"users","key":"k{}"}}"#, i * 7919 % keys));
    let update = |i: usize| ("state::update", format!(r#"{{"scope":"counts","key":"k{}","ops":[{{"type":"increment","path":"n","by":1}}]}}"#, i % 100));
    let swap = |i: usize| ("state::compare-and-set", format!(r#"{{"scope":"swaps","key":"k{i}","value":{value}}}"#));
    let page = |_: usize| ("state::entries", r#"{"scope":"users","limit":100}"#.to_string());
    let works: [(&str, usize, &dyn Fn(usize) -> (&'static str, String)); 5] = [("set", 100_000, &set), ("get", 200_000, &get), ("update", 100_000, &update), ("compare-and-set", 50_000, &swap), ("entries, 100 of 10,000", 2_000, &page)];
    for (what, n, make) in works {
        // One after the other, and then 64 on their way.
        let mut each = vec![];
        for i in 0..n.min(800) / 4 { let (id, data) = make(i); let t = Instant::now(); let a = e.call(id, &data).await; each.push(t.elapsed()); assert!(!a.contains(r#""error":{"#), "{a}"); }
        each.sort();
        let (cpu, t) = (used(pid).0, Instant::now());
        let (mut sent, mut back) = (0, 0);
        let mut open: HashMap<String, ()> = HashMap::new();
        while back < n {
            while sent < n && open.len() < 64 { let (id, data) = make(sent); let (f, call) = e.frame(id, &data); open.insert(call, ()); e.socket.feed(Message::text(f)).await.unwrap(); sent += 1 }
            e.socket.flush().await.unwrap();
            while !open.is_empty() && (open.len() > 32 || sent == n) { let (of, _) = e.answer().await; if open.remove(&of).is_some() { back += 1 } }
        }
        let wall = t.elapsed();
        println!("{name}: {what:24} {:>8.0} a second, {:>6.2} us of processor each, alone {:>4} us (p99 {} us)", n as f64 / wall.as_secs_f64(), (used(pid).0 - cpu).as_secs_f64() * 1e6 / n as f64, each[each.len() / 2].as_micros(), each[each.len() * 99 / 100].as_micros());
    }
    println!("{name}: {:.1} MB at the end", used(pid).1 as f64 / 1e3);
    process.kill().await.unwrap();
}
#[tokio::main]
async fn main() {
    for a in std::env::args().skip(1) { let (name, bin) = a.split_once('=').expect("name=program"); run(name, bin).await }
}
