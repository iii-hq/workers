//! `chat-client` binary entry: connect, read the configuration, register the
//! functions, keep the team's chat open, sleep until SIGINT or SIGTERM.

use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};

use iii_chat_client::chat::Chat;
use iii_chat_client::{WORKER_NAME, configuration, disable_trace_payloads, start};

#[derive(Parser, Debug)]
#[command(
    name = "chat-client",
    about = "The team chat on this machine, for iii."
)]
struct Cli {
    /// Optional seed config.yaml, used only when no `chat-client`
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
    // SAFETY: the first thing in a synchronous main, before any thread.
    unsafe { disable_trace_payloads() };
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
        .context("reading the chat-client configuration")?;
    let folder = config.folder();
    let chat = Chat::new(iii.clone(), config);
    start(&chat);
    let _reload = configuration::follow(&chat);
    tokio::spawn(chat.run());
    tracing::info!(folder = %folder.display(), "chat-client ready");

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
