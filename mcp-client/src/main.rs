use std::pin::pin;
use std::sync::Arc;

use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{IIIClient, InitOptions, ObserverHandle, register_worker};
use mcp_client::host::EngineHost;
use mcp_client::server::{Manager, ManagerOptions, Timings};
use mcp_client::translate::ScrubWriter;
use mcp_client::{configuration, functions, log_directives, stdio_allowed, ui};
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(
    name = "mcp-client",
    about = "MCP client: the tools of configured MCP servers as iii functions."
)]
struct Cli {
    /// Engine websocket URL.
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
}

fn main() -> anyhow::Result<()> {
    // SAFETY: first action of synchronous main, before the runtime or any thread exists.
    unsafe { mcp_client::disable_trace_payloads() };
    // Already installed is fine: the first provider wins.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let cli = Cli::parse();
    let directives = log_directives(std::env::var("RUST_LOG").ok().as_deref());
    let filter =
        EnvFilter::try_new(&directives).unwrap_or_else(|_| EnvFilter::new(log_directives(None)));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(ScrubWriter(std::io::stderr))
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
                name: "mcp-client".into(),
                description: Some(
                    "Connects to MCP servers and registers their tools as iii functions.".into(),
                ),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    // Where the browser comes back after a sign-in: without it, the address
    // is 127.0.0.1, which a browser on another machine must paste back. A
    // value that is not an origin stops the worker: sign-ins would fail.
    let public_url = match std::env::var("III_MCP_CLIENT_PUBLIC_URL") {
        Ok(value) if !value.trim().is_empty() => {
            Some(mcp_client::auth::public_url_from(&value).map_err(anyhow::Error::msg)?)
        }
        _ => None,
    };
    let manager = Manager::new(
        EngineHost::new(iii.clone()),
        ManagerOptions {
            stdio_enabled: stdio_allowed(std::env::var("III_MCP_CLIENT_STDIO").ok().as_deref()),
            public_url,
            timings: Timings::default(),
            worker_cwd: std::env::current_dir()?,
        },
    );
    // The callback route's handle is held until shutdown.
    let route = tokio::select! {
        route = boot(&iii, &manager) => Some(route),
        () = &mut shutdown => None,
    };
    if route.is_some() {
        shutdown.await;
    }
    manager.shutdown().await;
    iii.shutdown_async().await;
    Ok(())
}

async fn boot(iii: &Arc<IIIClient>, manager: &Arc<Manager>) -> ObserverHandle {
    // Interface capture boots with no configuration worker: go on with no servers.
    if let Err(error) = configuration::register_config(iii).await {
        tracing::warn!(%error, "could not register the configuration entry");
    }
    functions::register_all(iii, manager);
    ui::register(iii);
    iii_console_ui::register_configuration_identity(iii, "mcp-client", configuration::config_id());
    let mut public = mcp_client::public_callback_allowed(
        std::env::var("III_MCP_CLIENT_PUBLIC_CALLBACK")
            .ok()
            .as_deref(),
    );
    // Public without a public URL would expose a route no sign-in returns to.
    if public && !manager.has_public_url() {
        tracing::warn!(
            "III_MCP_CLIENT_PUBLIC_CALLBACK=on is ignored without III_MCP_CLIENT_PUBLIC_URL: sign-ins return to 127.0.0.1"
        );
        public = false;
    }
    let route = functions::observe_callback_route(iii, public);
    match configuration::fetch_config(iii).await {
        Ok(raw) => manager.apply_config(raw).await,
        Err(error) => tracing::warn!(%error, "could not read the configuration entry; no servers"),
    }
    // An equal map is a no-op, so this pass only catches an edit made since the read.
    configuration::register_config_observer(iii, manager.clone())
        .run()
        .await;
    route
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
