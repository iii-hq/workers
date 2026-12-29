//! `identity-oidc` binary: connects, and serves until SIGINT or SIGTERM.
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use identity_oidc::configuration;
use identity_oidc::functions::{self, Ctx};
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::util::SubscriberInitExt;

/// How soon settings that couldn't be read are read again: no event says when
/// they can be.
const RETRY: Duration = Duration::from_secs(15);

#[derive(Parser)]
#[command(
    name = "identity-oidc",
    about = "Accounts of any OpenID Connect provider, for the identity worker."
)]
struct Cli {
    /// Engine websocket URL.
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
}

fn main() -> anyhow::Result<()> {
    // The SDK records what every handler gets and answers as span events; here
    // that is tokens.
    // SAFETY: runs first in main, before any other thread starts.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
    let cli = Cli::parse();
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    identity_oidc::log::subscriber(filter, std::io::stdout).try_init()?;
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
                name: "identity-oidc".into(),
                os: std::env::consts::OS.into(),
                pid: Some(std::process::id()),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    configuration::register(&iii)
        .await
        .map_err(anyhow::Error::msg)?;
    let ctx = Arc::new(Ctx::new(
        configuration::fetch(&iii).await,
        iii_worker_paths::project_path("data/identity-oidc/ties.json"),
    )?);
    let reload = configuration::follow(&iii, ctx.clone());
    reload.run().await;
    functions::register(&iii, &ctx);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(RETRY).await;
            if ctx.unread() {
                reload.run().await;
            }
        }
    });
    tracing::info!("identity-oidc ready");
    let result = wait_for_shutdown().await;
    // Joins the SDK's connection thread, so that telemetry still goes out.
    tokio::task::spawn_blocking(move || iii.shutdown()).await?;
    result
}

async fn wait_for_shutdown() -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut interrupt = signal(SignalKind::interrupt())?;
        let mut terminate = signal(SignalKind::terminate())?;
        tokio::select! { _ = interrupt.recv() => {}, _ = terminate.recv() => {} }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await?;
    Ok(())
}
