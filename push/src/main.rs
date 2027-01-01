//! `push` binary: connect, register the configuration and read it, register
//! the functions, follow configuration and secret changes, then run until
//! SIGINT or SIGTERM.

use std::sync::Arc;

use anyhow::Result;
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};

use push::config::PushConfig;
use push::events::BusSink;
use push::http::TrustAnchors;
use push::secrets::{BusResolver, SecretCache};
use push::service::Push;
use push::{clock, configuration, functions, manifest};

#[derive(Parser, Debug)]
#[command(name = "push", about = push::DESCRIPTION)]
struct Cli {
    /// Optional YAML seed used as `initial_value` on first registration.
    #[arg(long)]
    config: Option<String>,
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    #[arg(long)]
    manifest: bool,
}

fn read_seed(path: &str) -> Option<PushConfig> {
    let contents = std::fs::read_to_string(path)
        .map_err(
            |e| tracing::warn!(path, error = %e, "could not read the seed config; ignoring it"),
        )
        .ok()?;
    let value = serde_yaml_ng::from_str::<serde_json::Value>(&contents)
        .map_err(|e| tracing::warn!(path, error = %e, "the seed config is not YAML; ignoring it"))
        .ok()?;
    PushConfig::from_json(&value)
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
                name: "push".to_string(),
                os: std::env::consts::OS.to_string(),
                description: Some(push::DESCRIPTION.to_string()),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));

    let seed = cli.config.as_deref().and_then(read_seed);
    // Best-effort: a configuration worker that fails leaves the worker on
    // defaults (live, nothing configured: sends answer NOT_CONFIGURED), and
    // the next configuration event or restart recovers.
    if let Err(error) = configuration::register_config(&iii, seed.as_ref()).await {
        tracing::warn!(error = %error, "registering the push configuration failed; continuing");
    }
    let config = configuration::fetch_config(&iii)
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(error = %error, "loading the push configuration failed; using defaults");
            PushConfig::default()
        });

    let secrets = Arc::new(SecretCache::new(BusResolver::new(iii.clone())));
    let push = match Push::new(
        config,
        secrets.clone(),
        Arc::new(BusSink::new(iii.clone())),
        clock::system(),
        TrustAnchors::default(),
    ) {
        Ok(push) => Arc::new(push),
        Err(error) => {
            tracing::error!(error = %error, "the push configuration cannot be used; starting on defaults");
            Arc::new(
                Push::new(
                    PushConfig::default(),
                    secrets,
                    Arc::new(BusSink::new(iii.clone())),
                    clock::system(),
                    TrustAnchors::default(),
                )
                .map_err(anyhow::Error::msg)?,
            )
        }
    };
    tracing::info!(mode = ?push.mode(), "loaded the push configuration");

    let mock = functions::register(&iii, push.clone());
    mock.reconcile(push.mode());
    functions::observe_secret_changes(&iii, push.clone());
    configuration::register_config_observer(&iii, push.clone(), mock)
        .run()
        .await;

    tracing::info!("push ready");
    shutdown_signal().await;
    tracing::info!("push shutting down");
    iii.shutdown_async().await;
    Ok(())
}
