//! A smoke client of `ui-runtime`, playing the app's part against a real engine: observe
//! `ui-runtime::on-vm-event {vm_id}`, open a worker's UI, wait for `ready`, post `init` and the root page's
//! `mount`, answer the VM's `call` requests with real calls, and print every event, with the times.
//!
//!   cargo run --example smoke -- --url ws://127.0.0.1:49500 --ns kanban --seconds 5
//!
//! It also checks a few of the contract's errors (VM_EXISTS, BUNDLE_CHANGED, UNKNOWN_VM, INVALID_ARGS).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use clap::Parser;
use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{
    CallRequest, Capture, IIIClient, InitOptions, ObserverOptions, RegisterFunction, Source,
    register_worker,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

#[derive(Parser, Debug)]
struct Cli {
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49500")]
    url: String,
    /// The worker whose UI to open.
    #[arg(long, default_value = "kanban")]
    ns: String,
    #[arg(long, default_value = "smoke-kanban-1")]
    vm_id: String,
    /// How long to keep printing events after the mount.
    #[arg(long, default_value_t = 4)]
    seconds: u64,
    /// Print each batch's entries in full (else a summary per batch).
    #[arg(long)]
    full: bool,
}

const TARGET_FN: &str = "ui-runtime-smoke::on-event";

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                name: "ui-runtime-smoke".into(),
                os: std::env::consts::OS.into(),
                pid: Some(std::process::id()),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    let res = run(&cli, &iii).await;
    iii.shutdown_async().await;
    res
}

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(30_000),
    })
    .await
}

fn code_of(e: &Error) -> String {
    match e {
        Error::Remote { code, .. } => code.clone(),
        other => format!("{other}"),
    }
}

