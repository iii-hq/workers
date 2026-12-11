//! `ui-runtime::on-vm-event`, the stream of each VM's events to the app (app projects/worker-ui-on-engine, "The
//! VM's events"). A private function whose handler returns the event it is called with, so its observers observe
//! the event (the browser worker's pattern, `browser/src/events.rs`). The runtime emits by calling it with
//! `CallAction::Void`, one call at a time and in order, through the engine (never in-process: the SDK's report of a
//! local call drops one above 8 MiB, and a batch's base64 can be more); an observer is filed under its
//! `args.vm_id` and gets only that VM's events.
//!
//! While the engine's connection is down the SDK keeps those calls, without a bound, and sends them once it is back.
//! The pump counts what it hands over meanwhile ([`Backlog`]): past [`MAX_WAITING_EVENT_BYTES`] the sink is full,
//! and a VM with more output fails (`internal`) instead of adding to it.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use iii_sdk::errors::Error;
use iii_sdk::runtime::IIIConnectionState;
use iii_sdk::{CallAction, CallRequest, IIIClient, Keys, Match, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::runtime::EventSink;

pub const ON_VM_EVENT_FN: &str = "ui-runtime::on-vm-event";

/// The key of an observer or a call without a `vm_id` (none: a `vm_id` is never empty).
const NO_VM: &str = "";

/// Args of a `ui-runtime::on-vm-event` observer. Unknown fields are refused (`INVALID_ARGS`), so a misspelled key
/// fails at `observe`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VmEventArgs {
    /// The VM whose events to receive: the `vm_id` the app gave `ui-runtime::open`.
    pub vm_id: String,
}

/// One event of a VM. `kind` says which of the other fields it carries.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VmEvent {
    pub vm_id: String,
    /// The VM's events counted from 0.
    pub seq: u64,
    /// `batch`, `log`, `memory` or `failure`.
    pub kind: String,
    /// `batch`: one `__host_send` message, bin-v1, base64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    /// `log`: 0 debug, 1 info, 2 warn, 3 error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<i32>,
    /// `log`: the line; `failure`: one sentence for the app's failure screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// `memory`: the engine's heap, allocator overhead included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub malloc_size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_used_size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_count: Option<i64>,
    /// `failure`: `exception`, `out_of_memory`, `watchdog`, `bytecode`, `protocol`, `internal` or `lease`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
    /// `failure`: the engine's error and stack, or what else helps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

fn schema_of<T: JsonSchema>() -> Value {
    serde_json::to_value(
        schemars::r#gen::SchemaSettings::draft07()
            .into_generator()
            .into_root_schema_for::<T>(),
    )
    .unwrap_or(Value::Null)
}

/// An observer is filed under its `vm_id`; a call matches its event's `vm_id`.
fn vm_match() -> Match {
    Match::keys(
        |obs| match obs.args_value().get("vm_id").and_then(Value::as_str) {
            Some(vm_id) => Keys::from(vm_id),
            None => Keys::from(NO_VM),
        },
        |call| match call.input.get("vm_id").and_then(Value::as_str) {
            Some(vm_id) => Keys::from(vm_id),
            None => Keys::from(NO_VM),
        },
    )
}

/// Registers the event function, its match hook first so it files every observer.
pub fn register(iii: &IIIClient) {
    iii.on_observation_match_for(ON_VM_EVENT_FN, vm_match());
    let schema = schema_of::<VmEvent>();
    iii.register_function(
        ON_VM_EVENT_FN,
        // The handler passes the JSON through untouched (a batch can be megabytes of base64).
        RegisterFunction::new(|event: Value| Ok::<_, Error>(event))
            .request_format(schema.clone())
            .response_format(schema)
            .args_format::<VmEventArgs>()
            .private()
            // Through the engine: a local call's observers get its output through the SDK's report buffer, which
            // drops an item above 8 MiB, and a batch of 8 MiB is 10.7 MiB of base64.
            .local_dispatch(false)
            .description(
                "A UI VM's events for the iii app: its bin-v1 batches (base64), console lines, memory \
                 samples and its failure, each {vm_id, seq, kind, …} with one seq per VM from 0. Observe it \
                 with args {vm_id} before ui-runtime::open, delivering the output.",
            ),
    );
}

