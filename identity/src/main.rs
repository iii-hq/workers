//! `identity` binary entry.

use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Parser;
use iii_identity::functions::{self, Ctx};
use iii_identity::{config, configuration};
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tracing::Level;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

#[derive(Parser, Debug)]
#[command(
    name = "identity",
    about = "Who is on a team, for the workers that serve one."
)]
struct Cli {
    /// Optional seed config.yaml, used only when no `identity` configuration
    /// is stored yet.
    #[arg(long)]
    config: Option<std::path::PathBuf>,
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
}

fn main() -> Result<()> {
    // The SDK records what every handler gets and answers as span events;
    // here that is tokens and invites.
    // SAFETY: runs first in main, before any other thread starts.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run())
}

/// Logs what `RUST_LOG` asks for, `info` without it, but for the WebSocket
/// library's `trace`: whole messages, with the tokens in them.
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
    init_logs();
    let cli = Cli::parse();
    let seed = match &cli.config {
        Some(path) => {
            let text = std::fs::read_to_string(path).context("reading --config")?;
            let value = serde_yaml_ng::from_str(&text).context("reading --config")?;
            config::IdentityConfig::from_json(&value).map_err(anyhow::Error::msg)?;
            Some(value)
        }
        None => None,
    };
    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                name: "identity".into(),
                os: std::env::consts::OS.into(),
                pid: Some(std::process::id()),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    functions::register_events(&iii);
    configuration::register(&iii, seed)
        .await
        .map_err(anyhow::Error::msg)
        .context("registering the identity configuration")?;
    // Never the defaults instead of a value that cannot be read: another data folder is another team.
    let settings = configuration::fetch(&iii)
        .await
        .map_err(anyhow::Error::msg)
        .context("reading the identity configuration")?;
    let ctx = Arc::new(Ctx::new(iii.clone(), settings));
    configuration::observe(&ctx).run().await;
    functions::register_all(&ctx);
    tokio::spawn(functions::keep_door(ctx.clone()));
    tracing::info!("identity ready");
    wait_for_shutdown().await?;
    iii.shutdown_async().await;
    Ok(())
}

/// Ctrl+C, or the SIGTERM compose stops a worker with.
async fn wait_for_shutdown() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = terminate.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await
}
