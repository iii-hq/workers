//! `ui-runtime::on-vm-event`, the stream of each VM's events to the app (app projects/worker-ui-on-engine, "The
//! VM's events"). A private function whose handler returns the event it is called with, so its observers observe
//! the event (the browser worker's pattern, `browser/src/events.rs`). The runtime emits by calling it with
//! `CallAction::Void`, one call at a time and in order, through the engine (never in-process: the SDK's report of a
//! local call drops one above 8 MiB, and a batch's base64 can be more); an observer is filed under its
//! `args.vm_id` and gets only that VM's events.
//!
//! A `void` call only queues the event in the SDK, without a bound, whether the engine's connection is up (its
//! writer sends them as fast as the link takes them) or down (they wait for the next one). So the pump keeps a
//! [`Window`] of the bytes emitted and not yet known to be in the engine: behind the events it sends, it calls
//! [`FENCE_FN`] (not `void`), whose answer comes back once the engine has read every frame this worker sent before
//! it (one connection, read in order), and takes those events off. Past [`MAX_EVENT_BYTES_IN_FLIGHT`] the sink is
//! full, and a VM with more output fails (`internal`) instead of adding to it.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, Keys, Match, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};

use crate::runtime::EventSink;

pub const ON_VM_EVENT_FN: &str = "ui-runtime::on-vm-event";

/// The pump's fence: a private function that answers null. Its answer means the engine has read what this worker
/// sent before the call.
pub const FENCE_FN: &str = "ui-runtime::fence";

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
    iii.register_function(
        FENCE_FN,
        RegisterFunction::new(|_: Value| Ok::<_, Error>(Value::Null))
            .private()
            .observable(false)
            // Through the engine, behind the events: answered in-process it would prove nothing.
            .local_dispatch(false)
            .description(
                "ui-runtime's own: answers null, once the engine has read the events ui-runtime sent before it.",
            ),
    );
}

/// The [`EventSink`] of the worker: a queue drained by one task that calls the event function in order, and a
/// second task that sends the fences.
pub struct EventPump {
    tx: mpsc::UnboundedSender<(Value, usize)>,
    window: Arc<Window>,
}

impl EventSink for EventPump {
    fn emit(&self, event: Value) {
        let bytes = event_bytes(&event);
        self.window.emitted(bytes);
        let _ = self.tx.send((event, bytes));
    }

    fn full(&self) -> Option<String> {
        self.window.full()
    }
}

impl EventPump {
    /// Starts the tasks (inside a tokio runtime).
    pub fn spawn(iii: Arc<IIIClient>) -> Arc<Self> {
        let (tx, mut rx) = mpsc::unbounded_channel::<(Value, usize)>();
        let window = Arc::new(Window::default());
        let pump = Arc::new(Self {
            tx,
            window: window.clone(),
        });
        {
            let iii = iii.clone();
            let window = window.clone();
            tokio::spawn(async move {
                while let Some((event, bytes)) = rx.recv().await {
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
                    // In the SDK's queue now, ahead of any fence sent after this.
                    window.sent(bytes);
                }
            });
        }
        tokio::spawn(fences(window, move || {
            let iii = iii.clone();
            async move {
                iii.call(CallRequest {
                    function_id: FENCE_FN.to_string(),
                    payload: json!({}),
                    action: None,
                    timeout_ms: Some(FENCE_TIMEOUT.as_millis() as u64),
                })
                .await
                .map(drop)
                .map_err(|e| e.to_string())
            }
        }));
        pump
    }
}

/// What the events emitted and not yet known to be in the engine may add up to.
pub const MAX_EVENT_BYTES_IN_FLIGHT: usize = 64 << 20;

/// How long a fence may take: one waits behind every frame queued before it, and across a reconnect.
const FENCE_TIMEOUT: Duration = Duration::from_secs(30);

/// The pause after a fence that failed (a timeout, or the worker refused for good), before the next one.
const FENCE_RETRY: Duration = Duration::from_secs(1);