async fn run(cli: &Cli, iii: &Arc<IIIClient>) -> Result<()> {
    let t0 = Instant::now();
    let ms = |t: Instant| t.duration_since(t0).as_millis();

    // The observer's target: every event arrives here, perhaps out of order (they carry their seq).
    let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
    iii.register_function(
        TARGET_FN,
        RegisterFunction::new(move |payload: Value| {
            let event = payload.get("output").cloned().unwrap_or(payload);
            let _ = tx.send(event);
            Ok::<_, Error>(Value::Null)
        })
        .description("ui-runtime smoke: receives one VM's events."),
    );
    let observer = iii.observe_with(
        Source::function("ui-runtime::on-vm-event")
            .args(json!({ "vm_id": cli.vm_id }))
            .capture([Capture::Output]),
        TARGET_FN,
        ObserverOptions::default(),
    );
    observer
        .ready()
        .await
        .context("observing ui-runtime::on-vm-event")?;
    println!(
        "[{:>5} ms] observing ui-runtime::on-vm-event {{vm_id: {}}}",
        ms(Instant::now()),
        cli.vm_id
    );

    // The descriptor's hash, as the app reads it.
    let list = call(
        iii,
        "engine::functions::list",
        json!({ "include_internal": true }),
    )
    .await?;
    let id = format!("{}::native-ui", cli.ns);
    // The descriptor `open` reads: in the default namespace, else the first; `open` gets its namespace.
    let rows: Vec<&Value> = list["functions"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter(|r| r["function_id"] == id.as_str())
                .collect()
        })
        .unwrap_or_default();
    let namespace_of = |r: &Value| r["namespace"].as_str().unwrap_or("default").to_string();
    let row = *rows
        .iter()
        .find(|r| namespace_of(r) == "default")
        .or_else(|| rows.first())
        .ok_or_else(|| anyhow!("the engine has no {id}"))?;
    let namespace = namespace_of(row);
    let bundle = &row["metadata"]["native_ui"]["bundle"];
    let hash = bundle["hash"]
        .as_str()
        .ok_or_else(|| anyhow!("{id} has no bundle.hash"))?;
    println!(
        "[{:>5} ms] {id}: bundle {} ({} bytes), sha256 {hash}",
        ms(Instant::now()),
        bundle["path"],
        bundle["size"]
    );

    // Errors first: a wrong hash, bad arguments, an unknown VM.
    let wrong = call(
        iii,
        "ui-runtime::open",
        json!({ "vm_id": "smoke-wrong", "ns": cli.ns, "hash": "0".repeat(64) }),
    )
    .await;
    println!(
        "           open with a wrong hash      -> {}",
        wrong
            .as_ref()
            .map(|v| v.to_string())
            .unwrap_or_else(code_of)
    );
    let bad = call(
        iii,
        "ui-runtime::open",
        json!({ "vm_id": "has space", "ns": cli.ns, "hash": hash }),
    )
    .await;
    println!(
        "           open with a bad vm_id       -> {}",
        bad.as_ref().map(|v| v.to_string()).unwrap_or_else(code_of)
    );
    let none = call(
        iii,
        "ui-runtime::open",
        json!({ "vm_id": "smoke-none", "ns": "nosuchworker", "hash": hash }),
    )
    .await;
    println!(
        "           open of a worker without UI -> {}",
        none.as_ref().map(|v| v.to_string()).unwrap_or_else(code_of)
    );
    let unknown = call(
        iii,
        "ui-runtime::post",
        json!({ "vm_id": "smoke-unknown", "seq": 0, "entries": [] }),
    )
    .await;
    println!(
        "           post to an unknown VM       -> {}",
        unknown
            .as_ref()
            .map(|v| v.to_string())
            .unwrap_or_else(code_of)
    );

    let t_open = Instant::now();
    let opened = call(
        iii,
        "ui-runtime::open",
        json!({ "vm_id": cli.vm_id, "ns": cli.ns, "hash": hash, "namespace": namespace }),
    )
    .await
    .map_err(|e| anyhow!("ui-runtime::open: {e}"))?;
    let open_ms = t_open.elapsed().as_millis();
    println!(
        "[{:>5} ms] open -> {opened} ({open_ms} ms)",
        ms(Instant::now())
    );
    let again = call(
        iii,
        "ui-runtime::open",
        json!({ "vm_id": cli.vm_id, "ns": cli.ns, "hash": hash }),
    )
    .await;
    println!(
        "           open again                  -> {}",
        again
            .as_ref()
            .map(|v| v.to_string())
            .unwrap_or_else(code_of)
    );

    let mut next_seq = 0u64;
    let mut held: BTreeMap<u64, Value> = BTreeMap::new();
    let mut out_of_order = 0usize;
    let mut post_seq = 0u64;
    let mut mounted_at: Option<Instant> = None;
    let mut first_root: Option<Instant> = None;
    let mut deadline = Instant::now() + Duration::from_secs(15);
    let mut events = 0usize;
    let mut requests: BTreeMap<i64, Instant> = BTreeMap::new();
    let mut ended = false;

    while !ended {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let Ok(Some(event)) = tokio::time::timeout(left, rx.recv()).await else {
            break;
        };
        let seq = event["seq"].as_u64().context("an event without seq")?;
        if seq != next_seq {
            out_of_order += 1;
        }
        held.insert(seq, event);
        while let Some(event) = held.remove(&next_seq) {
            next_seq += 1;
            events += 1;
            let now = Instant::now();
            let kind = event["kind"].as_str().unwrap_or("?");
            match kind {
                "batch" => {
                    let bin = base64::engine::general_purpose::STANDARD
                        .decode(event["data"].as_str().unwrap_or_default())
                        .context("batch data isn't base64")?;
                    let entries = decode_bin_v1(&bin).map_err(|e| anyhow!("bin-v1: {e}"))?;
                    let list = entries.as_array().cloned().unwrap_or_default();
                    println!(
                        "[{:>5} ms] #{seq} batch {} bytes: {}",
                        ms(now),
                        bin.len(),
                        summary(&list, cli.full)
                    );
                    for entry in &list {
                        let code = entry[0].as_i64().unwrap_or(-1);
                        if code == 23 {
                            // ready: init, then the root page, in one post.
                            let info = &entry[1];
                            let root = info["pages"][0]["name"]
                                .as_str()
                                .unwrap_or("root")
                                .to_string();
                            let init = json!([1, {
                                "catalog": 4,
                                "features": ["ops.json.v0", "list.splice.v1", "text.handshake.v1", "remote-screen.v1", "widget.v1"],
                                "host": "ui-runtime-smoke",
                                "engine": opened["engine"],
                                "app": { "key": cli.ns, "ns": cli.ns },
                                "env": { "windowClass": "compact", "posture": "flat", "platform": "ios", "visible": true,
                                         "theme": "dark", "locale": "en-US", "online": true },
                            }]);
                            let mount = json!([6, 1, root, {}]);
                            post(iii, &cli.vm_id, &mut post_seq, vec![init, mount]).await?;
                            mounted_at = Some(Instant::now());
                            deadline = Instant::now() + Duration::from_secs(cli.seconds);
                            println!("           -> posted init + mount(1, {root:?})");
                        } else if code == 7 && first_root.is_none() {
                            first_root = Some(now);
                        } else if code == 20 {
                            let (req, method, args) = (
                                entry[1].as_i64().unwrap_or(-1),
                                entry[2].as_i64().unwrap_or(-1),
                                &entry[3],
                            );
                            requests.insert(req, now);
                            let answer = if method == 1 {
                                let f = args["fn"].as_str().unwrap_or_default();
                                match call(
                                    iii,
                                    f,
                                    args.get("payload").cloned().unwrap_or(json!({})),
                                )
                                .await
                                {
                                    Ok(v) => json!([8, req, 1, v]),
                                    Err(e) => {
                                        json!([8, req, 0, { "code": code_of(&e), "message": e.to_string() }])
                                    }
                                }
                            } else if method == 2 || method == 3 {
                                json!([8, req, 1, null])
                            } else {
                                json!([8, req, 0, { "code": "unsupported", "message": "the smoke client doesn't do this" }])
                            };
                            let ok = answer[2] == 1;
                            post(iii, &cli.vm_id, &mut post_seq, vec![answer]).await?;
                            println!(
                                "           -> answered request {req} (method {method} {}) ok={ok} in {} ms",
                                args["fn"].as_str().unwrap_or(""),
                                requests[&req].elapsed().as_millis()
                            );
                        }
                    }
                }
                "log" => println!(
                    "[{:>5} ms] #{seq} log {} {}",
                    ms(now),
                    event["level"],
                    event["message"]
                ),
                "memory" => println!(
                    "[{:>5} ms] #{seq} memory malloc_size={} memory_used_size={} object_count={}",
                    ms(now),
                    event["malloc_size"],
                    event["memory_used_size"],
                    event["object_count"]
                ),
                "failure" => {
                    println!(
                        "[{:>5} ms] #{seq} failure {} {:?} {}",
                        ms(now),
                        event["failure"],
                        event["message"],
                        event
                            .get("details")
                            .map(|d| d.to_string())
                            .unwrap_or_default()
                    );
                    ended = true;
                }
                other => println!("[{:>5} ms] #{seq} {other}: {event}", ms(now)),
            }
        }
    }

    let renewed = call(iii, "ui-runtime::renew", json!({ "vm_id": cli.vm_id })).await;
    println!(
        "           renew                       -> {}",
        renewed
            .as_ref()
            .map(|v| v.to_string())
            .unwrap_or_else(code_of)
    );
    let gc = call(iii, "ui-runtime::gc", json!({ "vm_id": cli.vm_id })).await;
    println!(
        "           gc                          -> {}",
        gc.as_ref().map(|v| v.to_string()).unwrap_or_else(code_of)
    );
    let closed = call(iii, "ui-runtime::close", json!({ "vm_id": cli.vm_id })).await;
    println!(
        "           close                       -> {}",
        closed
            .as_ref()
            .map(|v| v.to_string())
            .unwrap_or_else(code_of)
    );
    let after = call(iii, "ui-runtime::renew", json!({ "vm_id": cli.vm_id })).await;
    println!(
        "           renew after close           -> {}",
        after
            .as_ref()
            .map(|v| v.to_string())
            .unwrap_or_else(code_of)
    );
    let _ = observer.dispose().await;

    println!(
        "summary: {events} events in order (out-of-order arrivals: {out_of_order}); open {} ms; mount -> first root {}",
        open_ms,
        match (mounted_at, first_root) {
            (Some(m), Some(r)) => format!("{} ms", r.duration_since(m).as_millis()),
            _ => "none".into(),
        }
    );
    if mounted_at.is_none() {
        bail!("the VM never sent ready");
    }
    Ok(())
}

