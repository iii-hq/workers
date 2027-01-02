//! The worker `home` of before, for the projects that name it: it is there, and
//! brings `cockpit`, which it depends on and which serves `home::*`.

use std::time::Duration;

use anyhow::Result;
use clap::Parser;
use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{IIIClient, InitOptions, RegisterFunction, register_worker};
use serde_json::{Value, json};

/// Nobody calls it. `cockpit` finds it among the engine's functions, and knows
/// by it that no older `home`, which had the Dashboard, is coming back.
const MOVED_FN: &str = "home::moved";

#[derive(Parser, Debug)]
#[command(
    name = "home",
    about = "Brings cockpit, which keeps the iii app's Home."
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
        name: "home".to_string(),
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
        tracing::info!(path = %path, "the home worker has no settings; --config is not read");
    }

    let iii = register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(worker_metadata()),
            ..InitOptions::default()
        },
    );
    iii.register_function(
        MOVED_FN,
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({ "to": "cockpit" })))
            .description(
                "Internal: says that the cockpit worker serves the other home::* functions.",
            )
            .metadata(json!({ "internal": true }))
            .private(),
    );
    tracing::info!("home ready: the cockpit worker serves home::*");

    let ended = tokio::select! {
        signal = tokio::signal::ctrl_c() => signal.map_err(anyhow::Error::new),
        refused = refused(&iii) => Err(anyhow::Error::new(refused).context(
            "the engine refused this worker's registration: another home worker is \
             connected to it",
        )),
    };
    iii.shutdown_async().await;
    ended
}

/// Resolves with the error that stopped `iii` for good. The SDK does not connect
/// again after it, so the process should exit.
async fn refused(iii: &IIIClient) -> iii_sdk::Error {
    loop {
        if let Some(error) = iii.fatal_error() {
            return error;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}
