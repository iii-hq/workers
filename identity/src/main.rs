//! `identity` binary: takes the manager token out of the environment before
//! any thread exists, connects, serves until SIGINT or SIGTERM.
use std::sync::Arc;

use clap::Parser;
use identity::manager::ManagerToken;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::util::SubscriberInitExt;

#[derive(Parser)]
#[command(
    name = "identity",
    about = "Sign-in function for iii listeners: admits the people an OpenID Connect provider vouches for."
)]
struct Cli {
    /// Engine websocket URL.
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
}

fn main() -> anyhow::Result<()> {
    // SAFETY: these are the first actions in synchronous main, before this
    // binary constructs its runtime or starts any threads.
    let token = unsafe {
        identity::disable_trace_payloads();
        ManagerToken::take_env()
    };
    let cli = Cli::parse();
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    identity::log::subscriber(filter, std::io::stdout).try_init()?;
    let manager = ManagerToken::new(token, ManagerToken::default_file());
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run(cli, manager))
}

async fn run(cli: Cli, manager: ManagerToken) -> anyhow::Result<()> {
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
    let _ctx = identity::boot::start(iii.clone(), manager).await?;
    tracing::info!("identity ready");
    let result = wait_for_shutdown().await;
    tracing::info!("identity shutting down");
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