async fn post(iii: &IIIClient, vm_id: &str, seq: &mut u64, entries: Vec<Value>) -> Result<()> {
    let entries: Vec<Value> = entries
        .into_iter()
        .map(|e| json!({ "text": e.to_string() }))
        .collect();
    call(
        iii,
        "ui-runtime::post",
        json!({ "vm_id": vm_id, "seq": *seq, "entries": entries }),
    )
    .await
    .map_err(|e| anyhow!("ui-runtime::post: {e}"))?;
    *seq += 1;
    Ok(())
}

/// One line per batch: how many entries of each op, the ready info, the requests.
fn summary(entries: &[Value], full: bool) -> String {
    if full {
        return Value::Array(entries.to_vec()).to_string();
    }
    let names = [
        (1, "create"),
        (2, "set"),
        (3, "insert"),
        (4, "move"),
        (5, "remove"),
        (6, "destroy"),
        (7, "root"),
        (8, "listSplice"),
    ];
    let mut counts: BTreeMap<i64, usize> = BTreeMap::new();
    let mut extra = Vec::new();
    for e in entries {
        let code = e[0].as_i64().unwrap_or(-1);
        match code {
            23 => extra.push(format!("ready {}", e[1])),
            20 => extra.push(format!("request {} method {} {}", e[1], e[2], e[3])),
            7 => extra.push(format!("root(page {}, node {})", e[1], e[2])),
            _ => *counts.entry(code).or_default() += 1,
        }
    }
    let mut parts: Vec<String> = counts
        .iter()
        .map(|(c, n)| {
            let name = names
                .iter()
                .find(|(k, _)| k == c)
                .map(|(_, n)| *n)
                .unwrap_or("?");
            format!("{name}×{n}")
        })
        .collect();
    parts.extend(extra);
    format!("{} entries [{}]", entries.len(), parts.join(", "))
}

