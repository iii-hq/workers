use std::pin::pin;
use std::sync::Arc;

use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{IIIClient, InitOptions, ObserverHandle, register_worker};
use mcp_client::host::EngineHost;
use mcp_client::server::{Manager, ManagerOptions, Timings};
use mcp_client::translate::ScrubWriter;
use mcp_client::{
    configuration, functions, log_directives, public_callback_allowed, stdio_allowed, ui,
};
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
    // Where the browser comes back after a sign-in: without it, the address
    // is 127.0.0.1, which a browser on another machine must paste back. A
    // value that is not an origin stops the worker before it connects: sign-ins
    // would fail.
    let public_url = match std::env::var("III_MCP_CLIENT_PUBLIC_URL") {
        Ok(value) if !value.trim().is_empty() => {
            Some(mcp_client::auth::public_url_from(&value).map_err(anyhow::Error::msg)?)
        }
        _ => None,
    };
    // The callback route on the restricted listener too, only with a public
    // URL: without one, no sign-in comes back through it.
    let mut public_callback = public_callback_allowed(
        std::env::var("III_MCP_CLIENT_PUBLIC_CALLBACK")
            .ok()
            .as_deref(),
    );
    if public_callback && public_url.is_none() {
        tracing::warn!(
            "III_MCP_CLIENT_PUBLIC_CALLBACK=on is ignored without III_MCP_CLIENT_PUBLIC_URL: sign-ins return to 127.0.0.1"
        );
        public_callback = false;
    }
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
    let policy = match std::env::var("III_MCP_CLIENT_MANAGERS") {
        Ok(text) => mcp_client::managed::Policy::parse(&text).map_err(anyhow::Error::msg)?,
        Err(std::env::VarError::NotPresent) => Default::default(),
        Err(e) => return Err(e.into()),
    };
    let policy = match std::env::var("III_MCP_CLIENT_BINDING_READERS") {
        Ok(raw) => policy.with_readers(&raw).map_err(anyhow::Error::msg)?,
        Err(std::env::VarError::NotPresent) => policy,
        Err(e) => return Err(e.into()),
    };
    let manager = Manager::new_with_policy(
        policy,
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
        route = boot(&iii, &manager, public_callback) => Some(route),
        () = &mut shutdown => None,
    };
    if route.is_some() {
        shutdown.await;
    }
    manager.shutdown().await;
    iii.shutdown_async().await;
    Ok(())
}

async fn boot(
    iii: &Arc<IIIClient>,
    manager: &Arc<Manager>,
    public_callback: bool,
) -> ObserverHandle {
    // Interface capture boots with no configuration worker: go on with no servers.
    if let Err(error) = configuration::register_config(iii).await {
        tracing::warn!(%error, "could not register the configuration entry");
    }
    functions::register_all(iii, manager);
    ui::register(iii);
    iii_console_ui::register_configuration_identity(iii, "mcp-client", configuration::config_id());
    let route = functions::observe_callback_route(iii, public_callback);
    manager.set_callback_observer(route.id());
    if let Err(error) = manager.reload_after_change().await {
        tracing::warn!(%error, "could not load all MCP servers");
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
