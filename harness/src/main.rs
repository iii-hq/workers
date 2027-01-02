//! `harness` binary entry.
//!
//! Boot sequence (configuration.md §4c — Tier 1):
//!   1. Parse CLI. An optional `--config` YAML file only SEEDS the first
//!      registration; the authoritative config lives in the `configuration`
//!      worker.
//!   2. Connect to the local iii engine over WebSocket.
//!   3. Register the config schema (+ seed) and fetch the authoritative,
//!      env-expanded value (a required boot dependency).
//!   4. Register the observable functions the harness hosts (readiness + turn
//!      events + the hook points), each with its observer hooks set by id
//!      before it registers, so every observer is accepted through them.
//!   5. Seed the function and skill catalog caches and observe their change
//!      events, restore the Needs-you index's revision and hold the messages
//!      queued before the restart (both required), and follow the shells'
//!      background jobs.
//!   6. Register the `harness::*` functions and `harness::on-timer`.
//!      Registering `harness::turn` allows restored queue deliveries to run,
//!      but is not external readiness.
//!   7. Ensure the dedicated `harness-turn` queue exists (required; bounded
//!      retries cover queue-worker registration during stack startup).
//!   8. Observe `cron::on-tick` for the pending-call sweep (retain its handle
//!      for a live replacement) and `session::on-deleted`.
//!   9. LAST: observe `configuration::on-updated` so its handler closes over
//!      the fully-built snapshot cell + the sweep observer.
//!  10. Call `harness::on-ready`, run the boot recovery passes, observe the
//!      engine's worker changes that re-run them, then sleep on Ctrl+C and
//!      shut down cleanly. Nothing in the worker runs on a periodic timer.

use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Parser;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tokio::sync::RwLock;

use harness::configuration::{self, ConfigCell, LifecycleObservers};
use harness::deps::Deps;
use harness::events::TurnEvents;
use harness::hooks::HookRegistry;
use harness::{config, discovery, functions, manifest, queue};

/// Asset names + embedded bytes for the injected console UI; the registration
/// contract itself lives in the shared `iii-console-ui` crate.
mod ui;

#[derive(Parser, Debug)]
#[command(
    name = "harness",
    about = "Thin durable turn loop wiring session-manager, context-manager, and llm-router."
)]
struct Cli {
    /// Optional seed config.yaml for the first registration only. The
    /// authoritative config is always fetched from the configuration worker.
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
                name: harness::WORKER_NAME.to_string(),
                os: std::env::consts::OS.to_string(),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    harness::limits::shell::speaks_to(iii.address());
    debug_assert_eq!(
        iii.namespace().unwrap_or_else(|| "default".into()),
        harness::clients::engine::own_namespace()
    );

    // A `--config` file only SEEDS the first registration; a failed parse
    // WARNS and falls through to None (the authoritative value comes from the
    // configuration worker).
    let seed = match cli.config.as_deref() {
        Some(path) => match config::WorkerConfig::from_file(path) {
            Ok(c) => {
                tracing::info!(path = %path, "loaded seed config for initial registration");
                Some(c)
            }
            Err(e) => {
                tracing::warn!(path = %path, error = %e, "failed to load seed config; relying on the stored configuration entry");
                None
            }
        },
        None => None,
    };

    configuration::register_config(&iii, seed.as_ref())
        .await
        .map_err(anyhow::Error::msg)
        .context("registering harness configuration schema")?;
    // The engine answered, so the SDK's tracer provider is in place.
    harness::quiet_traces::install();
    let cfg = configuration::fetch_config(&iii)
        .await
        .map_err(anyhow::Error::msg)
        .context("loading harness configuration")?;

    // The saved-folder catalogue moved from `harness::projects` to
    // `harness::folders` (chat-projects D25): its file moves once, before any
    // function can read either store.
    harness::folders::migrate_at_start(&cfg).await;

