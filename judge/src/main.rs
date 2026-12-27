//! Boot the judge hub using the shared configuration-client lifecycle.
use clap::Parser;
use iii_sdk::{InitOptions, register_worker, runtime::WorkerMetadata};
use judge::{DEFAULT_PROVIDER, JudgeConfig, configuration, register, validate_provider};
use std::sync::Arc;
use tracing::Level;
use tracing_subscriber::filter::{EnvFilter, filter_fn};
use tracing_subscriber::prelude::*;

#[derive(Parser)]
#[command(
    name = "judge",
    about = "Provider-neutral Noul, Choice and Score evaluations: judge::* forwarded to the selected judge-<provider> worker."
)]
struct Cli {
    /// Engine websocket URL.
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    /// `judge-<provider>` worker seeded into the configuration entry on first
    /// boot; the stored value (Console Settings → Workers → judge) wins afterwards.
    #[arg(long, env = "JUDGE_PROVIDER", default_value = DEFAULT_PROVIDER)]
    provider: String,
    /// Resolve `@<name>(id=…)` chat mentions for agents (the
    /// `judge::mentions::*` functions and their harness pre-generate hook).
    #[arg(long, env = "JUDGE_MENTIONS", default_value_t = true, action = clap::ArgAction::Set)]
    mentions: bool,
}
fn main() -> anyhow::Result<()> {
    // The SDK records every handler's input and output as span events; here
    // they are what a caller asks about, and a session's messages. Set before
    // the runtime spawns any thread, whatever the environment says.
    // SAFETY: runs first in main, before the runtime or any other thread starts.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run())
}

/// Logs what `RUST_LOG` asks for, `info` without it, but for the WebSocket
/// library's `trace`: whole messages, with what a caller asks about in them.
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

async fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();
    if validate_provider(&cli.provider).is_err() {
        anyhow::bail!(
            "provider must be a worker-name suffix: lowercase letters, digits and hyphens, at most 64 bytes"
        );
    }
    init_logs();
    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                name: "judge".into(),
                os: std::env::consts::OS.into(),
                pid: Some(std::process::id()),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    let seed = JudgeConfig {
        provider: cli.provider,
        preload_all: false,
    };
    configuration::register_config(&iii, Some(&seed))
        .await
        .map_err(anyhow::Error::msg)?;
    let config = configuration::new_cell(
        configuration::fetch_config(&iii)
            .await
            .map_err(anyhow::Error::msg)?,
    );
    register(&iii, config.clone());
    if cli.mentions {
        judge::mentions::register(&iii);
        judge::mentions::observe(&iii);
    }
    #[cfg(feature = "console-ui")]
    judge::ui::register(&iii);
    configuration::observe_config_changes(&iii, config)
        .run()
        .await;
    let result = wait_for_shutdown().await;
    // shutdown_async only signals the SDK's dedicated connection thread. Join
    // it before main returns so pending telemetry can finish flushing.
    tokio::task::spawn_blocking(move || iii.shutdown()).await?;
    result
}
#[cfg(unix)]
async fn wait_for_shutdown() -> anyhow::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    tracing::info!("judge hub ready");
    tokio::select! { _ = interrupt.recv() => {}, _ = terminate.recv() => {} }
    Ok(())
}
#[cfg(not(unix))]
async fn wait_for_shutdown() -> anyhow::Result<()> {
    tracing::info!("judge hub ready");
    tokio::signal::ctrl_c().await?;
    Ok(())
}
