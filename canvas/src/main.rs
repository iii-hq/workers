//! `canvas` binary entry: connects to the engine, declares the settings and
//! reads them, registers the functions and the screens, then sleeps until
//! SIGINT or SIGTERM.

use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tracing::Level;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::prelude::*;

use iii_canvas::{boot, configuration, manifest};

#[derive(Parser, Debug)]
#[command(name = "canvas", about = "Screens that agents draw, for the iii app.")]
struct Cli {
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    #[arg(long)]
    manifest: bool,
}

fn worker_metadata() -> WorkerMetadata {
    WorkerMetadata {
        runtime: "rust".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        name: "canvas".to_string(),
        os: std::env::consts::OS.to_string(),
        pid: Some(std::process::id()),
        telemetry: None,
        ..WorkerMetadata::default()
    }
}

/// Turns off the payloads iii-sdk records on every handler's span
/// (`iii.invocation.input` and `iii.invocation.output`): a canvas can hold
/// somebody's product before it is public, and the engine's trace store would
/// keep every page of it. Always, whatever the environment says.
///
/// # Safety
/// The entire process must be single-threaded.
unsafe fn disable_trace_payloads() {
    // SAFETY: the caller guarantees the process is single-threaded.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
}

/// Logs what `RUST_LOG` asks for, `info` without it, but for the WebSocket
/// library's `trace`: whole messages, with the pages in them. A line that
/// can't be written, on a full disk, is let go: saying so on the same disk
/// would end the task that wrote it.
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
    // SAFETY: the first thing the process does, before any thread.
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
    configuration::declare(&iii)
        .await
        .map_err(only_one)
        .context("declaring the canvas settings")?;
    let settings = configuration::fetch(&iii)
        .await
        .map_err(only_one)
        .context("reading the canvas settings")?;
    let boot = boot::start(&iii, settings)?;
    // What was saved between the read and the observer isn't missed.
    configuration::follow(&iii, &boot.worker).run().await;
    tracing::info!(folder = %boot.worker.store.folder().display(), "canvas ready");

    wait_for_shutdown_signal().await?;
    tracing::info!("canvas shutting down");
    iii.shutdown_async().await;
    Ok(())
}

/// The engine takes one worker of a name, and says so to the second in a code.
fn only_one(error: String) -> anyhow::Error {
    let taken = error.contains("WORKER_NAMESPACE_CONFLICT");
    let error = anyhow::Error::msg(error);
    match taken {
        true => error.context(
            "this engine has a canvas worker already, and takes only one. Leave that one, or stop it before this one \
             starts",
        ),
        false => error,
    }
}

/// Ctrl+C or SIGTERM: compose stops containers with the second.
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
