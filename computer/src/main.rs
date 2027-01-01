//! `computer` binary entry: connect, register configuration + fetch the
//! authoritative value, register the `computer::on-*` event functions and the
//! `computer::*` functions, restore any durable sessions, start the idle
//! sweep, then sleep until Ctrl+C / SIGTERM.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};

use computer::config::WorkerConfig;
use computer::events::{self, EventKind, IiiEventSink, SnapShotEvent};
use computer::journal::Journal;
use computer::session::Sessions;
use computer::{configuration, functions, manifest};

#[derive(Parser, Debug)]
#[command(
    name = "computer",
    about = "Drive a full desktop on the iii bus (computer::*)."
)]
struct Cli {
    /// Optional YAML seed used to populate `initial_value` on first
    /// configuration registration.
    #[arg(long)]
    config: Option<String>,
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    #[arg(long)]
    manifest: bool,
}

/// SIGINT and SIGTERM both shut down cleanly: sessions own live driver
/// connections, and `kill`/`docker stop`/the worker manager all deliver
/// SIGTERM, so ctrl_c alone would leak them.
async fn wait_for_shutdown_signal() -> Result<()> {
    #[cfg(unix)]
    {
        let mut sigterm =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            r = tokio::signal::ctrl_c() => r?,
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
    unsafe { computer::typed::disable_trace_payloads() };
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run())
}

async fn run() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();
    if cli.manifest {
        println!(
            "{}",
            serde_json::to_string_pretty(&manifest::build_manifest()).unwrap()
        );
        return Ok(());
    }

    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: "computer".to_string(),
                os: std::env::consts::OS.to_string(),
                description: Some("Drive a full desktop on the iii bus (computer::*).".to_string()),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));

    // Optional YAML seed -> initial_value on first registration.
    let seed = cli.config.as_deref().and_then(|path| {
        let contents = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(path, error = %e, "failed to read seed config; ignoring");
                return None;
            }
        };
        match serde_yaml_ng::from_str::<serde_json::Value>(&contents) {
            Ok(v) => match WorkerConfig::from_json(&v) {
                Ok(cfg) => Some(cfg),
                Err(e) => {
                    tracing::warn!(path, error = %e, "failed to parse seed config; ignoring");
                    None
                }
            },
            Err(e) => {
                tracing::warn!(path, error = %e, "failed to parse YAML seed config; ignoring");
                None
            }
        }
    });

    configuration::register_config(&iii, seed.as_ref())
        .await
        .map_err(anyhow::Error::msg)
        .context("registering computer configuration schema")?;
    let cfg = configuration::fetch_config(&iii)
        .await
        .map_err(anyhow::Error::msg)
        .context("loading computer configuration")?;
    tracing::info!(
        os = %cfg.os,
        max_sessions = cfg.max_sessions,
        default_endpoint = %cfg.default_endpoint,
        "loaded computer configuration"
    );
    let shared = cfg.into_shared();

    // Event functions before the functions that emit them.
    events::register(&iii);
    let emitter = Arc::new(events::Emitter::new(Arc::new(IiiEventSink::new(
        iii.clone(),
    ))));

    let frames = computer::frames::FrameNotifier::new((*iii).clone());

    let data_dir = iii_worker_paths::resolve_path(&shared.load().data_dir);
    let journal = Journal::new(
        shared.clone(),
        emitter.clone(),
        Some(data_dir.join("journal")),
    );

    let sessions = Sessions::new(
        shared.clone(),
        emitter.clone(),
        frames.clone(),
        journal.clone(),
        iii.clone(),
    );

    // Durable sessions: reconnect anything persisted on a previous run BEFORE
    // the functions go live, so a start arriving at boot cannot take an id a
    // restored desktop already owns.
    sessions.restore().await;

    computer::frames::register(&iii, &frames);
    let shelf = functions::register_all(&iii, &sessions, &shared);
    let runtime = tokio::runtime::Handle::current();
    computer::snapshots::listen(shared.clone(), shelf, move |id| {
        let emitter = emitter.clone();
        runtime.spawn(async move {
            let event = SnapShotEvent {
                event_id: id.clone(),
                id,
                timestamp: computer::clock::now_ms(),
            };
            emitter.emit(EventKind::SnapShot, &event).await;
        });
    });

    configuration::observe_config_changes(&iii, shared.clone(), journal.clone());

    // Injectable console UI — after the computer::* functions so the console
    // can attribute the assets.
    computer::ui::register(&iii);
    // The native app for the iii app; the handle lives as long as the worker.
    let _native_ui = computer::native_ui::register(&iii);

    // Idle sweep: stop sessions nobody has touched for idle_stop_ms.
    let sweep_sessions = sessions.clone();
    let sweep = tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        for minute in 0u64.. {
            tick.tick().await;
            sweep_sessions.sweep_idle().await;
            if minute % 60 == 0 {
                journal.tidy();
            }
        }
    });

    tracing::info!("computer ready: computer::* sessions + act + screencast");
    wait_for_shutdown_signal().await?;
    tracing::info!("computer shutting down");
    sweep.abort();
    sessions.stop_all().await;
    iii.shutdown_async().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Cli;
    use clap::Parser;

    #[test]
    fn cli_reads_iii_url_from_environment() {
        const CHILD: &str = "III_EDITION_2024_ENV_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let module = module_path!().split_once("::").unwrap().1;
            let test_name = format!("{module}::cli_reads_iii_url_from_environment");
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &test_name, "--nocapture"])
                .env(CHILD, "1")
                .env("III_URL", "ws://127.0.0.1:49234")
                .output()
                .expect("start isolated environment test");
            assert!(
                output.status.success(),
                "isolated environment test failed: {}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "isolated test did not execute"
            );
            return;
        }
        let cli = Cli::try_parse_from(["computer"]).expect("parse computer CLI");

        assert_eq!(cli.url, "ws://127.0.0.1:49234");
    }
}