/// bin-v1 (vendor/iiiui/iiiui_bin.c) to JSON.
fn decode_bin_v1(b: &[u8]) -> Result<Value, String> {
    struct R<'a> {
        b: &'a [u8],
        i: usize,
        table: Vec<String>,
    }
    impl R<'_> {
        fn byte(&mut self) -> Result<u8, String> {
            let v = *self.b.get(self.i).ok_or("truncated")?;
            self.i += 1;
            Ok(v)
        }
        fn varint(&mut self) -> Result<u64, String> {
            let (mut v, mut shift) = (0u64, 0);
            loop {
                let c = self.byte()?;
                v |= u64::from(c & 0x7f) << shift;
                if c & 0x80 == 0 {
                    return Ok(v);
                }
                shift += 7;
                if shift > 63 {
                    return Err("varint too long".into());
                }
            }
        }
        fn value(&mut self) -> Result<Value, String> {
            Ok(match self.byte()? {
                c @ 0x80..=0xff => json!(c - 0x80),
                0x00 => Value::Null,
                0x01 => json!(false),
                0x02 => json!(true),
                0x03 => {
                    let z = self.varint()?;
                    json!(((z >> 1) as i64) ^ -((z & 1) as i64))
                }
                0x04 => {
                    let s = self.b.get(self.i..self.i + 8).ok_or("truncated f64")?;
                    self.i += 8;
                    json!(f64::from_le_bytes(s.try_into().unwrap()))
                }
                0x05 => {
                    let n = self.varint()? as usize;
                    let s = self.b.get(self.i..self.i + n).ok_or("truncated string")?;
                    self.i += n;
                    let s = String::from_utf8(s.to_vec()).map_err(|e| e.to_string())?;
                    if !s.is_empty() {
                        self.table.push(s.clone());
                    }
                    json!(s)
                }
                0x06 => {
                    let k = self.varint()? as usize;
                    json!(self.table.get(k).ok_or("bad string ref")?)
                }
                0x07 => {
                    let n = self.varint()? as usize;
                    Value::Array((0..n).map(|_| self.value()).collect::<Result<_, _>>()?)
                }
                0x08 => {
                    let n = self.varint()? as usize;
                    let mut m = serde_json::Map::new();
                    for _ in 0..n {
                        let k = match self.value()? {
                            Value::String(s) => s,
                            other => return Err(format!("object key {other}")),
                        };
                        let v = self.value()?;
                        m.insert(k, v);
                    }
                    Value::Object(m)
                }
                t => return Err(format!("tag {t:#x}")),
            })
        }
    }
    if b.first() != Some(&0xB1) {
        return Err("no 0xB1 magic".into());
    }
    let mut r = R {
        b,
        i: 1,
        table: Vec::new(),
    };
    let v = r.value()?;
    if r.i != b.len() {
        return Err("trailing bytes".into());
    }
    Ok(v)
}
