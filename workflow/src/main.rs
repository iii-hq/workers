//! `workflow` binary entry.
//!
//! Boot sequence:
//!   1. Init tracing.
//!   2. Parse CLI. `--manifest` short-circuits to print manifest and exit.
//!   3. Connect to the local iii engine.
//!   4. Register config schema (seed = None for MVP) and fetch authoritative value.
//!   5. Build ConfigCell + Deps.
//!   6. Register every function, `workflow::start` behind a closed gate, and the
//!      console UI assets, then define the `workflow` and `workflow-notify`
//!      queues (exit on failure).
//!   7. Observe `cron::on-tick` for the sweep (retain the handle for hot-reload).
//!   8. Observe the harness: one-shot observers of on-turn-completed /
//!      hook::on-pre-call, plus hook::on-pre-generate per `inject_guidance` (each
//!      stays pending until the harness registers its function). Open the
//!      `workflow::start` gate once the stamp-reply observer is active, or after
//!      a bounded wait while the harness is absent; close it for good when the
//!      harness refuses the hook.
//!   9. Resume-scan: re-enqueue a tick for every non-terminal run (crash recovery).
//!  10. LAST: observe configuration changes so the handler closes over the
//!      fully-built snapshot cell + the sweep handle.
//!  11. Sleep on Ctrl+C, then `shutdown_async` cleanly.

use std::sync::Arc;

use anyhow::Result;
use clap::Parser;
use iii_helpers::observability::OtelConfig;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, ObserverState, register_worker};
use tokio::sync::RwLock;

use workflow::configuration::{self, ObserverHandles};
use workflow::functions::{self, ConfigCell};
use workflow::locks::WorkflowLocks;
use workflow::{manifest, state};

/// How long boot waits for the stamp-reply observer before opening the
/// `workflow::start` gate anyway.
const STAMP_READY_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Parser, Debug)]
#[command(
    name = "workflow",
    about = "Durable workflow orchestrator: fan-out, barrier, and sequential DAG execution."
)]
struct Cli {
    /// Optional seed config for the first registration only.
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

    if cli.manifest {
        let m = manifest::build_manifest();
        println!("{}", serde_json::to_string_pretty(&m).unwrap());
        return Ok(());
    }

    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: "workflow".to_string(),
                os: std::env::consts::OS.to_string(),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            otel: Some(OtelConfig::default()),
            ..InitOptions::default()
        },
    ));

    // MVP: --config seeding not wired; authoritative value comes from the
    // configuration worker.
    if cli.config.is_some() {
        tracing::warn!("--config seeding not wired in MVP; using stored/default config");
    }

    // Don't brick boot on a transient config-worker hiccup: warn and come up
    // inert on defaults, then recover on the next config-change hot-reload (same
    // resilience stance as on_config_change keeping the previous config on a
    // fetch failure). Matches the warn-and-default convention of the other
    // worker binaries in this repo.
    if let Err(e) = configuration::register_config(&iii).await {
        tracing::warn!(error = %e, "registering workflow configuration schema failed; continuing");
    }
    let cfg = match configuration::fetch_config(&iii).await {
        Ok(cfg) => cfg,
        Err(e) => {
            tracing::warn!(error = %e, "loading workflow configuration failed; using defaults");
            workflow::config::WorkerConfig::default()
        }
    };

    // Wire the state-layer RPC timeout from the authoritative config at boot
    // (kept in sync afterwards by configuration::apply_config on hot-reload).
    state::set_dispatch_timeout_ms(cfg.dispatch_timeout_ms);

    let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(cfg.clone())));
    let deps = functions::Deps {
        iii: iii.clone(),
        cfg: cell.clone(),
        locks: WorkflowLocks::default(),
        events: iii.clone(),
    };

    functions::register_all(&iii, &deps);
    // The activity provider of the local control plane: runs and their steps.
    // Before the queue define, so the function list has it when the worker boots alone.
    let start_gate = functions::StartGate::default();
    functions::register_start(&iii, &deps, start_gate.clone());
    // The activity provider of the local control plane: runs and their steps,
    // and work sent from iii cloud (`workflow::activities::start`).
    workflow::activities::register(&iii, &deps, start_gate.clone());
    workflow::ui::register(&iii);

    // Ticks and default notify ride on these queues; without them nothing runs.
    workflow::queue::ensure_workflow_queue(&iii)
        .await
        .map_err(anyhow::Error::msg)?;

    // Observe the cron sweep; retain the handle so a sweep_expression change
    // replaces it live. The guidance slot starts empty — apply_guidance below
    // fills it only when the config asks for injection.
    let sweep = configuration::observe_sweep(&iii, &cfg);
    configuration::report_sweep(sweep.clone());
    let handles = Arc::new(ObserverHandles {
        sweep: std::sync::Mutex::new(sweep),
        guidance: Default::default(),
    });

    // Observe the two always-on HARNESS functions (on-turn-completed → advance,
    // hook::on-pre-call → caller session and folder stamping). One shot: each observer stays
    // pending until the harness registers its function and becomes active
    // again across harness restarts. The pre-generate guidance hook follows
    // the `inject_guidance` config knob instead (on by default), hot-applied
    // on config changes.
    let stamp = configuration::setup_harness_hooks(&iii);
    // A refusal is final (the harness rejected the hook's args) and can come
    // after the gate opened: a harness that starts after the wait below, or
    // restarts, so start refuses every call from then on.
    let gate = start_gate.clone();
    stamp.on_state_change(move |state, reason| {
        if *state == ObserverState::Error {
            gate.refuse(reason.map_or_else(
                || "OBSERVER_ERROR".to_string(),
                |r| format!("remote error ({}): {}", r.code, r.message),
            ));
        }
    });
    configuration::apply_guidance(&iii, &handles, cfg.inject_guidance);
    // An agent call that reaches workflow::start before the stamp hook is bound
    // runs unstamped, with its own caller_fs_root. Bounded: the observer stays
    // pending while the harness is absent, and then no agent can call.
    match tokio::time::timeout(STAMP_READY_WAIT, stamp.ready()).await {
        Ok(Ok(())) => start_gate.open(),
        Ok(Err(e)) => start_gate.refuse(e.to_string()),
        Err(_) => {
            tracing::warn!("workflow::stamp-reply hook still pending; opening workflow::start");
            start_gate.open();
        }
    }

    // Crash recovery: a parked AwaitingNodes run has no enqueued tick.
    // Re-drive each non-terminal run so it can make progress.
    match state::list_runs(&iii).await {
        Ok(runs) => {
            for r in runs.iter().filter(|r| !r.status.is_terminal()) {
                if let Err(e) =
                    workflow::functions::start::enqueue_tick(&iii, &r.run_id, r.step + 1).await
                {
                    tracing::warn!(run_id = %r.run_id, error = %e, "resume-scan: re-enqueue failed");
                }
            }
        }
        Err(e) => tracing::error!(error = %e, "resume-scan: list_runs failed"),
    }

    // LAST: observe configuration changes. One serialized re-fetch closes the
    // boot gap: an update landing between the boot fetch and the observer
    // becoming active reached no one, and would otherwise stay invisible until
    // the NEXT change.
    configuration::observe_config_changes(&iii, cell, handles)
        .run()
        .await;

    tracing::info!("workflow ready");

    tokio::signal::ctrl_c().await?;
    tracing::info!("workflow shutting down");
    iii.shutdown_async().await;
    Ok(())
}
