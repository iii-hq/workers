//! Boot.
//!
//! Order matters and is asserted by a test: the **interface** — functions,
//! the event functions, the configuration doorbell — registers before the
//! durable dependencies are claimed. Release interface capture boots this
//! binary against an isolated engine that has no `database` and no `queue`
//! and expects a non-empty surface within seconds, so claiming the store
//! first would hang the capture and hide the worker from the registry.
//!
//! The dependencies are then claimed in the background, and ingest stays
//! closed until they answer (`sentinel::status.enabled`). A recovery loop
//! reconciles the observers with the live configuration every thirty
//! seconds and sweeps investigations whose doorbell never rang.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use clap::Parser;
use iii_helpers::observability::OtelConfig;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{IIIClient, InitOptions, register_worker};
use sentinel::events::Emitter;
use sentinel::handover::Handover;
use sentinel::iii_runtime::harness::{IiiEngineWindow, IiiHarness};
use sentinel::iii_runtime::{
    Checkouts, IiiDb, IiiGate, IiiJudge, IiiRegistry, IiiTelemetry, IngestQueue, Runtime,
};
use sentinel::ingest::{Ingest, ring::PhantomRing};
use sentinel::investigation::Investigations;
use sentinel::investigation::proxies::Proxies;
use sentinel::normalize::Normalizer;
use sentinel::observers::Observers;
use sentinel::registry::Registry;
use sentinel::service::Service;
use sentinel::store::Store;
use sentinel::triage::Triage;
use sentinel::{
    Counters, IngestJob, Redactor, configuration, dependencies, events, functions, manifest,
};
use tokio::sync::RwLock;

/// How often the observers are reconciled and stale work is swept.
const RECOVERY_INTERVAL: Duration = Duration::from_secs(30);
/// How long the parked-log sweep waits to try again while the store is not
/// ready or cannot be read.
const JOIN_SWEEP_INTERVAL: Duration = Duration::from_millis(500);
/// Parked logs promoted per sweep.
const JOIN_SWEEP_BATCH: usize = 100;
/// How often groups due for triage are looked at.
const TRIAGE_INTERVAL: Duration = Duration::from_secs(60);
/// Ingest jobs in flight. Four traces at a time keeps up with a burst
/// without turning it into database contention.
const INGEST_CONCURRENCY: u32 = 4;

#[derive(Debug, Parser)]
#[command(
    name = "sentinel",
    about = "Error monitoring for iii: group failures, freeze the evidence, investigate with the harness"
)]
struct Cli {
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    #[arg(long)]
    manifest: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.manifest {
        println!(
            "{}",
            serde_json::to_string_pretty(&manifest::build_manifest())
                .expect("manifest must serialize")
        );
        return Ok(());
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    // Before anything registers: the SDK hands every invocation to the
    // single-threaded runtime on its connection thread, and the ingest
    // pipeline is heavy enough to starve the socket its own calls answer on.
    sentinel::offload::install(tokio::runtime::Handle::current());

    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                name: sentinel::WORKER_NAME.into(),
                os: std::env::consts::OS.into(),
                description: Some(manifest::DESCRIPTION.into()),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            // Named explicitly: the SDK would otherwise report the binary's
            // file name as `service.name`, and this worker attributes errors
            // by service name — including its own, which it must recognise to
            // avoid ingesting itself.
            otel: Some(OtelConfig {
                service_name: Some(sentinel::WORKER_NAME.into()),
                service_version: Some(env!("CARGO_PKG_VERSION").into()),
                ..OtelConfig::default()
            }),
            ..InitOptions::default()
        },
    ));

    let (config, config_error) = configuration::register_and_fetch_until_ready(&iii).await;
    let cell: sentinel::ConfigCell = Arc::new(RwLock::new(Arc::new(config)));
    let error_cell: sentinel::ConfigErrorCell = Arc::new(RwLock::new(config_error));
    let counters = Arc::new(Counters::default());
    let ring = Arc::new(PhantomRing::default());
    let runtime = Runtime::new(iii.clone(), ring.clone());

    let database = cell.read().await.database.clone();
    let store = Arc::new(Store::new(IiiDb::new(runtime.clone(), database)));
    let telemetry = Arc::new(IiiTelemetry::new(runtime.clone()));
    let registry = Arc::new(Registry::new(
        IiiRegistry::new(runtime.clone()),
        Duration::from_millis(cell.read().await.workers_ttl_ms),
    ));
    let queue = Arc::new(IngestQueue::new(runtime.clone(), INGEST_CONCURRENCY));
    let handover = Arc::new(Handover::new(queue.clone(), counters.clone()));
    let emitter = Emitter::new(iii.clone());
    let checkouts = Arc::new(Checkouts::new(cell.clone()));
    let investigations = Arc::new(Investigations::new(
        store.clone(),
        Arc::new(IiiHarness::new(runtime.clone())),
        checkouts.clone(),
        cell.clone(),
    ));
    let proxies = Arc::new(Proxies::new(
        Arc::new(IiiEngineWindow::new(runtime.clone())),
        cell.clone(),
    ));

    let triage = Arc::new(Triage::new(
        store.clone(),
        registry.clone(),
        Arc::new(IiiJudge::new(runtime.clone())),
    ));

    let deps = Arc::new(functions::Deps {
        config: cell.clone(),
        config_error: error_cell.clone(),
        counters: counters.clone(),
        store: store.clone(),
        service: Arc::new(Service::new(store.clone(), telemetry.clone())),
        ingest: Arc::new(Ingest::new(
            store.clone(),
            telemetry.clone(),
            registry.clone(),
            checkouts,
            counters.clone(),
            ring.clone(),
        )),
        investigations: investigations.clone(),
        proxies,
        handover: handover.clone(),
        gate: Arc::new(IiiGate::new(runtime.clone())),
        emitter,
    });

    events::register_functions(&iii);
    functions::register_all(&iii, &deps);
    // The page registers with the interface, before the durable claim: a
    // console that can see the worker must be able to see its page.
    sentinel::ui::register(&iii);
    // Kept: the handle holds the function the iii app reads.
    let _native_ui = sentinel::native_ui::register(&iii);

    let observers = Observers::default();
    // One extra pass closes the boot gap: an update that landed between the
    // fetch above and this observer becoming active reached no one.
    configuration::observe_reload(&iii, cell.clone(), error_cell.clone())
        .run()
        .await;

    let readiness = tokio::spawn(claim_dependencies(
        iii.clone(),
        store.clone(),
        queue.clone(),
        counters.clone(),
        cell.clone(),
        observers.clone(),
        deps.clone(),
    ));
    let sweeper = tokio::spawn(sweep_parked_logs(
        store.clone(),
        handover.clone(),
        counters.clone(),
    ));
    let handing = tokio::spawn(async move { handover.run().await });
    let triager = tokio::spawn(sweep_triage(triage, counters.clone(), cell.clone()));

    tracing::info!(
        config_id = configuration::config_id(),
        "sentinel ready; ingest opens when the store and queue answer"
    );
    tokio::signal::ctrl_c().await?;
    readiness.abort();
    sweeper.abort();
    handing.abort();
    triager.abort();
    iii.shutdown_async().await;
    Ok(())
}

