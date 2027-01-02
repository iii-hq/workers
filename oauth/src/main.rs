//! The `oauth` binary: connects, reads the settings, registers the functions and the two pages, and follows the
//! settings until SIGINT or SIGTERM.
use std::sync::Arc;

use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{IIIClient, InitOptions, register_worker};
use tracing_subscriber::EnvFilter;

use oauth::callers::Callers;
use oauth::config::{HandsOut, Live};
use oauth::functions::{self, Ctx};
use oauth::provider::{ProviderClient, REQUEST_TIMEOUT};
use oauth::worker::Worker;
use oauth::{configuration, log_directives};

#[derive(Parser)]
#[command(
    name = "oauth",
    about = "Signs in to OAuth providers and keeps tokens fresh for the workers that may read them."
)]
struct Cli {
    /// Engine websocket URL.
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    /// What this worker hands out. `id-tokens`: another worker here already answers `auth::get_token`.
    #[arg(long, env = "OAUTH_HANDS_OUT", value_enum, default_value_t)]
    hands_out: HandsOut,
}

fn main() -> anyhow::Result<()> {
    // SAFETY: the first thing in a synchronous main, before the runtime or any thread exists.
    unsafe { oauth::disable_trace_payloads() };
    let cli = Cli::parse();
    let directives = log_directives(std::env::var("RUST_LOG").ok().as_deref());
    let filter =
        EnvFilter::try_new(directives).unwrap_or_else(|_| EnvFilter::new(log_directives(None)));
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
                name: "oauth".into(),
                description: Some(
                    "Signs in to OAuth providers and hands fresh access tokens to workers.".into(),
                ),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    configuration::register(&iii)
        .await
        .map_err(anyhow::Error::msg)?;
    let live = Arc::new(Live::new(cli.hands_out));
    configuration::load(&iii, &live)
        .await
        .map_err(anyhow::Error::msg)?;
    let worker = start(&iii, live.clone());
    configuration::follow(&iii, live).run().await;
    tracing::info!("oauth ready");
    let result = shutdown_signal().await;
    worker.tokens.farewell().await;
    iii.shutdown_async().await;
    result
}

fn start(iii: &Arc<IIIClient>, live: Arc<Live>) -> Arc<Worker> {
    let events = iii.clone();
    let worker = Worker::new(
        live,
        iii.clone(),
        ProviderClient::new(REQUEST_TIMEOUT),
        Arc::new(move |token: &str| functions::tell_changed(&events, token)),
    );
    let ctx = Ctx::new(worker.clone(), Callers::new(iii.clone(), iii.namespace()));
    functions::register(iii, &ctx);
    functions::serve_pages(iii, &ctx);
    worker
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
