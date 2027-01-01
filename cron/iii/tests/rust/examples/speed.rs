//! How fast a cron worker is by itself: this program stands in for the engine, and for State, so nothing else is in the numbers.
//! `cargo run --release --example speed -- rust=../../../target/release/cron iii=../../build/cron`

use std::collections::HashMap;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use iii_sdk::protocol::{ENGINE_CAPABILITIES_HEADER, ENGINE_CAPABILITY_TCP_NODELAY};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
use tokio_tungstenite::{
    WebSocketStream, accept_hdr_async,
    tungstenite::{
        Message,
        handshake::server::{ErrorResponse, Request, Response},
    },
};

struct Engine {
    socket: WebSocketStream<TcpStream>,
    functions: Vec<String>,
    records: HashMap<(String, String), Value>,
    runs: usize,
    next: u128,
}

impl Engine {
    fn frame(&mut self, id: &str, data: &str) -> (String, String) {
        self.next += 1;
        let call =
            uuid::Uuid::from_u128(0x10000000_0000_4000_8000_000000000000 + self.next).to_string();
        (
            format!(
                r#"{{"type":"invokefunction","invocation_id":"{call}","function_id":"{id}","data":{data}}}"#
            ),
            call,
        )
    }
    /// What the engine, State and the target of the schedules answer.
    fn stands_in(&mut self, id: &str, data: &Value) -> Value {
        let text = |k: &str| data[k].as_str().unwrap_or_default().to_string();
        match id {
            "state::claim-namespace" => {
                json!({"claimed": true, "scopes": data["scopes"], "functions": []})
            }
            "cron::state::list" => self
                .records
                .iter()
                .filter(|r| r.0.0 == text("scope"))
                .map(|r| r.1.clone())
                .collect(),
            "cron::state::get" => self
                .records
                .get(&(text("scope"), text("key")))
                .cloned()
                .unwrap_or_default(),
            "cron::state::compare-and-set" => {
                let at = (text("scope"), text("key"));
                let now = self.records.get(&at).cloned().unwrap_or_default();
                let swapped = now == data["expected"];
                if swapped {
                    if data["value"].is_null() {
                        self.records.remove(&at);
                    } else {
                        self.records.insert(at, data["value"].clone());
                    }
                }
                json!({"swapped": swapped, "current": if swapped { data["value"].clone() } else { now }, "durable": true})
            }
            "work::do" => {
                self.runs += 1;
                json!({"ok": true})
            }
            "engine::functions::info" => json!({"function_id": data["function_id"]}),
            _ => json!({"workers": [], "functions": [], "observers": []}),
        }
    }
    /// The next answer, by the id of its call. What the worker asks is answered on the way.
    async fn answer(&mut self) -> (String, String) {
        loop {
            let text = match self
                .socket
                .next()
                .await
                .expect("the worker is there")
                .expect("a frame")
            {
                Message::Text(t) => t,
                _ => continue,
            };
            if text.contains(r#""type":"invocationresult""#) {
                let at = text.find(r#""invocation_id":""#).unwrap() + 17;
                return (text[at..at + 36].to_string(), text.to_string());
            }
            let frame: Value = serde_json::from_str(&text).unwrap();
            match frame["type"].as_str() {
                Some("registerfunction") => {
                    self.functions.push(frame["id"].as_str().unwrap().into())
                }
                Some("invokefunction") if !frame["invocation_id"].is_null() => {
                    let result =
                        self.stands_in(frame["function_id"].as_str().unwrap(), &frame["data"]);
                    let answer = json!({"type": "invocationresult", "invocation_id": frame["invocation_id"], "function_id": frame["function_id"], "result": result});
                    self.socket
                        .send(Message::text(answer.to_string()))
                        .await
                        .unwrap();
                }
                _ => {}
            }
        }
    }
    async fn call(&mut self, id: &str, data: &str) -> String {
        let (frame, call) = self.frame(id, data);
        self.socket.send(Message::text(frame)).await.unwrap();
        loop {
            let (of, text) = self.answer().await;
            if of == call {
                return text;
            }
        }
    }
}
/// Time on a processor so far, and memory now.
/// What the nth call of a measure asks: the function and its input.
type Ask<'a> = &'a dyn Fn(usize) -> (&'static str, String);

fn used(pid: u32) -> (Duration, u64) {
    // All of its threads.
    let ns: u64 = std::fs::read_dir(format!("/proc/{pid}/task"))
        .unwrap()
        .flatten()
        .filter_map(|t| {
            std::fs::read_to_string(t.path().join("schedstat"))
                .ok()?
                .split(' ')
                .next()?
                .parse::<u64>()
                .ok()
        })
        .sum();
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let kb = status
        .lines()
        .find(|l| l.starts_with("VmRSS"))
        .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
        .unwrap_or(0);
    (Duration::from_nanos(ns), kb)
}
/// As the engine: it says that it sends small frames at once, so that the worker does too.
#[allow(clippy::result_large_err)]
fn greet(_: &Request, mut answer: Response) -> Result<Response, ErrorResponse> {
    answer.headers_mut().insert(
        ENGINE_CAPABILITIES_HEADER,
        ENGINE_CAPABILITY_TCP_NODELAY.parse().unwrap(),
    );
    Ok(answer)
}
async fn run(name: &str, bin: &str) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let started = Instant::now();
    let mut process = Command::new(bin)
        .env("III_URL", &url)
        .env("RUST_LOG", "error")
        .kill_on_drop(true)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pid = process.id().unwrap();
    let (stream, _) = listener.accept().await.unwrap();
    stream.set_nodelay(true).unwrap();
    let mut e = Engine {
        socket: accept_hdr_async(stream, greet).await.unwrap(),
        functions: vec![],
        records: HashMap::new(),
        runs: 0,
        next: 0,
    };
    e.socket.send(Message::text(json!({"type": "workerregistered", "worker_id": "stand-in", "features": ["observe.v1", "observe.v2"]}).to_string())).await.unwrap();
    while !e.functions.iter().any(|f| f == "cron::schedules::list")
        || e.call("cron::schedules::list", "{}")
            .await
            .contains(r#""error":{"#)
    {
        let _ = tokio::time::timeout(Duration::from_millis(20), e.answer()).await;
    }
    let ready = started.elapsed();
    println!(
        "{name}: {:.1} ms to its first answer, {:.1} MB, program {:.1} MB",
        ready.as_secs_f64() * 1e3,
        used(pid).1 as f64 / 1e3,
        std::fs::metadata(bin).unwrap().len() as f64 / 1e6
    );

    while !e
        .call("cron::schedules::list", "{}")
        .await
        .contains(r#""store":"ready""#)
    {
        tokio::time::sleep(Duration::from_millis(5)).await
    }

    let preview = |i: usize| {
        (
            "cron::schedules::preview",
            format!(
                r#"{{"expression":"0 {} 9 * * Mon-Fri","timezone":"America/Chicago","count":10}}"#,
                i % 60
            ),
        )
    };
    // Once a day each, a year of them to come.
    let create = |i: usize| {
        (
            "cron::schedules::create",
            format!(
                r#"{{"name":"job {i}","expression":"0 {} {} * * *","timezone":"Europe/Berlin","target":{{"function_id":"work::do","input":{{"n":{i}}}}}}}"#,
                i % 60,
                i / 60 % 24
            ),
        )
    };
    let list = |_: usize| {
        (
            "cron::schedules::list",
            r#"{"viewer_timezone":"America/Chicago"}"#.to_string(),
        )
    };
    let week = |i: usize| {
        let from = 1_900_000_000_000u64 + i as u64 * 86_400_000;
        (
            "cron::schedules::fires",
            format!(r#"{{"from":{from},"to":{}}}"#, from + 7 * 86_400_000),
        )
    };
    let works: [(&str, usize, Ask); 5] = [
        ("preview, no schedules", 20_000, &preview),
        ("create", 400, &create),
        ("preview, 500 schedules", 200, &preview),
        ("list, 500 schedules", 200, &list),
        ("fires, 500 in a week", 200, &week),
    ];
    for (what, n, make) in works {
        // One after the other, and then 64 on their way.
        let mut each = vec![];
        for i in 0..n.min(400) / 4 {
            let (id, data) = make(i);
            let t = Instant::now();
            let a = e.call(id, &data).await;
            each.push(t.elapsed());
            assert!(!a.contains(r#""error":{"#), "{a}");
        }
        each.sort();
        let (cpu, t) = (used(pid).0, Instant::now());
        let (mut sent, mut back) = (0, 0);
        let mut open: HashMap<String, ()> = HashMap::new();
        while back < n {
            while sent < n && open.len() < 64 {
                let (id, data) = make(sent);
                let (f, call) = e.frame(id, &data);
                open.insert(call, ());
                e.socket.feed(Message::text(f)).await.unwrap();
                sent += 1
            }
            e.socket.flush().await.unwrap();
            while !open.is_empty() && (open.len() > 32 || sent == n) {
                let (of, _) = e.answer().await;
                if open.remove(&of).is_some() {
                    back += 1
                }
            }
        }
        let wall = t.elapsed();
        println!(
            "{name}: {what:24} {:>8.0} a second, {:>6.2} us of processor each, alone {:>4} us (p99 {} us), {:.1} MB",
            n as f64 / wall.as_secs_f64(),
            (used(pid).0 - cpu).as_secs_f64() * 1e6 / n as f64,
            each[each.len() / 2].as_micros(),
            each[each.len() * 99 / 100].as_micros(),
            used(pid).1 as f64 / 1e3
        );
    }
    // 100 of them once a second, each claimed, run and written down.
    let all: Vec<String> = e
        .records
        .keys()
        .filter(|k| k.0 == "cron_schedules" && k.1 != "store")
        .map(|k| k.1.clone())
        .take(100)
        .collect();
    for id in &all {
        let a = e
            .call(
                "cron::schedules::update",
                &json!({"id": id, "expression": "* * * * * *"}).to_string(),
            )
            .await;
        assert!(!a.contains(r#""error":{"#), "{a}");
    }
    let (cpu, t, before) = (used(pid).0, Instant::now(), e.runs);
    while t.elapsed() < Duration::from_secs(5) {
        let _ = tokio::time::timeout(Duration::from_millis(100), e.answer()).await;
    }
    let ran = e.runs - before;
    println!(
        "{name}: {:24} {:>8} in 5 s,   {:>6.2} us of processor each",
        "runs, 100 each second",
        ran,
        (used(pid).0 - cpu).as_secs_f64() * 1e6 / ran as f64
    );
    println!("{name}: {:.1} MB at the end", used(pid).1 as f64 / 1e3);
    process.kill().await.unwrap();
}
#[tokio::main]
async fn main() {
    for a in std::env::args().skip(1) {
        let (name, bin) = a.split_once('=').expect("name=program");
        run(name, bin).await
    }
}
