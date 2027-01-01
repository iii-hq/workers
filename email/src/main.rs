use anyhow::Result;
use clap::Parser;
use iii_sdk::{InitOptions, register_worker, runtime::WorkerMetadata};
use std::sync::Arc;

use email::configuration::{self, AppState};
use email::watch::folder::ImapFolders;
use email::watch::store::Store;
use email::watch::watches::{Arrivals, Watches};

#[derive(Parser, Debug)]
#[command(
    name = "email",
    about = "Email worker — SMTP send and real-time IMAP read with IDLE push"
)]
struct Cli {
    #[arg(long)]
    config: Option<String>,

    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,

    #[arg(long)]
    manifest: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();

    let _ = rustls::crypto::ring::default_provider().install_default();

    if cli.manifest {
        println!(
            "{}",
            serde_json::to_string_pretty(&email::manifest::build_manifest())?
        );
        return Ok(());
    }

    let seed = match cli.config.as_deref() {
        Some(path) => {
            let cfg = email::config::WorkerConfig::from_file(path)
                .map_err(|e| anyhow::anyhow!("seed config {path}: {e}"))?;
            cfg.validate()
                .map_err(|e| anyhow::anyhow!("seed config {path}: {e}"))?;
            tracing::info!(
                accounts = cfg.accounts.len(),
                path,
                "seeding configuration from file"
            );
            Some(cfg)
        }
        None => None,
    };

    tracing::info!(url = %cli.url, "connecting to iii engine");
    let iii = register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: email::worker_name().to_string(),
                os: std::env::consts::OS.to_string(),
                pid: Some(std::process::id()),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    );
    let iii = Arc::new(iii);

    configuration::register_config(&iii, seed.as_ref())
        .await
        .map_err(|e| anyhow::anyhow!("configuration::register failed: {e}"))?;
    let cfg = configuration::fetch_config(&iii)
        .await
        .map_err(|e| anyhow::anyhow!("configuration::get failed: {e}"))?;
    cfg.validate()
        .map_err(|e| anyhow::anyhow!("configuration `{}`: {e}", configuration::config_id()))?;
    tracing::info!(
        accounts = cfg.accounts.len(),
        entry = configuration::config_id(),
        "loaded configuration from the configuration worker"
    );

    email::provider::imap::connection::install_iii_handle(iii.clone());
    let dispatcher: Arc<dyn email::events::dispatcher::EventDispatcher> = Arc::new(
        email::events::dispatcher::EngineDispatcher::new(iii.clone()),
    );
    let marks: Arc<dyn email::provider::imap::resume::MarkStore> = Arc::new(
        email::provider::imap::state_marks::StateMarks::new(iii.clone()),
    );
    let mut state = AppState::new(cfg, dispatcher, marks);
    let watches = Arc::new(Watches::new(
        iii.clone(),
        Arc::new(ImapFolders::new(state.pool.clone(), state.cell.clone())),
        Store::new(iii.clone()),
    ));
    state.dispatcher = Arc::new(Arrivals {
        next: state.dispatcher.clone(),
        watches: watches.clone(),
    });

    email::handlers::register_all(&iii, &state);
    email::events::new_mail::register(&iii);
    let on_event = email::watch::event::register(&iii);
    email::watch::functions::register(&iii, &watches, &state.cell);
    // The engine tells only the process it gave the function to who observes it;
    // `local_dispatch_active` is its word before anybody does.
    tokio::spawn(watches.run(move || on_event.local_dispatch_active() || on_event.is_observed()));

    let supervised = state.start_idle().await;

    configuration::observe_config_changes(&iii, state.clone());
    configuration::register_config_status(&iii, state.clone());

    tracing::info!("email registered its functions; {supervised} IMAP connections supervised");

    wait_for_shutdown_signal().await?;
    tracing::info!("email shutting down");
    iii.shutdown_async().await;
    state.stop_idle().await;
    Ok(())
}

async fn wait_for_shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate())?;
        tokio::select! {
            r = tokio::signal::ctrl_c() => r,
            _ = sigterm.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await
    }
}
