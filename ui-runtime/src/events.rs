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
use std::sync::atomic::{AtomicU64, Ordering};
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

/// The fence's input: nothing (an empty object).
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct FenceInput {}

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
        RegisterFunction::new(|_: FenceInput| Ok::<_, Error>(()))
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
    tx: mpsc::UnboundedSender<(Value, u64)>,
    window: Arc<Window>,
}

impl EventSink for EventPump {
    fn emit(&self, event: Value) {
        let bytes = event_bytes(&event);
        self.window.charge(bytes);
        let _ = self.tx.send((event, bytes));
    }

    fn try_emit(&self, event: Value) -> Result<(), String> {
        let bytes = event_bytes(&event);
        self.window.reserve(bytes)?;
        let _ = self.tx.send((event, bytes));
        Ok(())
    }
}

impl EventPump {
    /// Starts the tasks (inside a tokio runtime).
    pub fn spawn(iii: Arc<IIIClient>) -> Arc<Self> {
        let (tx, mut rx) = mpsc::unbounded_channel::<(Value, u64)>();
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
pub const MAX_EVENT_BYTES_IN_FLIGHT: u64 = 64 << 20;

/// How long a fence may take: one waits behind every frame queued before it, and across a reconnect.
const FENCE_TIMEOUT: Duration = Duration::from_secs(30);

/// The pause after a fence that failed (a timeout, or the worker refused for good), before the next one.
const FENCE_RETRY: Duration = Duration::from_secs(1);

/// The bytes of the events emitted and not yet known to be in the engine: in the pump's queue, in the SDK's, on
/// their way. Each count only grows, in 64 bits on every target (a 32-bit `usize` would wrap after 4 GiB of output);
/// a fence's answer moves `confirmed` up to the `sent` it was sent after.
#[derive(Debug, Default)]
pub struct Window {
    emitted: AtomicU64,
    /// Of those, the bytes the pump has handed to the SDK, in order.
    sent: AtomicU64,
    /// Of those, the bytes behind a fence that came back.
    confirmed: AtomicU64,
    /// Wakes the fences when `sent` grew.
    sent_more: Notify,
}

impl Window {
    /// An event of `bytes`, emitted now whatever the window holds (a VM's failure, its last event).
    pub fn charge(&self, bytes: u64) {
        self.emitted.fetch_add(bytes, Ordering::Relaxed);
    }

    /// An event of `bytes`, emitted now if the window stays within [`MAX_EVENT_BYTES_IN_FLIGHT`] with it: the check
    /// and the charge in one step, so VMs emitting at once can't pass the cap together. Err says why not (nothing
    /// is charged).
    pub fn reserve(&self, bytes: u64) -> Result<(), String> {
        let mut emitted = self.emitted.load(Ordering::Relaxed);
        loop {
            // `confirmed` only grows: one read late leaves the window smaller, never larger.
            let in_flight = emitted.saturating_sub(self.confirmed.load(Ordering::Relaxed));
            if in_flight.saturating_add(bytes) > MAX_EVENT_BYTES_IN_FLIGHT {
                return Err(format!(
                    "{in_flight} bytes of events not yet taken by the engine, at most {MAX_EVENT_BYTES_IN_FLIGHT}: \
                     no room for {bytes} more"
                ));
            }
            match self.emitted.compare_exchange_weak(
                emitted,
                emitted + bytes,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Ok(()),
                Err(now) => emitted = now,
            }
        }
    }

    /// An event of `bytes`, handed to the SDK now.
    pub fn sent(&self, bytes: u64) {
        self.sent.fetch_add(bytes, Ordering::Release);
        self.sent_more.notify_one();
    }

    /// What the emitted events not yet behind an answered fence hold.
    pub fn in_flight(&self) -> u64 {
        let emitted = self.emitted.load(Ordering::Relaxed);
        emitted.saturating_sub(self.confirmed.load(Ordering::Relaxed))
    }

    /// A window whose counts start at `bytes` already taken (the tests' way to an old worker).
    #[cfg(test)]
    fn at(bytes: u64) -> Self {
        let w = Self::default();
        w.emitted.store(bytes, Ordering::Relaxed);
        w.sent.store(bytes, Ordering::Relaxed);
        w.confirmed.store(bytes, Ordering::Relaxed);
        w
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
fn event_bytes(event: &Value) -> u64 {
    let texts: usize = ["data", "message", "details"]
        .iter()
        .filter_map(|k| event.get(*k).and_then(Value::as_str))
        .map(str::len)
        .sum();
    texts as u64 + 128
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;
    use tokio::sync::{Semaphore, watch};

    const MIB: u64 = 1 << 20;

    /// Fences that come back when the test adds a permit to `answers`; `calls` counts them.
    fn answered_by(
        window: &Arc<Window>,
        answers: &Arc<Semaphore>,
        calls: &Arc<AtomicUsize>,
    ) -> tokio::task::JoinHandle<()> {
        let (answers, calls) = (answers.clone(), calls.clone());
        tokio::spawn(fences(window.clone(), move || {
            calls.fetch_add(1, Ordering::SeqCst);
            let answers = answers.clone();
            async move {
                answers.acquire().await.unwrap().forget();
                Ok(())
            }
        }))
    }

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
        let answers = Arc::new(Semaphore::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        answered_by(&window, &answers, &calls);
        window.reserve(40 * MIB).unwrap();
        window.sent(40 * MIB);
        until("a fence", || calls.load(Ordering::SeqCst) == 1).await;
        window.reserve(24 * MIB).unwrap();
        assert!(window.reserve(1).is_err());
        window.sent(24 * MIB);
        // The first fence covers the first event only.
        answers.add_permits(1);
        until("the first back", || window.in_flight() == 24 * MIB).await;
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
        window.reserve(MIB).unwrap();
        window.sent(MIB);
        until("a fence", || calls.load(Ordering::SeqCst) == 1).await;
        assert_eq!(window.in_flight(), MIB);
        until("the next one back", || window.in_flight() == 0).await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn the_window_never_passes_its_cap() {
        let window = Window::default();
        window.reserve(MAX_EVENT_BYTES_IN_FLIGHT - MIB).unwrap();
        // One that would cross the cap is refused, and charges nothing.
        assert!(window.reserve(2 * MIB).is_err());
        assert_eq!(window.in_flight(), MAX_EVENT_BYTES_IN_FLIGHT - MIB);
        window.reserve(MIB).unwrap();
        assert!(window.reserve(1).is_err());
        // A failure goes all the same.
        window.charge(100);
        assert_eq!(window.in_flight(), MAX_EVENT_BYTES_IN_FLIGHT + 100);
    }

    #[test]
    fn vms_emitting_at_once_stay_within_the_cap() {
        let window = Arc::new(Window::default());
        let taken: usize = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    let window = window.clone();
                    scope.spawn(move || {
                        let mut n = 0;
                        while window.reserve(MIB).is_ok() {
                            n += 1;
                        }
                        n
                    })
                })
                .collect();
            threads.into_iter().map(|t| t.join().unwrap()).sum()
        });
        assert_eq!(taken, 64);
        assert_eq!(window.in_flight(), MAX_EVENT_BYTES_IN_FLIGHT);
    }

    #[tokio::test]
    async fn the_counts_go_on_past_4_gib() {
        // A worker that has sent almost 4 GiB, all of it taken.
        let start = u64::from(u32::MAX) - 10 * MIB;
        let window = Arc::new(Window::at(start));
        let answers = Arc::new(Semaphore::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        answered_by(&window, &answers, &calls);
        // 30 MiB more crosses 2^32: a 32-bit count would wrap to less than what is confirmed.
        window.reserve(30 * MIB).unwrap();
        window.sent(30 * MIB);
        let in_flight: u64 = window.in_flight();
        assert_eq!(in_flight, 30 * MIB);
        until("a fence", || calls.load(Ordering::SeqCst) == 1).await;
        answers.add_permits(1);
        until("it back", || window.in_flight() == 0).await;
        assert_eq!(window.confirmed.load(Ordering::Relaxed), start + 30 * MIB);
        window.reserve(MAX_EVENT_BYTES_IN_FLIGHT).unwrap();
        assert!(window.reserve(1).is_err());
    }

    /// A batch event of `bytes` of data.
    fn batch(seq: u64, bytes: u64) -> Value {
        json!({ "vm_id": "vm-1", "seq": seq, "kind": "batch", "data": "x".repeat(bytes as usize) })
    }

    /// Emits batches of 1 MiB until the pump takes no more: how many went.
    fn fill(pump: &EventPump) -> u64 {
        let mut sent = 0;
        while pump.try_emit(batch(sent, MIB)).is_ok() {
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
        // 63 batches of 1 MiB and their share each, then no room for a 64th.
        assert_eq!(fill(&pump), 63);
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
        assert_eq!(fill(&pump), 63);
        until("all read", || seqs.lock().unwrap().len() == 63).await;
        assert!(pump.try_emit(batch(63, MIB)).is_err());
        answer.send(true).unwrap();
        until("none in flight", || pump.window.in_flight() == 0).await;
        assert!(pump.try_emit(batch(63, MIB)).is_ok());
        until("the last read", || seqs.lock().unwrap().len() == 64).await;
        // In order, as sent.
        assert_eq!(*seqs.lock().unwrap(), (0..64).collect::<Vec<u64>>());
        iii.shutdown_async().await;
    }
}
