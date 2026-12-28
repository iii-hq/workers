use std::sync::Arc;

use anyhow::Result;
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};

#[derive(Parser, Debug)]
#[command(
    name = "usage",
    about = "Counts what is used on this engine and answers it."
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
        name: "usage".to_string(),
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
        tracing::info!(path = %path, "the usage worker has no settings; --config is not read");
    }

    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(worker_metadata()),
            ..InitOptions::default()
        },
    ));

    let boot = iii_usage::boot::start(iii.clone());
    tracing::info!("usage ready");

    tokio::select! {
        signal = stopped() => {
            signal?;
            tracing::info!("usage shutting down");
            boot.shutdown().await;
            iii.shutdown_async().await;
            Ok(())
        }
        err = iii_usage::boot::refused(&iii) => {
            boot.shutdown().await;
            iii.shutdown_async().await;
            Err(anyhow::Error::new(err).context(
                "the engine refused this worker's registration: another usage worker is \
                 connected to it",
            ))
        }
    }
}

/// Ctrl+C, or what Compose stops a worker with: SIGTERM, and Ctrl+Break on
/// Windows.
async fn stopped() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate())?;
        tokio::select! {
            interrupted = tokio::signal::ctrl_c() => interrupted,
            _ = terminate.recv() => Ok(()),
        }
    }
    #[cfg(windows)]
    {
        let mut ctrl_break = tokio::signal::windows::ctrl_break()?;
        tokio::select! {
            interrupted = tokio::signal::ctrl_c() => interrupted,
            _ = ctrl_break.recv() => Ok(()),
        }
    }
}
