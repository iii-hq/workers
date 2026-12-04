use std::pin::pin;
use std::sync::Arc;

use acp_client::host::EngineHost;
use acp_client::manager::{Manager, ManagerOptions};
use acp_client::{configuration, functions};
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{IIIClient, InitOptions, register_worker};
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(
    name = "acp-client",
    about = "ACP client: Agent Client Protocol agent CLIs as Chat harnesses."
)]
struct Cli {
    /// Engine websocket URL.
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run(cli))
}

async fn run(cli: Cli) -> anyhow::Result<()> {
    // Installed before boot, so a signal during boot shuts down instead of
    // waiting for boot to end.
    let mut shutdown = pin!(shutdown_signal()?);
    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                name: "acp-client".into(),
                description: Some(
                    "Launches Agent Client Protocol agent CLIs and makes each one a Chat harness."
                        .into(),
                ),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    let options = ManagerOptions {
        engine_url: Some(cli.url.clone()),
        ..ManagerOptions::default()
    };
    let manager = Manager::new(EngineHost::new(iii.clone()), options);
    let booted = tokio::select! {
        () = boot(&iii, &manager) => true,
        () = &mut shutdown => false,
    };
    if booted {
        shutdown.await;
    }
    manager.shutdown().await;
    iii.shutdown_async().await;
    Ok(())
}

async fn boot(iii: &Arc<IIIClient>, manager: &Arc<Manager>) {
    // Interface capture boots with no configuration worker: go on with no agents.
    if let Err(error) = configuration::register_config(iii).await {
        tracing::warn!(%error, "could not register the configuration entry");
    }
    functions::register_static(iii, manager);
    match configuration::fetch_config(iii).await {
        Ok(raw) => manager.apply_config(raw).await,
        Err(error) => tracing::warn!(%error, "could not read the configuration entry; no agents"),
    }
    // After the agents' functions exist: a sweep report lets the harness
    // start the next queued message through `<ns>::harness::turn`.
    manager.boot_sweep().await;
    // An equal map is a no-op, so this pass only catches an edit made since the read.
    configuration::register_config_observer(iii, manager.clone())
        .run()
        .await;
}

#[cfg(unix)]
fn shutdown_signal() -> anyhow::Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    Ok(async move {
        tokio::select! { _ = interrupt.recv() => {}, _ = terminate.recv() => {} }
    })
}

#[cfg(not(unix))]
fn shutdown_signal() -> anyhow::Result<impl Future<Output = ()>> {
    let mut ctrl_c = tokio::signal::windows::ctrl_c()?;
    Ok(async move {
        ctrl_c.recv().await;
    })
}
