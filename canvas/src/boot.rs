//! Starts the worker on an engine.

use std::sync::Arc;
use std::time::Duration;

use iii_native_ui::NativeUiHandle;
use iii_sdk::IIIClient;

use crate::agent::Nobody;
use crate::browser::Chromium;
use crate::config::Config;
use crate::configuration::Configuration;
use crate::error::Res;
use crate::page::fetch::Google;
use crate::worker::{Others, Worker};
use crate::{events, functions, native_ui};

/// How often what is no longer kept is deleted.
const SWEEP: Duration = Duration::from_secs(24 * 60 * 60);
/// A round that ends by itself is told of within this long.
const LOOK: Duration = Duration::from_secs(30);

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
        agents: Arc::new(Nobody),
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
        let mut turns = tokio::time::interval(LOOK);
        loop {
            turns.tick().await;
            if let Err(refusal) = looking.off_thread(|store| store.settle_all()).await {
                tracing::warn!("open rounds weren't looked at: {refusal}");
            }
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