/// The [`EventSink`] of the worker: a queue drained by one task that calls the event function in order.
pub struct EventPump {
    tx: mpsc::UnboundedSender<Value>,
    iii: Arc<IIIClient>,
    backlog: Backlog,
}

impl EventPump {
    fn connected(&self) -> bool {
        self.iii.get_connection_state() == IIIConnectionState::Connected
    }
}

impl EventSink for EventPump {
    fn emit(&self, event: Value) {
        self.backlog.note(self.connected(), event_bytes(&event));
        let _ = self.tx.send(event);
    }

    fn full(&self) -> Option<String> {
        self.backlog.full(self.connected())
    }
}

/// What the events handed to the SDK while the engine's connection is down may add up to: the SDK holds them all
/// until it is back.
pub const MAX_WAITING_EVENT_BYTES: usize = 64 << 20;

/// The bytes of the events emitted since the engine's connection was last seen up (none while it is up: the SDK
/// sends what waited once it is back, then each as it comes).
#[derive(Debug, Default)]
pub struct Backlog(AtomicUsize);

impl Backlog {
    /// One event of `bytes`, emitted now.
    pub fn note(&self, connected: bool, bytes: usize) {
        if connected {
            self.clear();
        } else {
            self.0.fetch_add(bytes, Ordering::Relaxed);
        }
    }

    /// Why no more output can go out now: the engine is out of reach and [`MAX_WAITING_EVENT_BYTES`] of events
    /// wait for it.
    pub fn full(&self, connected: bool) -> Option<String> {
        if connected {
            self.clear();
            return None;
        }
        let waiting = self.0.load(Ordering::Relaxed);
        (waiting >= MAX_WAITING_EVENT_BYTES).then(|| {
            format!(
                "{waiting} bytes of events wait for the engine's connection, at most {MAX_WAITING_EVENT_BYTES}"
            )
        })
    }

    fn clear(&self) {
        // A read first: while the connection is up, the VMs' threads don't write the shared counter for each event.
        if self.0.load(Ordering::Relaxed) != 0 {
            self.0.store(0, Ordering::Relaxed);
        }
    }
}

/// What an event holds, about: its texts (a batch's base64, a log's line, a failure's message and details).
fn event_bytes(event: &Value) -> usize {
    ["data", "message", "details"]
        .iter()
        .filter_map(|k| event.get(*k).and_then(Value::as_str))
        .map(str::len)
        .sum::<usize>()
        + 128
}

impl EventPump {
    /// Starts the task (inside a tokio runtime).
    pub fn spawn(iii: Arc<IIIClient>) -> Arc<Self> {
        let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
        let pump = Arc::new(Self {
            tx,
            iii: iii.clone(),
            backlog: Backlog::default(),
        });
        tokio::spawn(async move {
            while let Some(event) = rx.recv().await {
                let res = iii
                    .call(CallRequest {
                        function_id: ON_VM_EVENT_FN.to_string(),
                        payload: event,
                        action: Some(CallAction::Void),
                        timeout_ms: None,
                    })
                    .await;
                if let Err(e) = res {
                    tracing::warn!(error = %e, "emitting a vm event failed");
                }
            }
        });
        pump
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_backlog_counts_while_the_engine_is_away() {
        let b = Backlog::default();
        b.note(false, 40 << 20);
        assert!(b.full(false).is_none());
        b.note(false, 30 << 20);
        assert!(b.full(false).is_some());
        // Back: the SDK sends what waited.
        assert!(b.full(true).is_none());
        assert!(b.full(false).is_none());
        b.note(false, 70 << 20);
        b.note(true, 1);
        assert!(b.full(false).is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_pump_is_full_while_the_engine_is_out_of_reach() {
        // Nothing listens there: the SDK keeps trying to connect, and keeps the calls meanwhile.
        let iii = Arc::new(iii_sdk::register_worker(
            "ws://127.0.0.1:1",
            iii_sdk::InitOptions::default(),
        ));
        let pump = EventPump::spawn(iii.clone());
        let data = "x".repeat(1 << 20);
        let mut sent = 0;
        while pump.full().is_none() {
            pump.emit(json!({ "vm_id": "vm-1", "seq": sent, "kind": "batch", "data": data }));
            sent += 1;
            assert!(sent <= 64, "never full");
        }
        assert_eq!(sent, 64);
        iii.shutdown_async().await;
    }
}
