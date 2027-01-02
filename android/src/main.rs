//! `android` binary entry: connect, register configuration + fetch the
//! authoritative value, register the event sources and functions, start the
//! device watcher and sweep, then sleep until Ctrl+C / SIGTERM.

use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Parser;
use iii_device_control::Chats;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::prelude::*;

use android::config::WorkerConfig;
use android::emulators::Emulators;
use android::events::Events;
use android::{configuration, functions, manifest, sdk, ui};

const DESCRIPTION: &str = "Android emulators on the iii bus (android::*).";

#[derive(Parser, Debug)]
#[command(name = "android", about = DESCRIPTION)]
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

fn main() -> Result<()> {
    // SAFETY: runs first in main, before the runtime or any other thread.
    unsafe { iii_device_control::typed::disable_trace_payloads() };
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("starting the runtime")?
        .block_on(run())
}

async fn run() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .finish()
        .with(filter_fn(iii_device_control::typed::may_log))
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
                name: "android".to_string(),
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
        .context("registering android configuration schema")?;
    let cfg = configuration::fetch_config(&iii)
        .await
        .map_err(anyhow::Error::msg)
        .context("loading android configuration")?;
    // Payloads are off since `main`. The error texts of what carries typed text go
    // too, now that the engine answered and the SDK's tracer provider is in place.
    iii_quiet_traces::install(&functions::PRIVATE);
    // Without the Android tools the worker still runs: each call says what is
    // missing, and they can be installed while it does.
    let tools = sdk::Sdk::find(&cfg.sdk_dir);
    tracing::info!(
        data_dir = %cfg.data_root().display(),
        tools = ?tools.as_ref().map(|t| &t.root),
        "loaded android configuration"
    );
    let shared = cfg.into_shared();

    // Observable functions before the functions that emit them.
    let events = Events::register(&iii);
    let emulators = Emulators::new(
        shared.clone(),
        sdk::avd_home(),
        events,
        Chats::new(iii.clone()),
    );
    functions::register_all(&iii, &emulators);
    iii_console_ui::register_configuration_identity(&iii, "android", configuration::config_id());
    configuration::observe_config_changes(&iii, shared);
    ui::register(&iii);

    let watcher = tokio::spawn({
        let emulators = emulators.clone();
        async move {
            emulators.adopt().await;
            emulators.watch_loop().await;
        }
    });

    tracing::info!("android ready");
    wait_for_shutdown_signal().await?;
    tracing::info!("android shutting down");
    watcher.abort();
    // Emulators keep running, and are found again after a restart.
    emulators.leave().await;
    iii.shutdown_async().await;
    Ok(())
}
