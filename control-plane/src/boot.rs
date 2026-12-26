//! Start order (ARCHITECTURE §4.6): open the database and answer reads
//! (`starting`); observe the engine's changes; discover the providers and
//! observe their events before asking for their snapshots (`reconciling`);
//! merge; `ready`. Work that follows (a change in the engine, a gap, the
//! safety reconciliation) never blocks the answers.

use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Instant;

use iii_activity::now_ms;
use iii_sdk::{Capture, IIIClient, Source};

use crate::config::{self, PolicyConfig, SharedPolicy};
use crate::ctx::Ctx;
use crate::engine_provider::EngineProvider;
use crate::providers::{self, Discovery};
use crate::recovery;
use crate::store::Store;
use crate::types::RunState;

pub struct Booted {
    pub ctx: Arc<Ctx>,
    _reload: iii_config_client::Reload,
    _observers: Vec<iii_sdk::ObserverHandle>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Drop for Booted {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// Whether `error` says the old instance still holds this worker's name.
pub fn name_in_use(error: &anyhow::Error) -> bool {
    format!("{error:?}").contains("WORKER_NAMESPACE_CONFLICT")
}

/// Resolves with the error that stopped `iii` for good (the engine refused the
/// registration: another instance holds this worker name). The process should exit.
pub async fn refused(iii: &IIIClient) -> iii_sdk::Error {
    loop {
        if let Some(error) = iii.fatal_error() {
            return error;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

pub async fn start(iii: Arc<IIIClient>, data_dir: &Path) -> anyhow::Result<Booted> {
    let began = Instant::now();
    let store = Store::open(data_dir)?;
    crate::federation::seal::ensure_keys(&store)?;
    tracing::info!(path = %store.path().display(), machine_id = %store.machine_id()?, "control-plane database ready");

    // The functions answer from the first moment (`status` is the reference
    // of the callers' checks); the configuration, which may wait for the
    // `configuration` worker, is read after them.
    let policy: SharedPolicy = Arc::new(RwLock::new(PolicyConfig::default()));
    let (ctx, resync) = Ctx::new(store, policy.clone(), iii.clone());
    let ctx = Arc::new(ctx);
    let discovery = Arc::new(Discovery::default());
    crate::functions::register_all(&iii, &ctx);
    crate::functions::internal(&iii, &ctx, &discovery);
    crate::ui::register(&iii);

    match config::load(&iii).await {
        Ok(loaded) => *policy.write().unwrap_or_else(|e| e.into_inner()) = loaded,
        Err(error) => {
            // A registration the engine refused (the old instance still holds
            // the name) is not a missing configuration worker: stop, and let
            // the caller try again with a new connection.
            for _ in 0..8 {
                if iii.fatal_error().is_some() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
            if let Some(refused) = iii.fatal_error() {
                return Err(anyhow::Error::new(refused)
                    .context("the engine refused this worker's registration"));
            }
            tracing::error!(%error, "could not read the control-plane configuration; using the defaults")
        }
    }
    let reload = config::bind_reload(&iii, &ctx);
    reload.run().await;

    // Never blocks the start: the old state is only garbage.
    let legacy = ctx.clone();
    let engine = iii.clone();
    tokio::spawn(async move { crate::legacy::cleanup(&engine, &legacy.store).await });

    // What a sample of an earlier run put on the rows is not true any more.
    crate::resources::sample::clear_stale(&ctx);

    // 2. Observe what changes in the engine.
    let observers = vec![
        iii.observe(
            Source::function("engine::on-functions-changed").capture([Capture::Output]),
            providers::REDISCOVER_FN,
        ),
        iii.observe(
            Source::function("engine::on-workers-changed").capture([Capture::Output]),
            providers::WORKERS_CHANGED_FN,
        ),
    ];
    let mut observers = observers;
    for observer in &observers {
        if let Err(error) = observer.ready().await {
            tracing::error!(%error, "could not observe the engine's changes; providers will only be found at start");
        }
    }

    observers.push(crate::messages::brief::observe(&iii));
    observers.push(crate::federation::cloud::observe(&iii));

    // 3-9. Discover, observe before the snapshot, merge, reconcile.
    ctx.set_state(RunState::Reconciling);
    let internal = Arc::new(EngineProvider::new());
    internal.register(&ctx);
    recovery::startup(&ctx, &discovery, &internal).await;
    ctx.record_reconcile(now_ms(), began.elapsed().as_millis() as u64);
    ctx.set_state(RunState::Ready);
    crate::messages::start(&ctx);
    ctx.resources.kick.notify_one();

    let mut tasks = Vec::new();
    tasks.push(tokio::spawn(recovery::run_resync(ctx.clone(), resync)));
    let (refresh_ctx, refresh_discovery, refresh_engine) =
        (ctx.clone(), discovery.clone(), internal.clone());
    tasks.push(tokio::spawn(async move {
        loop {
            refresh_discovery.kick.notified().await;
            tokio::time::sleep(providers::DEBOUNCE).await;
            refresh_discovery.run_once(&refresh_ctx, true).await;
            crate::channels::destination::tell(&refresh_ctx).await;
            refresh_ctx.channels.told.look();
            refresh_engine.refresh(&refresh_ctx).await;
            refresh_ctx.resources.kick.notify_one();
            refresh_ctx.started.kick();
        }
    }));
    tasks.push(tokio::spawn(recovery::maintenance_loop(ctx.clone())));
    tasks.push(tokio::spawn(crate::federation::run(ctx.clone())));
    tasks.push(tokio::spawn(crate::federation::cloud::run(ctx.clone())));
    tasks.push(tokio::spawn(crate::federation::decided::run(ctx.clone())));
    tasks.push(tokio::spawn(crate::channels::run(ctx.clone())));
    tasks.push(tokio::spawn(crate::channels::told::run(ctx.clone())));
    tasks.push(tokio::spawn(crate::federation::chat::run(ctx.clone())));
    ctx.federation.kick();
    ctx.federation.cloud.kick();
    ctx.started.kick();
    tasks.push(tokio::spawn(crate::started::run(ctx.clone())));
    tasks.push(tokio::spawn(crate::resources::sample::run(ctx.clone())));
    tasks.push(tokio::spawn(recovery::safety_loop(
        ctx.clone(),
        discovery.clone(),
        internal.clone(),
    )));
    Ok(Booted {
        ctx,
        _reload: reload,
        _observers: observers,
        tasks,
    })
}
