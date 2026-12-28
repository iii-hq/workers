//! The `atlassian` binary: connects, reads the settings, registers the functions, and follows the settings until SIGINT or
//! SIGTERM.
use std::sync::Arc;

use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tracing_subscriber::EnvFilter;

use atlassian::config::Live;
use atlassian::connection::{Atlassian, Places, REQUEST_TIMEOUT};
use atlassian::functions::Ctx;
use atlassian::{configuration, functions};

#[derive(Parser)]
#[command(
    name = "atlassian",
    about = "Jira for iii, as the person whose API token it has."
)]
struct Cli {
    /// Engine websocket URL.
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
}

fn main() -> anyhow::Result<()> {
    // SAFETY: the first thing in a synchronous main, before the runtime or any thread exists.
    unsafe { atlassian::disable_trace_payloads() };
    let cli = Cli::parse();
    // Below INFO the WebSocket crates print whole messages, issues and tokens among them, and the HTTP crates
    // whole headers.
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info"))
        .add_directive("tungstenite=info".parse()?)
        .add_directive("tokio_tungstenite=info".parse()?)
        .add_directive("hyper=info".parse()?)
        .add_directive("hyper_util=info".parse()?)
        .add_directive("h2=info".parse()?)
        .add_directive("reqwest=info".parse()?)
        .add_directive("rustls=info".parse()?);
    tracing_subscriber::fmt().with_env_filter(filter).init();
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run(cli))
}

async fn run(cli: Cli) -> anyhow::Result<()> {
    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                name: "atlassian".into(),
                description: Some("Jira for iii.".into()),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    // Every setting has a safe default and takes effect without a restart, so no reason not to start.
    let live = Arc::new(Live::default());
    if let Err(problem) = configuration::register(&iii).await {
        tracing::warn!(%problem, "the atlassian settings could not be registered");
    }
    if let Err(problem) = configuration::load(&iii, &live).await {
        tracing::warn!(%problem, "starting with the settings' defaults");
    }
    let ctx = Arc::new(Ctx {
        live: live.clone(),
        atlassian: Atlassian::new(iii.clone(), Places::atlassian(), REQUEST_TIMEOUT),
    });
    functions::register(&iii, &ctx);
    configuration::follow(&iii, live).run().await;
    tracing::info!("atlassian ready");
    let result = shutdown_signal().await;
    iii.shutdown_async().await;
    result
}

#[cfg(unix)]
async fn shutdown_signal() -> anyhow::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! { _ = interrupt.recv() => {}, _ = terminate.recv() => {} }
    Ok(())
}

#[cfg(not(unix))]
async fn shutdown_signal() -> anyhow::Result<()> {
    tokio::signal::ctrl_c().await?;
    Ok(())
}
