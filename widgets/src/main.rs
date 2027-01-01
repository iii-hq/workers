//! `widgets` binary entry: connects to the engine, registers the functions and
//! sleeps until SIGINT or SIGTERM. Started as `widgets __compile`, it is the
//! compiler of one source instead.

use std::sync::Arc;

use anyhow::Result;
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tracing::Level;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::prelude::*;

use iii_widgets::compiler::child::{self, Compiler};
use iii_widgets::{boot, manifest};

#[derive(Parser, Debug)]
#[command(
    name = "widgets",
    about = "Widgets that agents write, for the iii app."
)]
struct Cli {
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    /// Where the widgets are kept. A relative path is of the project's folder.
    #[arg(long, env = "WIDGETS_DATA_DIR", default_value = "data/widgets")]
    data_dir: String,
    #[arg(long)]
    manifest: bool,
}

fn worker_metadata() -> WorkerMetadata {
    WorkerMetadata {
        runtime: "rust".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        name: "widgets".to_string(),
        os: std::env::consts::OS.to_string(),
        pid: Some(std::process::id()),
        telemetry: None,
        ..WorkerMetadata::default()
    }
}

/// Turns off the payloads iii-sdk records on every handler's span
/// (`iii.invocation.input` and `iii.invocation.output`): what a widget reads
/// and sends is the person's, the passes are the app's, and the engine's trace
/// store would keep both. Always, whatever the environment says.
///
/// # Safety
/// The entire process must be single-threaded.
unsafe fn disable_trace_payloads() {
    // SAFETY: the caller guarantees the process is single-threaded.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
}

/// Logs what `RUST_LOG` asks for, `info` without it, but for the WebSocket
/// library's `trace`: whole messages, with what is in them. A line that can't
/// be written, on a full disk, is let go.
fn init_logs() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let no_messages =
        filter_fn(|m| *m.level() != Level::TRACE || !m.target().starts_with("tungstenite"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .log_internal_errors(false)
        .finish()
        .with(no_messages)
        .init();
}

fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some(child::ARGUMENT) {
        child::serve();
    }
    // SAFETY: before any thread.
    unsafe { disable_trace_payloads() };
    let cli = Cli::parse();
    if cli.manifest {
        println!(
            "{}",
            serde_json::to_string_pretty(&manifest::build_manifest())?
        );
        return Ok(());
    }
    init_logs();
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run(cli))
}

async fn run(cli: Cli) -> Result<()> {
    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(worker_metadata()),
            ..InitOptions::default()
        },
    ));
    let folder = iii_worker_paths::resolve_path(&cli.data_dir);
    let _worker = boot::start(&iii, folder.clone(), Compiler::own()?)?;
    tracing::info!(folder = %folder.display(), "widgets ready");

    wait_for_shutdown_signal().await?;
    tracing::info!("widgets shutting down");
    iii.shutdown_async().await;
    Ok(())
}

/// Ctrl+C or SIGTERM: compose stops workers with the second.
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