/// Claim the durable dependencies, then keep the observers in step with the
/// configuration and the investigations honest.
#[allow(clippy::too_many_arguments)]
async fn claim_dependencies(
    iii: Arc<IIIClient>,
    store: Arc<Store<IiiDb>>,
    queue: Arc<IngestQueue>,
    counters: Arc<Counters>,
    config: sentinel::ConfigCell,
    observers: Observers,
    deps: Arc<functions::Deps<IiiRegistry>>,
) {
    dependencies::claim(store.clone(), queue, counters).await;
    tokio::spawn(rescan_store(store, config.clone()));

    let mut interval = tokio::time::interval(RECOVERY_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        let snapshot = config.read().await.clone();
        observers.reconcile(&iii, &snapshot);
        deps.counters
            .set_watching(observers.observing(), sentinel::ids::now_ms());
        // A doorbell that never rang — the harness restarted, its observer
        // was still pending — would otherwise leave a first pass running
        // forever.
        let events = deps.investigations.reconcile().await;
        functions::broadcast(&deps, events).await;
        interval.tick().await;
    }
}

/// Take out of the store what an older redactor let in, once.
async fn rescan_store(store: Arc<Store<IiiDb>>, config: sentinel::ConfigCell) {
    let config = config.read().await.clone();
    let redactor = Redactor::new(&config.redaction.patterns).unwrap_or_default();
    let normalizer = Normalizer::new(&config.fingerprint.identity_numbers);
    match sentinel::rescan::rescan(&store, &redactor, &normalizer).await {
        Ok(0) => {}
        Ok(rows) => tracing::info!(rows, "redacted what an older version had stored"),
        // The next start picks it up again.
        Err(error) => tracing::warn!(%error, "could not go through the store again"),
    }
}

/// Promote the logs whose wait for a span has run out.
async fn sweep_parked_logs(
    store: Arc<Store<IiiDb>>,
    handover: Arc<Handover>,
    counters: Arc<Counters>,
) {
    loop {
        if !counters.is_ready() {
            tokio::time::sleep(JOIN_SWEEP_INTERVAL).await;
            continue;
        }
        let due = match store.next_due_pending_logs(JOIN_SWEEP_BATCH).await {
            Ok(due) => due,
            Err(error) => {
                tracing::warn!(%error, "could not read the parked logs");
                tokio::time::sleep(JOIN_SWEEP_INTERVAL).await;
                continue;
            }
        };
        for pending in due {
            let job = IngestJob::Promote {
                trace_id: pending.trace_id.clone().unwrap_or_else(|| "-".into()),
                occurrence_id: pending.id.clone(),
            };
            // The row stays due until it is promoted, so one the queue does
            // not take now is found again.
            handover.hand(job).await;
        }
    }
}

/// Label the groups whose triage is due.
async fn sweep_triage(
    triage: Arc<Triage<IiiDb, IiiRegistry>>,
    counters: Arc<Counters>,
    config: sentinel::ConfigCell,
) {
    let mut interval = tokio::time::interval(TRIAGE_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        if !counters.is_ready() {
            continue;
        }
        let snapshot = config.read().await.clone();
        match triage.sweep(&snapshot, sentinel::ids::now_ms()).await {
            Ok(0) => {}
            Ok(labelled) => tracing::info!(labelled, "triaged groups"),
            Err(error) => tracing::warn!(%error, "could not triage groups"),
        }
    }
}
