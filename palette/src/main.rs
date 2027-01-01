use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Parser;
use iii_palette::bus::EngineBus;
use iii_palette::functions::{Palette, register};
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{IIIClient, InitOptions, register_worker};

#[derive(Parser, Debug)]
#[command(
    name = "palette",
    about = "Ranks what a command palette (⌘K) finds on this engine."
)]
struct Cli {
    /// The engine passes a worker's `config:` block as `--config <file>`. This
    /// worker has no settings and does not read the file.
    #[arg(long, hide = true)]
    config: Option<String>,
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
}

fn worker_metadata() -> WorkerMetadata {
    WorkerMetadata {
        runtime: "rust".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        name: "palette".to_string(),
        os: std::env::consts::OS.to_string(),
        pid: Some(std::process::id()),
        telemetry: None,
        ..WorkerMetadata::default()
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let cli = Cli::parse();
    if let Some(path) = cli.config.as_deref() {
        tracing::info!(path = %path, "the palette worker has no settings; --config is not read");
    }

    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(worker_metadata()),
            ..InitOptions::default()
        },
    ));
    let palette = Arc::new(Palette::new(Arc::new(EngineBus(iii.clone()))));
    let functions = register(&iii, &palette);
    tracing::info!("palette ready");

    let ended = tokio::select! {
        signal = tokio::signal::ctrl_c() => signal.context("no signal can be waited for"),
        error = refused(&iii) => Err(anyhow::Error::new(error).context(
            "the engine refused this worker's registration: another palette worker is connected \
             to it",
        )),
    };
    tracing::info!("palette shutting down");
    for function in &functions {
        function.unregister();
    }
    iii.shutdown_async().await;
    ended
}

/// Resolves with the error that stopped `iii` for good: the engine admits one
/// live worker of a name. The SDK does not connect again after it, so the
/// process should exit.
async fn refused(iii: &IIIClient) -> iii_sdk::Error {
    loop {
        if let Some(error) = iii.fatal_error() {
            return error;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}