    // The harness's own observable functions first: each sets its observer
    // hooks by id before it registers.
    let events = TurnEvents::register(&iii);
    let hooks = HookRegistry::register(&iii);

    let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(cfg.clone())));
    let functions_cell = discovery::new_cell();
    let skills_cell = harness::skills::new_cell();
    let deps = Arc::new(Deps::new(
        iii.clone(),
        cell.clone(),
        functions_cell.clone(),
        skills_cell.clone(),
        events,
        hooks,
    ));

    // The queue worker may already have restored the harness-turn consumer
    // from durable configuration. Seed discovery before registering
    // harness::turn, because target registration is what releases any held
    // delivery waiting for this worker to come back. Changes are observed
    // first, the skills' too: one that comes while a seed reads is read after it.
    let changes =
        discovery::observe_function_changes(&iii, functions_cell.clone(), cfg.dispatch_timeout_ms);
    discovery::seed(&iii, &functions_cell, cfg.dispatch_timeout_ms, &changes).await;
    harness::skills::observe_skill_changes(&iii, skills_cell.clone(), cfg.dispatch_timeout_ms);
    harness::skills::seed(&iii, &skills_cell, cfg.dispatch_timeout_ms).await;

    // Before anything serves or changes the Needs-you index
    // (`harness::needs-you::list`, the ask writers, recovery): its revision
    // counts on past the last run's. A harness that cannot read or keep the
    // kept mark does not start.
    harness::needs_you::restore_revision_at_boot(&deps)
        .await
        .context("restoring the Needs-you index's revision")?;
    // Claim the private state namespace before its first read (the next line), so
    // that read never misses the not-yet-registered `harness::state::*`.
    harness::state::claim_private_namespace_at_boot(&iii, cfg.session_timeout_ms).await;
    // Before `harness::turn` is there to read the queue.
    let mut held = harness::held_queue::hold_at_boot(&deps)
        .await
        .context("holding the messages queued before the restart")?;
    // Before a Stop or a status asks for them, and before `harness::turn` is there
    // to end or start a turn of theirs.
    held.extend(harness::limit_wait::recover(&deps).await);
    // The shells' background jobs, in their conversations: their notices, and
    // what they answer at boot and on each engine worker change. Before
    // harness::turn, as the turns it releases may start some.
    harness::background::register(&deps);
    // Whether this engine has `secrets`, for the same reason: a turn that has to
    // ask holds up its first message.
    harness::private_form::at_start(&deps).await;
    functions::register_all(&iii, &deps);
    // iii's model list is llm-router's: announce its changes as
    // `harness::harnesses::on-models-changed`.
    functions::harnesses::observe_router_changes(&iii);
    functions::harnesses::announce_changes(&iii, functions_cell);

    // Injectable console UI: content function + one `ade::ui::asset`
    // observer per asset. Ordering doesn't matter for the console side (an
    // observer stays pending until an ADE worker hosts the function), but the
    // content function must exist before an observer names it.
    ui::register(&iii);

    // The one-shot deadline: `harness::on-timer`, whose observers replay to
    // its added hook after a restart (set again at the same absolute `at` —
    // the `harness::observe` intercept resolves `in_ms` before observing).
    let _timer = harness::timer::TimerBus::register(&iii);

    // The queue consumer may restore durable jobs as soon as this definition
    // succeeds. Discovery and `harness::turn` are already ready; do not
    // observe lifecycle events or announce ready unless the queue is usable.
    queue::ensure_turn_queue(&iii, cfg.turn_queue_concurrency)
        .await
        .map_err(anyhow::Error::msg)
        .context("ensuring harness turn and deletion queues before recovery")?;

    // Observe lifecycle events and retain the handles for the worker
    // lifetime. The sweep observer is replaced when sweep_expression changes.
    let handles = Arc::new(LifecycleObservers::new(
        configuration::observe_sweep(&iii, &cfg),
        configuration::observe_session_deleted(&iii),
    ));

    // LAST: observe configuration changes.
    let _config_observer = configuration::observe_config_changes(&iii, cell, handles);

    harness::functions::delete_session_tree::recover(&deps)
        .await
        .context("recovering durable session deletions")?;
    harness::ask_store::recover(&deps)
        .await
        .context("recovering durable asks")?;
    // The Needs-you index's cards, before ready (never ready with saved
    // cards missing); its held calls follow from approval-gate in the
    // background (below).
    harness::needs_you::rebuild_asks_at_boot(&deps)
        .await
        .context("rebuilding the Needs-you index's cards")?;
    deps.events.emit_ready().await;
    harness::held_queue::announce(&deps, &held).await;
    tracing::info!(
        "harness ready: harness::* functions + observers + turn events + hook points + reactive function-registry cache"
    );

    // Cards of the iii model the person already answered by a message, left
    // open by a harness that did not settle them then (or a settle a restart
    // cut short): settled from the transcript, so they leave the Needs-you
    // index. Non-blocking: transcript reads never delay ready.
    {
        let deps = deps.clone();
        tokio::spawn(async move { harness::ask_store::heal_answered_at_boot(&deps).await });
    }

    // Background GC of durable bindings orphaned across restarts (their owner
    // session may have been deleted while this harness was down), the replay
    // that re-creates every surviving binding's observer, then the binding
    // pass: it
    // retires lifecycle-spent bindings (an unfired observer past its deadline
    // notifies its owner) and sets every other deadline as its own timer — the
    // timer, not a sweep, is what turns `expires_at` into that notice. The
    // pass re-runs on each engine worker change. Non-blocking — never delays
    // ready.
    {
        let deps = deps.clone();
        tokio::spawn(async move {
            harness::bindings::gc::run(&deps).await;
            harness::bindings::expiry::run(deps).await;
        });
    }
    // Sessions the store still reports `working` after a restart (a terminal
    // projection lost while the session-manager was down): re-derive their
    // status from the turn record. Then the liveness check of turns other
    // harnesses run, for the life of the worker. Non-blocking.
    {
        let deps = deps.clone();
        tokio::spawn(async move {
            harness::session_status::sweep(&deps).await;
            harness::functions::ext_turn::run_liveness(deps).await;
        });
    }
    // The read ledgers a pre-release build kept in one state scope move to a
    // scope per session. Non-blocking.
    {
        let deps = deps.clone();
        tokio::spawn(async move { harness::file_ledger::migrate(&deps).await });
    }
    // Orphaned-turn recovery: a `Running` turn whose step never reached the
    // queue (enqueue failed during an outage) is re-enqueued so it resumes
    // or observes its stop instead of wedging the session. One pass after
    // boot, then one per engine worker change plus known-due follow-ups.
    tokio::spawn(harness::inflight::run(deps.clone()));
    // Chats that wait for their usage limit carry on when it is back, those
    // whose time came while the harness was down now.
    tokio::spawn(harness::limit_wait::run(deps.clone()));
    // What a person queued before the restart, where the setting lets it go on.
    tokio::spawn(harness::held_queue::after_restart::run(deps.clone()));
    // Compose observers whose operation finished inside their activation window.
    harness::bindings::compose::observe_terminal_operations(&deps);
    // The engine's worker connect/disconnect/announce events: kick the
    // binding pass, the orphaned-turn pass, and (on announce) the catalog
    // refresh.
    harness::engine_events::register(&deps);
    // approval-gate's held calls in the Needs-you index: its events, and its
    // list at boot and on each engine worker change.
    harness::needs_you::approvals::register(&deps);
    // The private forms agents ask a person to fill in: what became of them,
    // and the conversations deleted while `secrets` was away.
    harness::private_form::register(&deps);
    tokio::signal::ctrl_c().await?;
    tracing::info!("harness shutting down");
    iii.shutdown_async().await;
    Ok(())
}
