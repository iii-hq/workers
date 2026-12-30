use std::sync::Arc;

use anyhow::Result;
use clap::Parser;
use iii_sdk::{InitOptions, register_worker, runtime::WorkerMetadata};
use tracing::Level;
use tracing_subscriber::filter::{EnvFilter, filter_fn};
use tracing_subscriber::prelude::*;
use writing::{configuration, register, ui};

#[derive(Parser)]
#[command(name = "writing", about = "Short texts written by one small model.")]
struct Cli {
    /// Engine websocket URL.
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
}

fn main() -> Result<()> {
    // The SDK records what a function gets and answers in the traces. Here
    // that is what a person wrote, so it stays out, whatever the environment
    // says.
    // SAFETY: first in main, before the runtime or any other thread starts.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run())
}

/// Logs what `RUST_LOG` asks for, `info` without it, but never the WebSocket
/// library's `trace`: whole messages, with the text in them.
fn init_logs() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let no_messages =
        filter_fn(|m| *m.level() != Level::TRACE || !m.target().starts_with("tungstenite"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .finish()
        .with(no_messages)
        .init();
}

async fn run() -> Result<()> {
    let cli = Cli::parse();
    init_logs();
    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                name: "writing".into(),
                os: std::env::consts::OS.into(),
                pid: Some(std::process::id()),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    configuration::register_config(&iii)
        .await
        .map_err(anyhow::Error::msg)?;
    let stored = configuration::fetch_config(&iii)
        .await
        .map_err(anyhow::Error::msg)?;
    let config = configuration::new_cell(stored);
    register(&iii, config.clone());
    ui::register(&iii);
    configuration::observe_config_changes(&iii, config)
        .run()
        .await;
    tracing::info!("writing ready");
    let result = wait_for_shutdown().await;
    tokio::task::spawn_blocking(move || iii.shutdown()).await?;
    result
}

#[cfg(unix)]
async fn wait_for_shutdown() -> Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        result = tokio::signal::ctrl_c() => result?,
        _ = terminate.recv() => {}
    }
    Ok(())
}

#[cfg(not(unix))]
async fn wait_for_shutdown() -> Result<()> {
    Ok(tokio::signal::ctrl_c().await?)
}
