use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tracing::Level;
use tracing_subscriber::filter::{EnvFilter, filter_fn};
use tracing_subscriber::prelude::*;

use tailscale::config::WorkerConfig;
use tailscale::{configuration, functions, guard, manifest, ui};

mod signals;

#[derive(Parser, Debug)]
#[command(
    name = "tailscale",
    about = "Tailscale as an iii worker: connectivity, peers, exit nodes, preferences, Serve and Funnel publishing, Taildrop, certificates, accounts, and updates."
)]
struct Cli {
    /// YAML seed applied only when the `tailscale` configuration entry is first created.
    #[arg(long)]
    config: Option<String>,
    /// iii engine WebSocket address.
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    /// Print the registry manifest as JSON and exit without connecting.
    #[arg(long)]
    manifest: bool,
}

fn main() -> Result<()> {
    // SAFETY: runs first in main, before the runtime or any other thread.
    unsafe { tailscale::disable_trace_payloads() };
    let cli = Cli::parse();
    // The routes' daemons are reaped by this worker, which keeps their pids until it does: a
    // parent that left SIGCHLD ignored would have the kernel reap them first, and free their
    // pids for reuse. Before the runtime starts, while this is the only thread.
    signals::reap_own_children().context("taking SIGCHLD back")?;
    // At least two threads, so that one held up leaves another for the stop signals.
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().max(2));
    let runtime = Background(Some(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(threads)
            .enable_all()
            .build()?,
    ));
    runtime.block_on(run(cli))
}

/// The worker's runtime, shut down without waiting for its threads however `run` ends (done,
/// failed or panicked): a file call that never returns would otherwise hold the exit forever.
struct Background(Option<tokio::runtime::Runtime>);

impl Background {
    fn block_on<F: std::future::Future>(&self, future: F) -> F::Output {
        self.0
            .as_ref()
            .expect("the runtime is there until dropped")
            .block_on(future)
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_background();
        }
    }
}

async fn run(cli: Cli) -> Result<()> {
    // At `trace` the WebSocket library logs whole messages, a call's input included.
    let no_messages =
        filter_fn(|m| *m.level() != Level::TRACE || !m.target().starts_with("tungstenite"));
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .finish()
        .with(no_messages)
        .init();

    if cli.manifest {
        println!(
            "{}",
            serde_json::to_string_pretty(&manifest::build_manifest())?
        );
        return Ok(());
    }

    guard::confined_ports().map_err(anyhow::Error::msg)?;

    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: "tailscale".to_string(),
                os: std::env::consts::OS.to_string(),
                description: Some(
                    "Tailscale as an iii worker: connectivity, peers, exit nodes, preferences, Serve and Funnel publishing, Taildrop, certificates, accounts, and updates."
                        .to_string(),
                ),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));

    let seed = cli.config.as_deref().and_then(|path| {
        let contents = std::fs::read_to_string(path)
            .map_err(|error| tracing::warn!(path, %error, "ignoring unreadable seed config"))
            .ok()?;
        let value: serde_json::Value = serde_yaml_ng::from_str(&contents)
            .map_err(|error| tracing::warn!(path, %error, "ignoring invalid seed YAML"))
            .ok()?;
        WorkerConfig::from_json(&value)
            .map_err(|error| tracing::warn!(path, %error, "ignoring invalid seed config"))
            .ok()
    });

    configuration::register_config(&iii, seed.as_ref())
        .await
        .map_err(anyhow::Error::msg)
        .context("registering tailscale configuration")?;
    let config = configuration::fetch_config(&iii)
        .await
        .map_err(anyhow::Error::msg)
        .context("loading tailscale configuration")?;
    let config = guard::at_start(config).into_shared();

    // Listening before any route's daemon starts: from here on a stop signal reaches
    // `egress.shutdown` below.
    let mut signals = signals::Signals::install().context("listening for stop signals")?;
    let egress = functions::register_all(&iii, config.clone());
    let routes = egress.clone();
    configuration::observe_config_changes(&iii, config, move || routes.wake());
    ui::register(&iii);

    tracing::info!(
        "tailscale worker ready: {} functions registered",
        tailscale::functions::catalog().len()
    );
    let signal = signals.first().await;
    tracing::info!(signal, "tailscale worker shutting down");
    signals.exit_on_second();
    // The routes' daemons go first: a worker that only dropped its connection would leave them
    // running, holding their ports and state folders.
    egress.shutdown().await;
    if tokio::time::timeout(tailscale::ENGINE_GOODBYE, iii.shutdown_async())
        .await
        .is_err()
    {
        tracing::warn!("the engine connection did not close in time");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::Cli;

    #[test]
    fn url_should_accept_the_release_engine_environment() {
        let command = Cli::command();
        let url = command
            .get_arguments()
            .find(|argument| argument.get_id() == "url")
            .expect("url argument should exist");

        assert_eq!(url.get_env(), Some(std::ffi::OsStr::new("III_URL")));
    }
}
