//! Starts the worker on an engine.

use std::sync::Arc;
use std::time::Duration;

use iii_native_ui::NativeUiHandle;
use iii_sdk::IIIClient;

use crate::ahead::Ahead;
use crate::browser::Chromium;
use crate::config::Config;
use crate::configuration::Configuration;
use crate::error::Res;
use crate::folder::keep::HALF_WRITTEN;
use crate::harness::Harnesses;
use crate::page::fetch::Google;
use crate::watch::Watch;
use crate::worker::{Others, Worker};
use crate::{events, functions, native_ui};

/// How often what is no longer kept is deleted.
const SWEEP: Duration = Duration::from_secs(24 * 60 * 60);
/// How often the canvases on which something is going on are looked at.
const LOOK: Duration = Duration::from_secs(2);
/// How often all of them are: what changed on disk is found, and rounds that
/// end by themselves end.
const TOUR: Duration = Duration::from_secs(30);

/// Keep it for the life of the worker.
pub struct Boot {
    pub worker: Arc<Worker>,
    _native_ui: NativeUiHandle,
}

/// Registers everything. `settings` say where the canvases are.
pub fn start(iii: &Arc<IIIClient>, settings: Config) -> Res<Boot> {
    let others = Others {
        fetch: Arc::new(Google::new()),
        browser: Arc::new(Chromium(iii.clone())),
        agents: Arc::new(Harnesses::new(iii.clone())),
        keeper: Arc::new(Configuration(iii.clone())),
    };
    let worker = Worker::new(settings, others)?;
    events::register(iii, &worker);
    functions::register(iii, &worker);
    let native_ui = native_ui::register(iii);
    keep_up(&worker);
    Ok(Boot {
        worker,
        _native_ui: native_ui,
    })
}

/// What happens by itself: rounds that end, and old bytes that go.
fn keep_up(worker: &Arc<Worker>) {
    let looking = worker.clone();
    tokio::spawn(async move {
        let mut turns = tokio::time::interval(TOUR);
        loop {
            turns.tick().await;
            if let Err(refusal) = looking.off_thread(|store| store.settle_all()).await {
                tracing::warn!("open rounds weren't looked at: {refusal}");
            }
            // Somebody may have added the browser worker, or installed Chrome.
            if looking.pictures.wants_browser() {
                looking.readiness().await;
            }
        }
    });
    Ahead::follow(worker);
    let mut watch = Watch::new(worker.clone());
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(LOOK).await;
            watch.look().await;
        }
    });
    let cleaning = worker.clone();
    tokio::spawn(async move {
        // What the last run left half written when it was killed, once it is
        // surely nobody's.
        tokio::time::sleep(Duration::from_millis(HALF_WRITTEN as u64 + 1_000)).await;
        match cleaning.off_thread(|store| store.sweep_halves()).await {
            Ok(0) => {}
            Ok(count) => tracing::info!(count, "half written files of the last run were deleted"),
            Err(refusal) => tracing::warn!("half written files stay: {refusal}"),
        }
    });
    let sweeping = worker.clone();
    tokio::spawn(async move {
        let mut days = tokio::time::interval(SWEEP);
        loop {
            days.tick().await;
            let keep = sweeping.settings().keep_days;
            match sweeping.off_thread(move |store| store.sweep(keep)).await {
                Ok(0) => {}
                Ok(count) => tracing::info!(count, "bytes of old rounds were deleted"),
                Err(refusal) => tracing::warn!("old rounds weren't swept: {refusal}"),
            }
        }
    });
}
