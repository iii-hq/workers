//! The `reader` binary: connects, reads the settings, registers the functions, and follows the settings until SIGINT or
//! SIGTERM.
use std::sync::Arc;

use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tracing_subscriber::EnvFilter;

use reader::config::Live;
use reader::worker::Reader;
use reader::{configuration, functions};

#[derive(Parser)]
#[command(
    name = "reader",
    about = "The page reader behind web::fetch: PDFs and office files, as text."
)]
struct Cli {
    /// Engine websocket URL.
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
}

fn main() -> anyhow::Result<()> {
    // SAFETY: the first thing in a synchronous main, before the runtime or any thread exists.
    unsafe { reader::disable_trace_payloads() };
    let cli = Cli::parse();
    // Below INFO the WebSocket crates print whole messages, links and texts among them.
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info"))
        .add_directive("tungstenite=info".parse()?)
        .add_directive("tokio_tungstenite=info".parse()?);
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
                name: "reader".into(),
                description: Some("The page reader behind web::fetch.".into()),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    // Every setting has a safe default and takes effect without a restart, so no reason not to start.
    let live = Arc::new(Live::default());
    if let Err(problem) = configuration::register(&iii).await {
        tracing::warn!(%problem, "the reader settings could not be registered");
    }
    if let Err(problem) = configuration::load(&iii, &live).await {
        tracing::warn!(%problem, "starting with the settings' defaults");
    }
    functions::register(&iii, &Reader::new(iii.clone(), live.clone()));
    configuration::follow(&iii, live).run().await;
    tracing::info!("reader ready");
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
