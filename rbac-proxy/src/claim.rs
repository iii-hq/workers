//! What the proxy does when the engine refuses its functions.
//!
//! The engine refuses a function id another connected worker holds
//! (`FUNCTION_NAMESPACE_CONFLICT`). The SDK keeps the worker running and
//! reports the refusal in its log only, so [`refusals`] reads it there: a
//! `tracing` layer that picks out that one event. Asking the engine who holds
//! an id instead would be a guess: a proxy waiting for its predecessor's name,
//! or behind another proxy that renames it, sees another holder unrefused.
//! The event's fields are not an API: `iii-sdk` is pinned to one version, and
//! `tests/ids_in_use.rs` fails when an update changes them.
//!
//! At startup a refusal stops the proxy. Later, on a reconnect, it is serving
//! clients: it logs an error and keeps running.

use std::fmt::Debug;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::protocol::{FUNCTION_NAMESPACE_CONFLICT, WORKER_NAMESPACE_CONFLICT};
use iii_sdk::{CallRequest, IIIClient};
use serde_json::json;
use tokio::sync::mpsc;
use tracing::field::{Field, Visit};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::Layer;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

const CALL_TIMEOUT: Duration = Duration::from_secs(5);
const WATCH_INTERVAL: Duration = Duration::from_millis(500);

/// The function ids the engine refused, as they come.
pub struct Refusals(mpsc::UnboundedReceiver<String>);

/// The refusals, and the layer that feeds them. The layer has a filter of its
/// own, so `RUST_LOG` does not hide a refusal from the proxy.
pub fn refusals<S>() -> (Refusals, impl Layer<S>)
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    let (tx, rx) = mpsc::unbounded_channel();
    let sdk_warnings = Targets::new().with_target("iii_sdk", LevelFilter::WARN);
    (Refusals(rx), SdkLog(tx).with_filter(sdk_warnings))
}

struct SdkLog(mpsc::UnboundedSender<String>);

impl<S: tracing::Subscriber> Layer<S> for SdkLog {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        let mut refusal = Refusal::default();
        event.record(&mut refusal);
        if refusal.code == FUNCTION_NAMESPACE_CONFLICT {
            let _ = self.0.send(refusal.function_id);
        }
    }
}

#[derive(Default)]
struct Refusal {
    code: String,
    function_id: String,
}

impl Visit for Refusal {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        match field.name() {
            "code" => self.code = format!("{value:?}"),
            "function_id" => self.function_id = format!("{value:?}"),
            _ => {}
        }
    }
}

/// What to tell the operator when another worker holds this one's name.
const NAME_REFUSAL: &str = "another worker on this engine already has this worker's name; a \
    second proxy needs its own III_WORKER_NAME, III_CONFIG_NAME and --instance <name> (or \
    RBAC_PROXY_INSTANCE)";

/// What to tell the operator when another worker holds `id`.
fn id_refusal(id: &str) -> String {
    format!(
        "another worker on this engine already holds {id}, so the engine refuses it to this \
         proxy, which then misses its own configuration changes; start this proxy with an \
         instance name no other proxy uses: --instance <name> (or RBAC_PROXY_INSTANCE)"
    )
}

/// The engine refused this worker for its name. The SDK never reconnects then.
pub fn name_refusal(iii: &IIIClient) -> Option<&'static str> {
    let error = iii.fatal_error()?;
    (error.code() == Some(WORKER_NAMESPACE_CONFLICT)).then_some(NAME_REFUSAL)
}

impl Refusals {
    /// Why this proxy must stop: the engine refused the status function, just
    /// registered, or the worker.
    pub async fn at_startup(&mut self, iii: &IIIClient) -> Option<String> {
        // The engine reads a connection's messages in order, so its refusal
        // arrives before its answer to a later call. This one asks again for
        // the entry startup has read; its answer says nothing here, and
        // neither does a failure. `watch` gets a refusal that comes later.
        let entry = json!({ "id": crate::configuration::config_id() });
        let _ = iii
            .call(
                CallRequest::new("configuration::get", entry)
                    .namespace("default")
                    .timeout(CALL_TIMEOUT),
            )
            .await;
        match self.0.try_recv() {
            Ok(id) => Some(id_refusal(&id)),
            Err(_) => name_refusal(iii).map(str::to_string),
        }
    }

    /// Log an error for every later refusal, one for all ids refused together.
    pub async fn watch(mut self, iii: Arc<IIIClient>) {
        loop {
            tokio::time::sleep(WATCH_INTERVAL).await;
            if let Ok(id) = self.0.try_recv() {
                while self.0.try_recv().is_ok() {}
                tracing::error!("{}. It keeps serving meanwhile", id_refusal(&id));
            }
            if let Some(refusal) = name_refusal(&iii) {
                tracing::error!(
                    "{refusal}. This proxy keeps its listener open, but its own connection to \
                     the engine stays closed until it is restarted"
                );
                return;
            }
        }
    }
}
