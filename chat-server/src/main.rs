//! `chat-server` binary entry: connect, read the configuration, open the
//! data, register the door, follow the team, sleep until SIGINT or SIGTERM.

use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};

use iii_chat_server::door::{self, Door};
use iii_chat_server::service::Service;
use iii_chat_server::{WORKER_NAME, configuration};

#[derive(Parser, Debug)]
#[command(name = "chat-server", about = "The team chat's server for iii.")]
struct Cli {
    /// Optional seed config.yaml, used only when no `chat-server`
    /// configuration is stored yet.
    #[arg(long)]
    config: Option<String>,
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
}

fn read_seed(path: &str) -> Result<serde_json::Value> {
    let raw = std::fs::read_to_string(path).with_context(|| format!("reading {path}"))?;
    serde_yaml_ng::from_str(&raw).with_context(|| format!("reading {path}"))
}

fn main() -> Result<()> {
    // The SDK writes what every function takes and gives into the traces. Here that is messages and tokens.
    // SAFETY: the first thing in a synchronous main, before any thread.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
    let cli = Cli::parse();
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run(cli))
}

async fn run(cli: Cli) -> Result<()> {
    let seed = cli.config.as_deref().map(read_seed).transpose()?;

    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: WORKER_NAME.to_string(),
                os: std::env::consts::OS.to_string(),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    let config = configuration::load(&iii, seed)
        .await
        .map_err(anyhow::Error::msg)
        .context("reading the chat-server configuration")?;
    let folder = config.folder();
    let service = Service::open(&folder, config.max_file_bytes())
        .with_context(|| format!("opening the chat's data in {}", folder.display()))?;
    let door = Door::new(iii.clone(), Arc::new(service), config.host_can_chat);
    door::register(&door);
    let _reload = configuration::follow(&iii, &door);
    door::follow_people(door.clone());
    door::follow_team(door);
    tracing::info!(folder = %folder.display(), "chat-server ready");

    wait_for_shutdown_signal().await?;
    iii.shutdown_async().await;
    Ok(())
}

/// Ctrl+C or SIGTERM: compose stops workers with SIGTERM.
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
