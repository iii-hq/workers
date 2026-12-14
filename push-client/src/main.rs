//! `push-client` binary: connect, register the configuration and read it,
//! claim the private state scopes, define the delivery queue, register the
//! functions, follow configuration changes, sweep the delayed deliveries
//! every 5 s and the old records every 10 minutes, then run until SIGINT or
//! SIGTERM.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};

use push_client::bus::{BusEvents, BusQueue};
use push_client::config::PushClientConfig;
use push_client::relay::HttpRelay;
use push_client::service::{PushClient, system_clock};
use push_client::store::{BusKv, Store};
use push_client::{WORKER_NAME, configuration, functions, manifest};

#[derive(Parser, Debug)]
#[command(name = "push-client", about = push_client::DESCRIPTION)]
struct Cli {
    /// Optional YAML seed used as `initial_value` on first registration.
    #[arg(long)]
    config: Option<String>,
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    #[arg(long)]
    manifest: bool,
}

fn read_seed(path: &str) -> Option<PushClientConfig> {
    let contents = std::fs::read_to_string(path)
        .map_err(
            |e| tracing::warn!(path, error = %e, "could not read the seed config; ignoring it"),
        )
        .ok()?;
    let value = serde_yaml_ng::from_str::<serde_json::Value>(&contents)
        .map_err(|e| tracing::warn!(path, error = %e, "the seed config is not YAML; ignoring it"))
        .ok()?;
    PushClientConfig::from_json(&value)
        .map_err(|e| tracing::warn!(path, error = %e, "the seed config is invalid; ignoring it"))
        .ok()
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                match terminate.as_mut() {
                    Some(signal) => { signal.recv().await; }
                    None => std::future::pending::<()>().await,
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// The delayed deliveries every 5 s; the dead devices and old posted
/// sequences at boot and every 10 minutes.
fn spawn_sweeps(client: Arc<PushClient>) {
    let delayed = client.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            if let Err(error) = delayed.sweep_delayed().await {
                tracing::warn!(%error, "sweeping the delayed deliveries failed; next sweep in 5 s");
            }
        }
    });
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(600));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            if let Err(error) = client.sweep_dead().await {
                tracing::warn!(%error, "sweeping the dead devices failed");
            }
            if let Err(error) = client.sweep_posted().await {
                tracing::warn!(%error, "sweeping the posted sequences failed");
            }
        }
    });
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    // Both ring (through the SDK's HTTP client) and aws-lc-rs are linked:
    // name the process default so no TLS user has to guess.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    let cli = Cli::parse();
    if cli.manifest {
        println!(
            "{}",
            serde_json::to_string_pretty(&manifest::build_manifest())?
        );
        return Ok(());
    }

    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: WORKER_NAME.to_string(),
                os: std::env::consts::OS.to_string(),
                description: Some(push_client::DESCRIPTION.to_string()),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));

    let seed = cli.config.as_deref().and_then(read_seed);
    // Best-effort: a configuration worker that fails leaves the worker on
    // defaults (only push.iii.dev), and the next configuration event or
    // restart recovers.
    if let Err(error) = configuration::register_config(&iii, seed.as_ref()).await {
        tracing::warn!(error = %error, "registering the push-client configuration failed; continuing");
    }
    let config = configuration::fetch_config(&iii)
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(error = %error, "loading the push-client configuration failed; using defaults");
            PushClientConfig::default()
        });

    let kv = Arc::new(BusKv::new(iii.clone()));
    // Before the first registration is read; a state worker that comes up
    // later is claimed at the first miss.
    if let Err(error) = kv.claim().await {
        tracing::warn!(%error, "could not claim the private state scopes yet; the first call claims them");
    }
    let queue = Arc::new(BusQueue::new(iii.clone()));
    {
        let queue = queue.clone();
        tokio::spawn(async move { queue.define_until_ready().await });
    }
    let event = functions::register_event(&iii);
    let client = Arc::new(PushClient::new(
        config,
        Store::new(kv),
        Arc::new(HttpRelay::new().map_err(anyhow::Error::msg)?),
        queue,
        Arc::new(BusEvents {
            iii: iii.clone(),
            function: event,
        }),
        system_clock(),
    ));
    tracing::info!(hosts = ?client.config().allowed_relay_hosts, "loaded the push-client configuration");

    functions::register(&iii, client.clone());
    spawn_sweeps(client.clone());
    configuration::register_config_observer(&iii, client)
        .run()
        .await;

    tracing::info!("push-client ready");
    shutdown_signal().await;
    tracing::info!("push-client shutting down");
    iii.shutdown_async().await;
    Ok(())
}
