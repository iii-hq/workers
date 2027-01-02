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
use sentinel::observers::Observers;
use sentinel::registry::Registry;
use sentinel::service::Service;
use sentinel::store::Store;
use sentinel::triage::Triage;
use sentinel::{Counters, Db, IngestJob, configuration, dependencies, events, functions, manifest};
use tokio::sync::RwLock;

/// How often the observers are reconciled and stale work is swept.
const RECOVERY_INTERVAL: Duration = Duration::from_secs(30);
/// How long the parked-log sweep waits between passes, so that a row which
/// stays due whatever the store does costs two passes a second and no more.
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
    configuration::observe_reload(&iii, cell.clone(), error_cell.clone(), counters.clone())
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
    dependencies::claim(store.clone(), queue, counters.clone()).await;
    tokio::spawn(sentinel::rescan::keep(store, config.clone(), counters));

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

/// Promote the logs whose wait for a span has run out.
async fn sweep_parked_logs<D: Db>(
    store: Arc<Store<D>>,
    handover: Arc<Handover>,
    counters: Arc<Counters>,
) {
    loop {
        tokio::time::sleep(JOIN_SWEEP_INTERVAL).await;
        if !counters.is_ready() {
            continue;
        }
        let due = match store.next_due_pending_logs(JOIN_SWEEP_BATCH).await {
            Ok(due) => due,
            Err(error) => {
                tracing::warn!(%error, "could not read the parked logs");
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
        // Until then a group may still hold a secret, and a judge reads it.
        if !counters.is_ready() || !counters.may_jobs_go() {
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use async_trait::async_trait;
    use sentinel::handover::{JobQueue, QueueDepth};
    use sentinel::{NamedRow, SentinelError, Statement, StepResult};
    use serde_json::{Value, json};

    use super::*;

    /// A parked log that is due whatever is written to it.
    struct StuckDb {
        claimed: u64,
        passes: Arc<AtomicU64>,
    }

    #[async_trait]
    impl Db for StuckDb {
        async fn query(&self, sql: &str, _: Vec<Value>) -> Result<Vec<NamedRow>, SentinelError> {
            let row = if sql.contains("MIN(join_deadline_ms)") {
                self.passes.fetch_add(1, Ordering::Relaxed);
                json!({ "deadline": 1 })
            } else {
                json!({ "id": "occ_stuck" })
            };
            // A paused clock only moves while the sweep waits for something.
            tokio::time::sleep(Duration::from_millis(1)).await;
            Ok(vec![row.as_object().cloned().unwrap()])
        }
        async fn execute(&self, _: &str, _: Vec<Value>) -> Result<u64, SentinelError> {
            Ok(self.claimed)
        }
        async fn transaction(&self, _: &[Statement]) -> Result<Vec<StepResult>, SentinelError> {
            unreachable!("the sweep writes one statement")
        }
    }

    #[derive(Default)]
    struct CountingQueue(AtomicU64);

    #[async_trait]
    impl JobQueue for CountingQueue {
        async fn enqueue(&self, _: &IngestJob) -> Result<(), SentinelError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
        async fn depth(&self) -> Result<Option<QueueDepth>, SentinelError> {
            Ok(None)
        }
    }

    /// How many passes the sweep makes over a stuck row in ten seconds, and how
    /// many jobs it hands on.
    async fn ten_seconds_of_sweeping(claimed: u64) -> (u64, u64) {
        let passes = Arc::new(AtomicU64::new(0));
        let store = Arc::new(Store::new(StuckDb {
            claimed,
            passes: passes.clone(),
        }));
        let queue = Arc::new(CountingQueue::default());
        let counters = Arc::new(Counters::default());
        counters.mark_ready();
        let handover = Arc::new(Handover::new(queue.clone(), counters.clone()));
        let sweep = sweep_parked_logs(store, handover, counters);
        tokio::time::timeout(Duration::from_secs(10), sweep)
            .await
            .expect_err("the sweep never ends");
        (
            passes.load(Ordering::Relaxed),
            queue.0.load(Ordering::Relaxed),
        )
    }

    #[tokio::test(start_paused = true)]
    async fn a_row_that_stays_due_is_handed_on_at_most_once_an_interval() {
        let (passes, handed) = ten_seconds_of_sweeping(1).await;
        assert!((2..=20).contains(&passes), "{passes} passes");
        assert_eq!(handed, passes);
    }

    #[tokio::test(start_paused = true)]
    async fn a_row_that_cannot_be_claimed_is_looked_at_once_an_interval_and_never_handed_on() {
        let (passes, handed) = ten_seconds_of_sweeping(0).await;
        assert!((2..=20).contains(&passes), "{passes} passes");
        assert_eq!(handed, 0);
    }
}
