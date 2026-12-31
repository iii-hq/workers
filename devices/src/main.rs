//! `devices` binary entry: connect, register the configuration and read it,
//! register the event and the functions, take up what was open before a
//! restart, then look after it until Ctrl+C / SIGTERM.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Parser;
use iii_device_control::Chats;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use devices::config::{WorkerConfig, data_root};
use devices::functions::{self, Desk};
use devices::leases::Leases;
use devices::places::Places;
use devices::service::Devices;
use devices::{configuration, events, manifest, secrets, ui};

const DESCRIPTION: &str = "Simulators and emulators of other computers (devices::*).";
const LOOK_EVERY: Duration = Duration::from_secs(30);

#[derive(Parser, Debug)]
#[command(name = "devices", about = DESCRIPTION)]
struct Cli {
    /// Optional YAML seed used as `initial_value` on first registration.
    #[arg(long)]
    config: Option<String>,
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    #[arg(long)]
    manifest: bool,
}

async fn wait_for_shutdown_signal() -> Result<()> {
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        r = tokio::signal::ctrl_c() => r?,
        _ = sigterm.recv() => {}
    }
    Ok(())
}

fn read_seed(path: &str) -> Option<WorkerConfig> {
    let parsed = std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|s| serde_yaml_ng::from_str::<serde_json::Value>(&s).map_err(|e| e.to_string()))
        .and_then(|v| WorkerConfig::from_json(&v));
    match parsed {
        Ok(cfg) => Some(cfg),
        Err(error) => {
            tracing::warn!(path, %error, "ignoring unreadable seed config");
            None
        }
    }
}

/// What goes over a WebSocket is not for the log, whatever `RUST_LOG` says.
fn may_be_logged(target: &str, level: tracing::Level) -> bool {
    level != tracing::Level::TRACE || !target.contains("tungstenite")
}

fn log() {
    let wanted = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::registry()
        .with(wanted)
        .with(filter_fn(|about| {
            may_be_logged(about.target(), *about.level())
        }))
        .with(tracing_subscriber::fmt::layer())
        .init();
}

fn main() -> Result<()> {
    // SAFETY: runs first in main, before the runtime or any other thread.
    unsafe { devices::typed::disable_trace_payloads() };
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("starting the runtime")?
        .block_on(run())
}

async fn run() -> Result<()> {
    log();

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
                name: "devices".to_string(),
                os: std::env::consts::OS.to_string(),
                description: Some(DESCRIPTION.to_string()),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));

    let seed = cli.config.as_deref().and_then(read_seed);
    configuration::register_config(&iii, seed.as_ref())
        .await
        .map_err(anyhow::Error::msg)
        .context("registering devices configuration schema")?;
    let cfg = configuration::fetch_config(&iii)
        .await
        .map_err(anyhow::Error::msg)
        .context("loading devices configuration")?;
    // Payloads are off since `main`. The error texts of these go too, now that the
    // engine answered and the SDK's tracer provider is in place.
    iii_quiet_traces::install(&functions::PRIVATE);
    let folder = data_root();
    tracing::info!(folder = %folder.display(), pools = cfg.pools.len(), "loaded devices configuration");

    // The observable function before anything that calls it.
    events::register(&iii);
    let devices = Devices::new(
        cfg.into_shared(),
        Leases::new(folder.join("leases.json"), events::teller(iii.clone())),
        secrets::from_worker(iii.clone()),
        Places::new(folder.join("places.json")),
    );
    let desk = Arc::new(Desk {
        devices: devices.clone(),
        chats: Chats::new(iii.clone()),
    });
    functions::register_all(&iii, &desk);
    iii_console_ui::register_configuration_identity(&iii, "devices", configuration::config_id());
    configuration::observe_config_changes(&iii, devices.clone());
    secrets::observe_changes(&iii, devices.clone());
    ui::register(&iii);

    let looking = tokio::spawn(async move {
        let mut look = tokio::time::interval(LOOK_EVERY);
        look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            look.tick().await;
            devices.look_after().await;
        }
    });

    tracing::info!("devices ready");
    wait_for_shutdown_signal().await?;
    tracing::info!("devices shutting down");
    // What is open stays open for the next start, until its lease runs out.
    looking.abort();
    iii.shutdown_async().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_over_a_websocket_is_never_logged() {
        use tracing::Level;
        for target in ["tungstenite", "tungstenite::protocol", "tokio_tungstenite"] {
            assert!(!may_be_logged(target, Level::TRACE), "{target}");
            assert!(may_be_logged(target, Level::DEBUG), "{target}");
        }
        assert!(may_be_logged("devices::leases", Level::TRACE));
    }
}