/// The bytes of the events emitted and not yet known to be in the engine: in the pump's queue, in the SDK's, on
/// their way. Each count only grows; a fence's answer moves `confirmed` up to the `sent` it was sent after.
#[derive(Debug, Default)]
pub struct Window {
    emitted: AtomicUsize,
    /// Of those, the bytes the pump has handed to the SDK, in order.
    sent: AtomicUsize,
    /// Of those, the bytes behind a fence that came back.
    confirmed: AtomicUsize,
    /// Wakes the fences when `sent` grew.
    sent_more: Notify,
}

impl Window {
    /// An event of `bytes`, emitted now.
    pub fn emitted(&self, bytes: usize) {
        self.emitted.fetch_add(bytes, Ordering::Relaxed);
    }

    /// An event of `bytes`, handed to the SDK now.
    pub fn sent(&self, bytes: usize) {
        self.sent.fetch_add(bytes, Ordering::Release);
        self.sent_more.notify_one();
    }

    /// What the emitted events not yet behind an answered fence hold.
    pub fn in_flight(&self) -> usize {
        let emitted = self.emitted.load(Ordering::Relaxed);
        emitted.saturating_sub(self.confirmed.load(Ordering::Relaxed))
    }

    /// Why no more output can go out now: [`MAX_EVENT_BYTES_IN_FLIGHT`] of events are on their way to the engine.
    pub fn full(&self) -> Option<String> {
        let in_flight = self.in_flight();
        (in_flight >= MAX_EVENT_BYTES_IN_FLIGHT).then(|| {
            format!(
                "{in_flight} bytes of events not yet taken by the engine, at most {MAX_EVENT_BYTES_IN_FLIGHT}"
            )
        })
    }
}

