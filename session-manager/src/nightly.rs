//! When old tool output is deleted: once a night, while it is switched on. The
//! deleting itself is in `service/delete_output.rs`.
//!
//! **The switch** is a small file in the data folder ([`switch`]), read again
//! before each pass and each chat. Two functions write it
//! ([`crate::functions::tool_output_deletion`]).
//!
//! Only an activation of our own cron observer starts a pass.

pub mod switch;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use async_trait::async_trait;
use iii_sdk::errors::Error;
use iii_sdk::protocol::Activation;
use iii_sdk::{
    CallRequest, Caller, Capture, IIIClient, ObserverHandle, ObserverState, RegisterFunction,
    Source,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cleanup::{MIN_TRANSCRIPT_BYTES, Others};
use crate::configuration::AppState;
use crate::error::SessionError;
use crate::functions::tool_output_report::{Count, DeletionPass};
use crate::service::{Clock, SystemClock};
use crate::store::Connected;
use switch::Switch;

/// The target of the nightly observer.
pub const TICK_FN: &str = "session::tool-output::on-night";
const CRON_ON_TICK_FN: &str = "cron::on-tick";
/// 03:00 UTC, the one zone `cron::on-tick` has. A night the cron worker was not
/// running is not made up for. Its timer stands still while the computer
/// sleeps, so the tick can come hours late, in the day.
const NIGHTLY: &str = "0 0 3 * * *";

const CALL_TIMEOUT_MS: u64 = 10_000;

/// The workers a pass asks, over the worker's client.
struct Engine(Arc<IIIClient>);

#[async_trait]
impl Others for Engine {
    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, String> {
        self.0
            .call(CallRequest {
                function_id: function_id.to_string(),
                payload,
                action: None,
                timeout_ms: Some(CALL_TIMEOUT_MS),
            })
            .await
            .map_err(|e| e.to_string())
    }

    fn connected(&self) -> Connected {
        crate::trim_timer::connected(&self.0)
    }
}

/// Shared by every runtime built for this worker.
#[derive(Default)]
pub struct Nightly {
    /// Reports and passes take turns. The guard holds the last pass.
    pub(crate) whole_store: tokio::sync::Mutex<Option<DeletionPass>>,
    /// A quick re-enable must not restart a pass that was told to stop.
    stops: AtomicU64,
    /// Serializes switch changes, scheduling and the final file swap.
    pub(crate) observer: tokio::sync::Mutex<Option<ObserverHandle>>,
}

/// Follow the current folder at boot and after a storage change.
pub async fn follow(state: &AppState) {
    let mut observer = state.ctx.nightly.observer.lock().await;
    let on = switch::is_on(state.runtime.read().await.store.data_dir());
    match_observer(&state.ctx.iii, &mut observer, on).await;
}

/// Keep the runtime in place until the switch is written.
pub(crate) async fn set(
    state: &AppState,
    agreed: Option<&Value>,
    by: &Caller,
) -> Result<(Option<Switch>, Option<Count>), SessionError> {
    let mut observer = state.ctx.nightly.observer.lock().await;
    if agreed.is_none() {
        // First of all: a pass stops even when the record cannot be written.
        state.ctx.nightly.stops.fetch_add(1, Ordering::SeqCst);
    }
    let runtime = state.runtime.read().await;
    let dir = runtime.store.data_dir().ok_or_else(|| {
        SessionError::InvalidRequest(
            "this session-manager stores its chats in another one: switch the nightly deletion there".into()
        )
    })?;
    let count = agreed
        .map(|numbers| runtime.service.agreed_count(numbers))
        .transpose()?;
    let on = count.is_some();
    let before = switch::read(dir);
    if before.as_ref().is_none_or(|record| record.on != on) {
        let counted = count.as_ref().map(|count| count.numbers.clone());
        switch::write(dir, counted, SystemClock.now_ms(), by)?;
    }
    let after = switch::read(dir);
    drop(runtime);
    let is_on = after.as_ref().is_some_and(|record| record.on);
    if is_on != before.is_some_and(|record| record.on) {
        tracing::info!(
            on = is_on,
            worker_id = by.worker_id.as_deref().unwrap_or("unknown"),
            worker_name = by.worker_name.as_deref().unwrap_or("unknown"),
            "nightly deletion of old tool output changed"
        );
    }
    match_observer(&state.ctx.iii, &mut observer, is_on).await;
    Ok((after, count))
}

async fn match_observer(iii: &IIIClient, observer: &mut Option<ObserverHandle>, on: bool) {
    if on && observer.is_none() {
        let handle = iii.observe(tick_source(), TICK_FN);
        handle.on_state_change(|state, reason| {
            if *state == ObserverState::Error {
                tracing::warn!(reason = ?reason, "the nightly clean-up cannot be scheduled");
            }
        });
        *observer = Some(handle);
        tracing::info!(schedule = NIGHTLY, "old tool output is deleted each night");
    } else if !on && let Some(handle) = observer.take() {
        let _ = handle.dispose().await;
        tracing::info!("old tool output is no longer deleted");
    }
}

impl Nightly {
    pub(crate) fn stop_count(&self) -> u64 {
        self.stops.load(Ordering::SeqCst)
    }

    /// Whether an invocation is a delivery to the nightly observer.
    async fn is_own_tick(&self, activation: Option<&Activation>) -> bool {
        let observer = self.observer.lock().await;
        match (activation, observer.as_ref()) {
            (Some(activation), Some(own)) => activation.observer_id == own.id(),
            _ => false,
        }
    }
}

fn tick_source() -> Source {
    Source::function(CRON_ON_TICK_FN)
        .args(json!({ "expression": NIGHTLY }))
        .capture([Capture::Output])
}

/// What the observer delivers. Nothing in it is read: a caller could send it
/// too.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct NightTick {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct NightTickResponse {
    /// Whether a pass was started: only for a delivery to the worker's own
    /// observer of `cron::on-tick`, never for a call.
    pub started: bool,
}

/// Register [`TICK_FN`].
pub fn register(iii: &Arc<IIIClient>, state: &AppState) {
    let state = state.clone();
    iii.register_function(
        TICK_FN,
        RegisterFunction::new_async(move |_tick: NightTick| {
            let state = state.clone();
            async move {
                let started = on_night(&state).await;
                Ok::<NightTickResponse, Error>(NightTickResponse { started })
            }
        })
        .description(
            "Internal: the target of the worker's own nightly observer of cron::on-tick, which \
             exists only while the clean-up of old tool output is switched on. A call does \
             nothing.",
        )
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );
}

/// Start a pass if this invocation is the nightly tick. It runs on by itself,
/// since it can take hours.
async fn on_night(state: &AppState) -> bool {
    let stops = state.ctx.nightly.stop_count();
    let activation = iii_sdk::current_invocation().and_then(|ctx| ctx.activation);
    if !state.ctx.nightly.is_own_tick(activation.as_ref()).await {
        return false;
    }
    let (service, sink) = {
        let runtime = state.runtime.read().await;
        (runtime.service.clone(), runtime.sink.clone())
    };
    let engine = Engine(state.ctx.iii.clone());
    tokio::spawn(async move {
        service
            .delete_old_tool_output_since(&engine, sink.as_ref(), MIN_TRANSCRIPT_BYTES, stops)
            .await;
    });
    true
}

#[cfg(test)]
mod tests;
