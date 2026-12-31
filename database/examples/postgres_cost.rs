//! What one call of `database::query`, `database::execute` and
//! `database::transaction` costs a PostgreSQL server: the functions' own
//! handlers, without an engine in between.
//!
//! ```sh
//! docker run -d --name pg-cost -e POSTGRES_PASSWORD=pg -p 127.0.0.1:55499:5432 postgres:17
//! cargo run --release --example postgres_cost -- \
//!     --url postgres://postgres:pg@127.0.0.1:55499/postgres \
//!     --cpu "docker exec pg-cost cat /sys/fs/cgroup/cpu.stat" \
//!     --pool '{ "statement_cache": 128 }'
//! docker rm -f pg-cost
//! ```
//!
//! `--cpu` is a command that prints the server's `cpu.stat`; without it only
//! the times are shown. `--pool` is the connection's `pool` setting.

use clap::Parser;
use database::config::WorkerConfig;
use database::handle::HandleRegistry;
use database::handlers::{AppState, execute, query, transaction};
use database::transaction::TxRegistry;
use iii_helpers::observability::Logger;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

#[derive(Parser)]
struct Args {
    #[arg(long)]
    url: String,
    #[arg(long)]
    cpu: Option<String>,
    #[arg(long, default_value = "{}")]
    pool: String,
    #[arg(long, default_value_t = 20_000)]
    calls: usize,
    /// Callers at the same time.
    #[arg(long, default_value_t = 8)]
    callers: usize,
    /// How long each caller waits between two calls.
    #[arg(long, default_value_t = 0)]
    pause_ms: u64,
}

const ROWS: usize = 10_000;

const READ: &str = "SELECT i.id, i.name, i.price, i.changed_at, c.name AS category \
     FROM cost_items i JOIN cost_categories c ON c.id = i.category_id \
     WHERE i.id = $1 AND c.name <> $2";
const WRITE: &str = "UPDATE cost_items SET price = $2, changed_at = now() WHERE id = $1";

async fn call(state: &AppState, function: &str, n: usize) -> Result<(), String> {
    let id = n * 7919 % ROWS;
    let write = json!({ "sql": WRITE, "params": [id, n % 1000] });
    match function {
        "query" => {
            let req = json!({ "sql": READ, "params": [id, "none"] });
            let read = query::handle(state, serde_json::from_value(req).unwrap()).await?;
            assert_eq!(read.row_count, 1);
        }
        "execute" => {
            let done = execute::handle(state, serde_json::from_value(write).unwrap()).await?;
            assert_eq!(done.affected_rows, 1);
        }
        _ => {
            let read = json!({ "sql": READ, "params": [id, "none"] });
            let req = json!({ "statements": [read, write] });
            let done = transaction::handle(state, serde_json::from_value(req).unwrap()).await?;
            assert!(done.committed);
            let steps = done.results.unwrap();
            assert_eq!((steps[0].rows.len(), steps[1].affected_rows), (1, 1));
        }
    }
    Ok(())
}

/// The milliseconds of each call, in order of length.
async fn run(state: &Arc<AppState>, function: &'static str, calls: usize, args: &Args) -> Vec<f64> {
    let pause = Duration::from_millis(args.pause_ms);
    let next = Arc::new(AtomicUsize::new(0));
    let mut tasks = Vec::new();
    for _ in 0..args.callers {
        let (state, next) = (state.clone(), next.clone());
        tasks.push(tokio::spawn(async move {
            let mut times = Vec::new();
            loop {
                let n = next.fetch_add(1, Ordering::Relaxed);
                if n >= calls {
                    return times;
                }
                let started = Instant::now();
                call(&state, function, n).await.unwrap();
                times.push(started.elapsed().as_secs_f64() * 1000.0);
                if !pause.is_zero() {
                    tokio::time::sleep(pause).await;
                }
            }
        }));
    }
    let mut times = Vec::new();
    for task in tasks {
        times.extend(task.await.unwrap());
    }
    times.sort_by(f64::total_cmp);
    times
}

/// Microseconds of CPU that the server has used so far.
fn cpu(command: Option<&str>) -> Option<f64> {
    let out = std::process::Command::new("sh")
        .args(["-c", command?])
        .output()
        .expect("--cpu runs");
    let text = String::from_utf8_lossy(&out.stdout);
    let usage = text
        .lines()
        .find_map(|line| line.strip_prefix("usage_usec "));
    Some(usage.expect("--cpu prints a cpu.stat").parse().unwrap())
}

#[tokio::main]
async fn main() {
    let args = Args::parse();
    let pool: Value = serde_json::from_str(&args.pool).expect("--pool is JSON");
    let entry = json!({ "url": args.url, "tls": { "mode": "disable" }, "pool": pool });
    let cfg = WorkerConfig::from_json(&json!({ "databases": { "primary": entry } })).unwrap();
    let built = database::pool::build("primary", &cfg.databases["primary"]);
    let state = Arc::new(AppState {
        pools: Arc::new(RwLock::new(HashMap::from([(
            "primary".to_string(),
            built.await.unwrap(),
        )]))),
        config: Arc::new(RwLock::new(cfg)),
        handles: Arc::new(HandleRegistry::new()),
        transactions: TxRegistry::new(),
        log: Logger::new(),
        row_changes: None,
        runtime: Default::default(),
    });
    let setup = [
        "DROP TABLE IF EXISTS cost_items, cost_categories".to_string(),
        "CREATE TABLE cost_categories (id INT PRIMARY KEY, name TEXT NOT NULL)".to_string(),
        "CREATE TABLE cost_items (id INT PRIMARY KEY, name TEXT NOT NULL, price INT NOT NULL, \
         category_id INT NOT NULL REFERENCES cost_categories, \
         changed_at TIMESTAMPTZ NOT NULL DEFAULT now()) WITH (fillfactor = 50)"
            .to_string(),
        "INSERT INTO cost_categories SELECT n, 'category ' || n FROM generate_series(0, 19) n"
            .to_string(),
        format!(
            "INSERT INTO cost_items SELECT n, 'item ' || n, n, n % 20 \
             FROM generate_series(0, {ROWS} - 1) n"
        ),
        "ANALYZE cost_items, cost_categories".to_string(),
    ];
    for sql in setup {
        let req = serde_json::from_value(json!({ "sql": sql })).unwrap();
        execute::handle(&state, req).await.unwrap();
    }
    println!(
        "pool {}, {} callers, {} ms between two calls",
        args.pool, args.callers, args.pause_ms
    );
    for function in ["query", "execute", "transaction"] {
        run(&state, function, args.calls / 10, &args).await;
        let before = cpu(args.cpu.as_deref());
        let times = run(&state, function, args.calls, &args).await;
        let after = cpu(args.cpu.as_deref());
        let server = match (before, after) {
            (Some(before), Some(after)) => {
                format!(
                    "{:7.1} us of server CPU, ",
                    (after - before) / args.calls as f64
                )
            }
            _ => String::new(),
        };
        let at = |part: f64| times[(times.len() as f64 * part) as usize];
        println!(
            "{function:<12}{server}median {:.3} ms, p95 {:.3} ms",
            at(0.5),
            at(0.95)
        );
    }
    let req = json!({ "sql": "DROP TABLE cost_items, cost_categories" });
    execute::handle(&state, serde_json::from_value(req).unwrap())
        .await
        .unwrap();
}