/// Sends a fence (`call`) after what the pump has sent, one at a time, while some of it isn't behind one that came
/// back. Runs for good.
pub async fn fences<F, Fut>(window: Arc<Window>, call: F)
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    loop {
        let mark = window.sent.load(Ordering::Acquire);
        if mark <= window.confirmed.load(Ordering::Relaxed) {
            // A `sent` since the load left a permit: no wake is lost.
            window.sent_more.notified().await;
            continue;
        }
        match call().await {
            Ok(()) => {
                window.confirmed.fetch_max(mark, Ordering::Relaxed);
            }
            Err(e) => {
                tracing::warn!(error = %e, "the event pump's fence failed; output stays counted until one comes back");
                tokio::time::sleep(FENCE_RETRY).await;
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;
    use tokio::sync::{Semaphore, watch};

    const MIB: usize = 1 << 20;

    async fn until(what: &str, f: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !f() {
            assert!(Instant::now() < end, "{what}");
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    #[tokio::test]
    async fn the_window_counts_until_a_fence_after_them_comes_back() {
        let window = Arc::new(Window::default());
        // A fence comes back when the test lets it.
        let answers = Arc::new(Semaphore::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        tokio::spawn(fences(window.clone(), {
            let (answers, calls) = (answers.clone(), calls.clone());
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                let answers = answers.clone();
                async move {
                    answers.acquire().await.unwrap().forget();
                    Ok(())
                }
            }
        }));
        window.emitted(40 * MIB);
        window.sent(40 * MIB);
        until("a fence", || calls.load(Ordering::SeqCst) == 1).await;
        window.emitted(30 * MIB);
        assert!(window.full().is_some());
        window.sent(30 * MIB);
        // The first fence covers the first event only.
        answers.add_permits(1);
        until("the first back", || window.in_flight() == 30 * MIB).await;
        assert!(window.full().is_none());
        until("a second fence", || calls.load(Ordering::SeqCst) == 2).await;
        answers.add_permits(1);
        until("the second back", || window.in_flight() == 0).await;
        // Nothing more to cover: no more fences.
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_failed_fence_covers_nothing() {
        let window = Arc::new(Window::default());
        let calls = Arc::new(AtomicUsize::new(0));
        tokio::spawn(fences(window.clone(), {
            let calls = calls.clone();
            move || {
                let n = calls.fetch_add(1, Ordering::SeqCst);
                async move {
                    if n == 0 {
                        Err("timeout".into())
                    } else {
                        Ok(())
                    }
                }
            }
        }));
        window.emitted(MIB);
        window.sent(MIB);
        until("a fence", || calls.load(Ordering::SeqCst) == 1).await;
        assert_eq!(window.in_flight(), MIB);
        until("the next one back", || window.in_flight() == 0).await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    /// A batch event of `bytes` of data.
    fn batch(seq: usize, bytes: usize) -> Value {
        json!({ "vm_id": "vm-1", "seq": seq, "kind": "batch", "data": "x".repeat(bytes) })
    }

    /// Emits batches of 1 MiB until the pump is full: how many went.
    fn fill(pump: &EventPump) -> usize {
        let mut sent = 0;
        while pump.full().is_none() {
            pump.emit(batch(sent, MIB));
            sent += 1;
            assert!(sent <= 80, "never full");
        }
        sent
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_pump_is_full_while_the_engine_is_out_of_reach() {
        // Nothing listens there: the SDK keeps trying to connect, and keeps the calls meanwhile.
        let iii = Arc::new(iii_sdk::register_worker(
            "ws://127.0.0.1:1",
            iii_sdk::InitOptions::default(),
        ));
        let pump = EventPump::spawn(iii.clone());
        assert_eq!(fill(&pump), 64);
        iii.shutdown_async().await;
    }

    /// An engine that reads every frame, keeps the seqs of the events in the order they came, and answers the
    /// fences once `answer` is true.
    async fn engine(
        listener: tokio::net::TcpListener,
        seqs: Arc<Mutex<Vec<u64>>>,
        mut answer: watch::Receiver<bool>,
    ) {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message as Ws;
        let (tcp, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let mut fences = Vec::new();
        loop {
            tokio::select! {
                frame = ws.next() => {
                    let Some(Ok(frame)) = frame else { return };
                    let Ws::Text(text) = frame else { continue };
                    let msg: Value = serde_json::from_str(text.as_str()).unwrap();
                    if msg["type"] != "invokefunction" {
                        continue;
                    }
                    match msg["function_id"].as_str() {
                        Some(ON_VM_EVENT_FN) => {
                            let seq = msg["data"]["seq"].as_u64().unwrap();
                            seqs.lock().unwrap().push(seq);
                        }
                        Some(FENCE_FN) => fences.push(msg["invocation_id"].clone()),
                        _ => {}
                    }
                }
                changed = answer.changed() => {
                    if changed.is_err() {
                        return;
                    }
                }
            }
            if *answer.borrow() {
                for id in fences.drain(..) {
                    let reply = json!({
                        "type": "invocationresult",
                        "invocation_id": id,
                        "function_id": FENCE_FN,
                        "result": null,
                    });
                    ws.send(Ws::text(reply.to_string())).await.unwrap();
                }
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_pump_is_full_until_the_engine_answers_a_fence_while_connected() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let seqs = Arc::new(Mutex::new(Vec::new()));
        let (answer, answering) = watch::channel(false);
        tokio::spawn(engine(listener, seqs.clone(), answering));
        let iii = Arc::new(iii_sdk::register_worker(
            &url,
            iii_sdk::InitOptions::default(),
        ));
        until("connected", || {
            iii.get_connection_state() == iii_sdk::runtime::IIIConnectionState::Connected
        })
        .await;
        let pump = EventPump::spawn(iii.clone());
        // Connected, and the engine reads them all, but nothing says so yet.
        assert_eq!(fill(&pump), 64);
        until("all read", || seqs.lock().unwrap().len() == 64).await;
        assert!(pump.full().is_some());
        answer.send(true).unwrap();
        until("a fence back", || pump.full().is_none()).await;
        until("none in flight", || pump.window.in_flight() == 0).await;
        // In order, as sent.
        assert_eq!(*seqs.lock().unwrap(), (0..64).collect::<Vec<u64>>());
        iii.shutdown_async().await;
    }
}
