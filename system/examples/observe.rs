//! Observes `system::on-sample` (or another of the worker's observable
//! functions) for a while and prints what arrived: the client side of the
//! worker's cost measurement (tech-specs/2026-11-worker-widgets/
//! system-worker.md, Measurements).
//!
//! ```text
//! cargo run --release --example observe -- ws://127.0.0.1:49134 600
//! cargo run --release --example observe -- ws://127.0.0.1:49134 600 system::on-processes
//! ```
//!
//! `OBSERVE_PRINT_LAST=1` prints the last event that arrived.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_sdk::{Error, InitOptions, RegisterFunction, Source, register_worker};
use serde_json::{Value, json};

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let url = args.next().unwrap_or_else(|| "ws://127.0.0.1:49134".into());
    let secs: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(60);
    let function = args.next().unwrap_or_else(|| "system::on-sample".into());

    let iii = register_worker(&url, InitOptions::default());
    let count = Arc::new(AtomicU64::new(0));
    let bytes = Arc::new(AtomicU64::new(0));
    let last = Arc::new(Mutex::new(Value::Null));
    let (c, b, l) = (count.clone(), bytes.clone(), last.clone());
    iii.register_function(
        "system-observe::sink",
        RegisterFunction::new_async(move |payload: Value| {
            let (c, b, l) = (c.clone(), b.clone(), l.clone());
            async move {
                c.fetch_add(1, Ordering::Relaxed);
                b.fetch_add(payload.to_string().len() as u64, Ordering::Relaxed);
                *l.lock().unwrap() = payload;
                Ok::<_, Error>(json!({ "ok": true }))
            }
        }),
    );
    let handle = iii.observe(Source::function(&function), "system-observe::sink");
    tokio::time::timeout(Duration::from_secs(30), handle.ready())
        .await
        .map_err(|_| anyhow::anyhow!("the observer did not settle in 30 s"))??;
    let start = Instant::now();
    println!("observing {function} for {secs} s");
    tokio::time::sleep(Duration::from_secs(secs)).await;
    let n = count.load(Ordering::Relaxed);
    println!(
        "{n} events in {:.1} s, {} bytes",
        start.elapsed().as_secs_f64(),
        bytes.load(Ordering::Relaxed)
    );
    if std::env::var_os("OBSERVE_PRINT_LAST").is_some() {
        println!("{:#}", last.lock().unwrap());
    }
    handle.dispose().await.ok();
    iii.shutdown_async().await;
    Ok(())
}
