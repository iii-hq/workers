//! What streaming costs: `streaming rust <folder of the Rust programs>` or `streaming iii`. One engine, the Rust router, the
//! DeepSeek provider of one kind, and a service here that answers as DeepSeek does.
//!
//! - `frame`: from when the service writes a token to when the reader has its frame, with one token each millisecond
//! - `burst`: an answer of 20,000 tokens that are all there at once
//! - `short`: a whole answer of one token, after another
//! - `many`: 32 answers of 500 tokens at a time

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use futures::StreamExt;
use iii_sdk::{CallRequest, IIIClient, protocol::ChannelItem, register_worker};
use llm_router::register::register_router;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[path = "../../../../../llm-router/tests/support/engine_fixture.rs"]
mod engine_fixture;
use engine_fixture::*;

async fn call(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
) -> Result<Value, iii_sdk::errors::Error> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(60_000),
    })
    .await
}

/// The prompt says how the answer is: `<tokens> <microseconds between two>`.
async fn service(start: Instant) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/chat/completions", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            sock.set_nodelay(true).unwrap();
            tokio::spawn(async move {
                let mut all = Vec::new();
                loop {
                    let head = loop {
                        if let Some(at) = all.windows(4).position(|w| w == b"\r\n\r\n") {
                            break at + 4;
                        }
                        let mut buf = [0; 16384];
                        let n = sock.read(&mut buf).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        all.extend_from_slice(&buf[..n]);
                    };
                    let text = String::from_utf8_lossy(&all[..head]).to_lowercase();
                    let size = text
                        .split("content-length: ")
                        .nth(1)
                        .and_then(|r| r.split("\r\n").next()?.parse::<usize>().ok())
                        .unwrap_or(0);
                    while all.len() < head + size {
                        let mut buf = [0; 16384];
                        let n = sock.read(&mut buf).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        all.extend_from_slice(&buf[..n]);
                    }
                    let body = all[head..head + size].to_vec();
                    all.drain(..head + size);
                    if text.starts_with("get") {
                        let list = json!({"data": [{"id": "deepseek-flash"}]}).to_string();
                        sock.write_all(
                            format!(
                                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{list}",
                                list.len()
                            )
                            .as_bytes(),
                        )
                        .await
                        .unwrap();
                        continue;
                    }
                    let body: Value = serde_json::from_slice(&body).unwrap();
                    let prompt = body["messages"].as_array().unwrap().last().unwrap()["content"]
                        .as_str()
                        .unwrap()
                        .to_owned();
                    let (n, gap) = prompt.split_once(' ').unwrap();
                    let (n, gap): (usize, u64) = (n.parse().unwrap(), gap.parse().unwrap());
                    let chunk = |data: String| {
                        let e = format!("data: {data}\n\n");
                        format!("{:x}\r\n{e}\r\n", e.len())
                    };
                    sock.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n").await.unwrap();
                    let token = || {
                        chunk(json!({"choices": [{"index": 0, "delta": {"content": format!("{} ", start.elapsed().as_nanos())}}]}).to_string())
                    };
                    if gap == 0 {
                        let whole: String = (0..n).map(|_| token()).collect();
                        if sock.write_all(whole.as_bytes()).await.is_err() {
                            return;
                        }
                    } else {
                        let mut tick = tokio::time::interval(Duration::from_micros(gap));
                        for _ in 0..n {
                            tick.tick().await;
                            if sock.write_all(token().as_bytes()).await.is_err() {
                                return;
                            }
                        }
                    }
                    let end = chunk(json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}).to_string())
                        + &chunk(json!({"choices": [], "usage": {"prompt_tokens": 12, "completion_tokens": n}}).to_string())
                        + &chunk("[DONE]".into()) + "0\r\n\r\n";
                    if sock.write_all(end.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    url
}

/// Answers that came without their end.
static LOST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// One answer: how long it took, and the delay of each token in microseconds.
async fn answer(
    iii: &IIIClient,
    through: &str,
    n: usize,
    gap: u64,
    start: Instant,
) -> (f64, Vec<f64>) {
    let at = Instant::now();
    if std::env::var("SHOW").is_ok() {
        eprintln!("{through} {n} {gap}");
    }
    let pipe = iii.pipe().await.expect("channel");
    let writer_ref = serde_json::to_value(&pipe.output).unwrap();
    let input = pipe.input;
    let reader = tokio::spawn(async move {
        let (mut items, mut late, mut done, mut last) =
            (input.frames(), vec![], false, String::new());
        while let Some(Ok(item)) = items.next().await {
            let ChannelItem::Text(m) = item else { continue };
            last = m.chars().take(1500).collect();
            let now = start.elapsed().as_nanos() as f64;
            if m.contains("\"type\":\"text_delta\"") || m.contains("\"type\": \"text_delta\"") {
                let f: Value = serde_json::from_str(&m).unwrap();
                for t in f["delta"].as_str().unwrap().split_whitespace() {
                    late.push((now - t.parse::<f64>().unwrap()) / 1000.0)
                }
            }
            done |= m.contains("\"type\":\"done\"") || m.contains("\"type\": \"done\"");
        }
        if !done {
            LOST.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            eprintln!("an answer has no end but {last}");
        }
        late
    });
    let request = json!({ "writer_ref": writer_ref, "model": "deepseek-flash", "provider": "deepseek",
        "messages": [{ "role": "user", "timestamp": 1, "content": [{ "type": "text", "text": format!("{n} {gap}") }] }] });
    if let Err(e) = call(iii, through, request).await {
        panic!("{through} {n} {gap}: {e}; {:?}", reader.await);
    }
    let late = reader.await.unwrap();
    (at.elapsed().as_secs_f64() * 1000.0, late)
}

fn at(all: &mut [f64], share: f64) -> f64 {
    all.sort_by(f64::total_cmp);
    all[((all.len() - 1) as f64 * share) as usize]
}
/// Processor time in milliseconds and memory in MB.
fn used(pid: u32) -> (f64, f64) {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let f: Vec<&str> = stat
        .rsplit_once(')')
        .unwrap()
        .1
        .split_whitespace()
        .collect();
    (
        f[11].parse::<f64>().unwrap() * 10.0 + f[12].parse::<f64>().unwrap() * 10.0,
        f[21].parse::<f64>().unwrap() * 4096.0 / 1e6,
    )
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let engine = spawn_engine().await.expect("an engine");
    let start = Instant::now();
    let url = service(start).await;
    let iii = register_worker(&engine.url, test_init_options());
    register_router(iii.clone()).await.expect("the router");
    let repo = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../..");
    let programs: Vec<String> = match args[1].as_str() {
        "iii" => ["http-client", "provider-base", "provider-deepseek"]
            .map(|w| format!("{repo}/{w}/iii/build/{w}"))
            .to_vec(),
        _ => vec![format!("{}/provider-deepseek", args[2])],
    };
    let mut running: Vec<_> = programs
        .iter()
        .map(|p| {
            let mut c = Command::new(p);
            if args[1] == "rust" {
                c.args(["--url", &engine.url]);
            }
            c.env("III_URL", &engine.url)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .spawn()
                .expect(p)
        })
        .collect();
    call(&iii, "configuration::set", json!({ "id": "llm-router", "value": { "providers": { "deepseek": { "api_key": "sk-test", "api_url": url } } } })).await.unwrap();
    for _ in 0..100 {
        let _ = call(&iii, "provider::deepseek::refresh_models", json!({})).await;
        let list = call(&iii, "router::models::list", json!({})).await.unwrap();
        if list["models"].as_array().is_some_and(|m| !m.is_empty()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    if let Some((n, gap)) = std::env::var("ONLY")
        .ok()
        .as_deref()
        .and_then(|o| o.split_once(' '))
    {
        let (took, mut late) = answer(
            &iii,
            "provider::deepseek::stream",
            n.parse().unwrap(),
            gap.parse().unwrap(),
            start,
        )
        .await;
        println!(
            "{took:.1} ms, p50 {:.0} us, p99 {:.0} us",
            at(&mut late, 0.5),
            at(&mut late, 0.99)
        );
        std::process::exit(0);
    }
    for through in ["provider::deepseek::stream", "router::chat"] {
        for _ in 0..20 {
            answer(&iii, through, 50, 0, start).await;
        }
        let (_, mut late) = answer(&iii, through, 2000, 1000, start).await;
        let before: Vec<_> = running.iter().map(|p| used(p.id()).0).collect();
        let mut burst = vec![];
        for _ in 0..5 {
            burst.push(answer(&iii, through, 20_000, 0, start).await.0)
        }
        let cpu: f64 = running
            .iter()
            .zip(before)
            .map(|(p, b)| used(p.id()).0 - b)
            .sum::<f64>()
            / 5.0;
        let mut short = vec![];
        for _ in 0..300 {
            short.push(answer(&iii, through, 1, 0, start).await.0)
        }
        let mut many = vec![];
        for _ in 0..5 {
            let at = Instant::now();
            futures::future::join_all((0..32).map(|_| answer(&iii, through, 500, 0, start))).await;
            many.push(at.elapsed().as_secs_f64() * 1000.0);
        }
        println!(
            "{} {through}: frame p50 {:.0} us p99 {:.0} us | burst {:.1} ms, processor {cpu:.0} ms | short p50 {:.2} ms p99 {:.2} ms | many {:.1} ms",
            args[1],
            at(&mut late, 0.5),
            at(&mut late, 0.99),
            at(&mut burst, 0.5),
            at(&mut short, 0.5),
            at(&mut short, 0.99),
            at(&mut many, 0.5)
        );
    }
    println!(
        "{} lost {} answers; memory: {}",
        args[1],
        LOST.load(std::sync::atomic::Ordering::Relaxed),
        running
            .iter()
            .map(|p| format!("{:.1} MB", used(p.id()).1))
            .collect::<Vec<_>>()
            .join(" + ")
    );
    for p in &mut running {
        let _ = p.kill();
        let _ = p.wait();
    }
    std::process::exit(0);
}
