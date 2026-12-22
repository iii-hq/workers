//! `ui-runtime` binary entry: connect to the engine, register the event function and the `ui-runtime::*`
//! functions, sweep the leases once a second, then sleep until SIGINT/SIGTERM and close every VM.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tracing::Level;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::prelude::*;

use iii_ui_runtime::events::{self, EventPump};
use iii_ui_runtime::functions;
use iii_ui_runtime::quickjs;
use iii_ui_runtime::runtime::{Runtime, RuntimeConfig};

#[derive(Parser, Debug)]
#[command(
    name = "ui-runtime",
    about = "Runs workers' native-UI scripts on the engine for the iii app."
)]
struct Cli {
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    /// VMs open at once; `CAPACITY` past it.
    #[arg(long, env = "UI_RUNTIME_MAX_VMS", default_value_t = 64)]
    max_vms: usize,
    /// How long a VM lives without `renew` or `post`, in ms.
    #[arg(long, env = "UI_RUNTIME_LEASE_MS", default_value_t = 20_000)]
    lease_ms: u64,
}

fn worker_metadata() -> WorkerMetadata {
    WorkerMetadata {
        runtime: "rust".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        name: "ui-runtime".to_string(),
        os: std::env::consts::OS.to_string(),
        pid: Some(std::process::id()),
        telemetry: None,
        ..WorkerMetadata::default()
    }
}

/// Turns off the payloads iii-sdk records on every handler's span (`iii.invocation.input` and
/// `iii.invocation.output`): what the person types in a worker's screen comes in through `ui-runtime::post`, what the
/// screen shows goes out through `ui-runtime::on-vm-event`, and the engine's trace store would keep both. Always,
/// whatever the environment says.
///
/// # Safety
/// The entire process must be single-threaded.
unsafe fn disable_trace_payloads() {
    // SAFETY: the caller guarantees the process is single-threaded.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
}

/// Logs what `RUST_LOG` asks for, `info` without it, but for the WebSocket library's `trace`: whole messages, with what
/// the person types in them.
fn init_logs() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let no_messages =
        filter_fn(|m| *m.level() != Level::TRACE || !m.target().starts_with("tungstenite"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .finish()
        .with(no_messages)
        .init();
}

fn main() -> Result<()> {
    // SAFETY: runs first in main, before the runtime or any other thread.
    unsafe { disable_trace_payloads() };
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run())
}

async fn run() -> Result<()> {
    init_logs();

    let cli = Cli::parse();
    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(worker_metadata()),
            ..InitOptions::default()
        },
    ));

    let pump = EventPump::spawn(iii.clone());
    let runtime = Runtime::new(
        RuntimeConfig {
            max_vms: cli.max_vms.max(1),
            lease: Duration::from_millis(cli.lease_ms.max(1_000)),
            ..RuntimeConfig::default()
        },
        pump,
    );
    events::register(&iii);
    functions::register(&iii, &runtime);

    let sweeper = runtime.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tick.tick().await;
            sweeper.sweep(Instant::now());
        }
    });

    tracing::info!(
        engine = quickjs::engine(),
        abi = quickjs::abi(),
        max_vms = runtime.config().max_vms,
        "ui-runtime ready"
    );
    wait_for_shutdown_signal().await?;
    tracing::info!("ui-runtime shutting down");
    runtime.close_all();
    iii.shutdown_async().await;
    Ok(())
}

/// Ctrl+C or SIGTERM — compose stops workers with SIGTERM, so it must reach the clean shutdown too.
async fn wait_for_shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate())?;
        tokio::select! {
            r = tokio::signal::ctrl_c() => r,
            _ = sigterm.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await
    }
}
