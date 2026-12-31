//! `session-manager` binary entry.
//!
//! Boot sequence:
//!   1. Parse CLI. An optional `--config` YAML file is only a SEED for the
//!      first registration; the authoritative config lives in the
//!      `configuration` worker.
//!   2. Connect to the local iii engine over WebSocket.
//!   3. Register the config schema (+ seed) with the `configuration` worker
//!      and fetch the authoritative, env-expanded value — an invalid bridge
//!      `config` is **fatal** at parse time (a misconfigured bridge must never
//!      silently fall back to a local fs store). `configuration` is a required
//!      boot dependency.
//!   4. Register the six private event functions (`session::on-created`, ...)
//!      and the internal `session::store::on-events` feed.
//!   5. Build the storage + event runtime from the `adapter` config
//!      (`build_runtime`) and wrap it in the shared, hot-swappable `AppState`.
//!   6. Register the `session::store::*` raw protocol (mode-gated: served only
//!      while in fs mode), the 38 `session::*` functions (which read the live
//!      runtime per call), the `session::on-config-change` handler with its
//!      observer of `configuration::on-updated` (which rebuilds and swaps the
//!      runtime on an adapter change), and `session::config-status`. Then
//!      schedule the nightly clean-up if its setting is on. The setting has an
//!      entry of its own, which never stops the boot.
//!   7. Sweep the attachment uploads left idle, now and every 15 minutes, and
//!      trim the session files that are mostly superseded lines, every 30
//!      seconds.
//!   8. Sleep on Ctrl+C, then `shutdown_async` cleanly (both connections when a
//!      bridge runtime is live).
//!
//! Because the runtime is swappable, an `adapter` change (fs <-> bridge, a new
//! `data_dir`, a bridge url/timeout) hot-reloads without a restart; the new
//! store's state is replayed through the event functions so observers stay
//! live.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Parser;
use iii_sdk::{InitOptions, register_worker};
use tokio::sync::RwLock;

use session_manager::configuration::{self, AppState, ConfigCell};
use session_manager::functions::{self, store_protocol};
use session_manager::runtime::{SessionBuildContext, build_runtime, worker_metadata};
use session_manager::trim_timer::trim_session_files;
use session_manager::{config, events, manifest, nightly};

#[derive(Parser, Debug)]
#[command(
    name = "session-manager",
    about = "Durable, reactive, branching store of typed conversation entries."
)]
struct Cli {
    /// Optional seed config.yaml used to populate `initial_value` on the
    /// first registration. The AUTHORITATIVE config is always fetched from
    /// the `configuration` worker afterward; this file only seeds it.
    #[arg(long)]
    config: Option<String>,

    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,

    #[arg(long)]
    manifest: bool,
}

/// Remove idle uploads from the live runtime's store, as long as the worker
/// runs. The first pass finds those a stopped worker left behind.
async fn sweep_uploads(state: AppState) {
    let mut every = tokio::time::interval(Duration::from_secs(15 * 60));
    loop {
        every.tick().await;
        let service = state.runtime.read().await.service.clone();
        match service.sweep_uploads().await {
            Ok(0) => {}
            Ok(removed) => tracing::info!(removed, "removed idle attachment uploads"),
            Err(e) => tracing::warn!(error = %e, "could not sweep idle attachment uploads"),
        }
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

    let cli = Cli::parse();

    if cli.manifest {
        let m = manifest::build_manifest();
        println!("{}", serde_json::to_string_pretty(&m).unwrap());
        return Ok(());
    }

    // A `--config` file only SEEDS the first registration; a failed parse
    // WARNS and falls through to None (the authoritative config comes from the
    // configuration worker). The seed IS env-expanded (`${VAR}`).
    let seed = match cli.config.as_deref() {
        Some(path) => match config::WorkerConfig::from_file(path) {
            Ok(c) => {
                tracing::info!(path = %path, "loaded seed config for initial registration");
                Some(c)
            }
            Err(e) => {
                tracing::warn!(
                    path = %path,
                    error = %e,
                    "failed to load seed config; relying on the stored configuration entry"
                );
                None
            }
        },
        None => None,
    };

    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(worker_metadata()),
            ..InitOptions::default()
        },
    ));

    // Register the schema (+ optional seed) and fetch the authoritative,
    // env-expanded config. `configuration` is a required boot dependency: a
    // failed register/fetch aborts startup.
    configuration::register_config(&iii, seed.as_ref())
        .await
        .map_err(anyhow::Error::msg)
        .context("registering session-manager configuration schema")?;
    let cfg = configuration::fetch_config(&iii)
        .await
        .map_err(anyhow::Error::msg)
        .context("loading session-manager configuration")?;
    nightly::register_setting(&iii).await;

    // The shared config snapshot the service reads list limits from per call.
    let config_cell: ConfigCell = Arc::new(RwLock::new(Arc::new(cfg.clone())));

    // The six event functions + the internal store-events feed. Both are
    // registered whatever the adapter (even when booting in bridge mode) so a
    // later bridge->fs hot-reload needs no registration. The engine keeps each
    // function's observers across a worker restart and hands them back when
    // the functions register again.
    events::register_event_functions(&iii);

    let ctx = Arc::new(SessionBuildContext {
        iii: iii.clone(),
        local_url: cli.url.clone(),
        config_cell,
    });

    // Build the initial runtime. An invalid bridge `config` (e.g. a self-
    // referential url) is fatal here — a misconfigured bridge never silently
    // falls back to a local fs store.
    let runtime = build_runtime(&cfg, &ctx)
        .map_err(anyhow::Error::msg)
        .context("building the session-manager storage runtime")?;
    let state = AppState::new(runtime, ctx);

    // Raw store protocol (served only while in fs mode), then the public
    // functions (each reads the live runtime per call), then the nightly
    // clean-up's target, the config-change observers and the config-status
    // surface. Last, the clean-up is scheduled if its setting is on.
    store_protocol::register_store_protocol(&iii, state.clone());
    functions::register_all(&iii, &state);
    nightly::register(&iii, &state);
    configuration::register_config_observer(&iii, state.clone());
    configuration::register_config_status(&iii, state.clone());
    tokio::spawn(sweep_uploads(state.clone()));
    tokio::spawn(trim_session_files(state.clone()));
    state.nightly.follow_setting(&iii).await;

    tracing::info!(
        "session-manager ready: 38 session::* functions + 6 session::on-* event functions (adapter hot-reloadable)"
    );

    tokio::signal::ctrl_c().await?;
    tracing::info!("session-manager shutting down");
    {
        let runtime = state.runtime.read().await;
        // Tokio waits for a running trim before the process ends. The nightly
        // clean-up stops here too.
        if let Some(fs_store) = &runtime.fs_store {
            fs_store.retire();
        }
        // Retire the bridge relay and remote connection too, if a bridge
        // runtime is live.
        runtime.close_bridge().await;
    }
    iii.shutdown_async().await;
    Ok(())
}
