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

async fn wait_for_shutdown_signal() -> Result<()> {
    #[cfg(unix)]
    {
        let mut sigterm =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result?,
            _ = sigterm.recv() => {}
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await?;
        Ok(())
    }
}

fn main() -> Result<()> {
    // SAFETY: runs first in main, before the runtime or any other thread.
    unsafe { tailscale::disable_trace_payloads() };
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(serve())
}

async fn serve() -> Result<()> {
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

    functions::register_all(&iii, config.clone());
    configuration::observe_config_changes(&iii, config);
    ui::register(&iii);

    tracing::info!(
        "tailscale worker ready: {} functions registered",
        tailscale::functions::catalog().len()
    );
    wait_for_shutdown_signal().await?;
    tracing::info!("tailscale worker shutting down");
    iii.shutdown_async().await;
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
