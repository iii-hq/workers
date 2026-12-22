//! The VMs the runtime keeps, one per app view, keyed by the app's `vm_id` (app projects/worker-ui-on-engine,
//! "The F0 contract"): opened by `ui-runtime::open`, fed in order by `post`, kept alive by `renew` and `post`
//! (the lease), closed by `close` or by the sweep. Each VM's batches, logs, memory samples and failure go out in
//! order through an [`EventSink`], with one `seq` per VM from 0.
//!
//! Nothing here touches the engine: [`crate::functions`] and [`crate::bundle`] do, and the sink is the event
//! function's caller in production and a list in the tests.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};

use crate::limits::{MAX_PENDING_HOST_BYTES, VmLimits};
use crate::quickjs::Memory;
use crate::vm::{BytecodeCache, FailureKind, VmFailure, VmListener, WorkerVm};

/// Where a VM's events go, already numbered and in order (one call at a time per VM, under its lock).
pub trait EventSink: Send + Sync {
    /// Takes the event whatever the sink holds: a VM's failure, its last event.
    fn emit(&self, event: Value);

    /// Takes the event if the sink has room for it (a backlog it bounds), checked and counted in one step; Err says
    /// why not, and nothing is taken. A VM with a batch, a log or a memory sample then fails instead (`internal`).
    fn try_emit(&self, event: Value) -> Result<(), String> {
        self.emit(event);
        Ok(())
    }
}

/// The answer codes of the `ui-runtime::*` functions (the contract's Errors column).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RtError {
    InvalidArgs(String),
    VmExists(String),
    Capacity(usize),
    /// Says no id: the caller's was never checked, and an error goes to the traces.
    UnknownVm,
    NoNativeUi(String),
    BundleUnavailable(String),
    BundleTooLarge(usize),
    BundleChanged(String),
}

impl RtError {
    pub fn code(&self) -> &'static str {
        match self {
            RtError::InvalidArgs(_) => "INVALID_ARGS",
            RtError::VmExists(_) => "VM_EXISTS",
            RtError::Capacity(_) => "CAPACITY",
            RtError::UnknownVm => "UNKNOWN_VM",
            RtError::NoNativeUi(_) => "NO_NATIVE_UI",
            RtError::BundleUnavailable(_) => "BUNDLE_UNAVAILABLE",
            RtError::BundleTooLarge(_) => "BUNDLE_TOO_LARGE",
            RtError::BundleChanged(_) => "BUNDLE_CHANGED",
        }
    }

    pub fn message(&self) -> String {
        match self {
            RtError::InvalidArgs(m) => m.clone(),
            RtError::VmExists(id) => format!("a VM with id '{id}' is already open"),
            RtError::Capacity(n) => format!("the runtime already runs {n} VMs"),
            RtError::UnknownVm => "no VM with that id (closed, failed or never opened)".into(),
            RtError::NoNativeUi(m) => m.clone(),
            RtError::BundleUnavailable(m) => m.clone(),
            RtError::BundleTooLarge(n) => {
                format!(
                    "Its bundle is bigger than {} KiB ({n} bytes).",
                    MAX_BUNDLE_BYTES / 1024
                )
            }
            RtError::BundleChanged(m) => m.clone(),
        }
    }
}

/// The largest bundle (the catalogue's `limits.maxBundleBytes`).
pub const MAX_BUNDLE_BYTES: usize = 1 << 20;

#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    /// VMs open at once; `CAPACITY` past it.
    pub max_vms: usize,
    /// How long a VM lives without `renew` or `post`.
    pub lease: Duration,
    pub limits: VmLimits,
    /// Posts ahead of a missing one the runtime holds before the VM fails (`protocol`).
    pub hold_max_posts: usize,
    /// How long a missing post may be awaited before the VM fails (`protocol`).
    pub hold_max: Duration,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            max_vms: 64,
            lease: Duration::from_millis(20_000),
            limits: VmLimits::default(),
            hold_max_posts: 64,
            hold_max: Duration::from_secs(5),
        }
    }
}

/// One json-v0 entry of a post, with how it coalesces and drops (`VmPort.post`'s arguments on the device).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostEntry {
    pub text: String,
    pub key: Option<String>,
    pub drop: bool,
}

/// A VM's outgoing events: the seq and the sink, under one lock so the order of the seqs is the order of the
/// sink's calls; nothing goes out after the failure or the close.
struct Outbox {
    vm_id: String,
    sink: Arc<dyn EventSink>,
    state: Mutex<OutState>,
    runtime: Weak<RtInner>,
}

#[derive(Default)]
struct OutState {
    seq: u64,
    done: bool,
}

impl Outbox {
    /// One event, numbered: the failure goes whatever the sink holds and is the last; another goes only if the
    /// sink takes it (Err says why not, and the seq stays for the next). Nothing after the failure or the close.
    fn emit(&self, kind: &str, fields: impl FnOnce() -> Value) -> Result<(), String> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.done {
            return Ok(());
        }
        let mut event = json!({ "vm_id": self.vm_id, "seq": s.seq, "kind": kind });
        if let (Some(e), Value::Object(f)) = (event.as_object_mut(), fields()) {
            e.extend(f);
        }
        if kind == "failure" {
            s.done = true;
            self.sink.emit(event);
        } else {
            self.sink.try_emit(event)?;
        }
        s.seq += 1;
        Ok(())
    }

    /// `close`: nothing more goes out, not even a failure the VM is reporting right now.
    fn close(&self) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).done = true;
    }

    /// A batch, a log or a memory sample: emitted, unless the sink has no room for it; then the VM fails instead.
    fn output(&self, kind: &str, fields: impl FnOnce() -> Value) {
        if let Err(why) = self.emit(kind, fields) {
            self.overflow(why);
        }
    }

    /// Fails this VM, when its session is still the one under its id.
    fn overflow(&self, why: String) {
        let Some(rt) = self.runtime.upgrade() else {
            return;
        };
        let session = rt
            .sessions()
            .get(&self.vm_id)
            .filter(|s| std::ptr::eq(Arc::as_ptr(&s.outbox), self))
            .cloned();
        if let Some(s) = session {
            s.vm.fail(
                FailureKind::Internal,
                "The UI's output piled up faster than the engine took it.",
                Some(why),
            );
        }
    }
}

impl VmListener for Outbox {
    fn on_message(&self, bin: &[u8]) -> Result<(), String> {
        let data = || base64::engine::general_purpose::STANDARD.encode(bin);
        self.output("batch", || json!({ "data": data() }));
        Ok(())
    }

    fn on_log(&self, level: i32, message: &str) {
        // Not the line: the app gets it, and it may say what the person typed.
        tracing::debug!(vm_id = %self.vm_id, level, "vm log");
        self.output("log", || json!({ "level": level, "message": message }));
    }

    fn on_memory(&self, m: Memory) {
        self.output("memory", || {
            json!({
                "malloc_size": m.malloc_size,
                "memory_used_size": m.memory_used_size,
                "object_count": m.object_count,
            })
        });
    }

    fn on_failure(&self, failure: VmFailure) {
        // Not the message: it may be the script's own error, with what the person typed.
        tracing::info!(vm_id = %self.vm_id, kind = failure.kind.wire(), "vm failed");
        let mut fields = json!({ "failure": failure.kind.wire(), "message": failure.message });
        if let (Some(d), Some(f)) = (failure.details, fields.as_object_mut()) {
            f.insert("details".into(), Value::String(d));
        }
        let Some(rt) = self.runtime.upgrade() else {
            let _ = self.emit("failure", || fields);
            return;
        };
        // This VM's session leaves, if it is still the one under its id; under the lock, so a VM opened with the
        // same id meanwhile (after a close or the sweep) neither leaves nor hears this VM's failure.
        let mut sessions = rt.sessions();
        let replaced = match sessions.get(&self.vm_id) {
            Some(s) if std::ptr::eq(Arc::as_ptr(&s.outbox), self) => {
                sessions.remove(&self.vm_id);
                false
            }
            other => other.is_some(),
        };
        if !replaced {
            let _ = self.emit("failure", || fields);
        }
    }
}

/// The host's posts in `seq` order.
#[derive(Default)]
struct InputOrder {
    next: u64,
    held: BTreeMap<u64, Vec<PostEntry>>,
    /// What the held posts hold ([`post_bytes`]).
    held_bytes: usize,
    /// Since when the oldest gap has been waited for.
    waiting_since: Option<Instant>,
}

/// What a held post holds: its entries' texts and keys, and a fixed share each for the map.
fn post_bytes(entries: &[PostEntry]) -> usize {
    entries
        .iter()
        .map(|e| e.text.len() + e.key.as_ref().map_or(0, String::len) + 64)
        .sum()
}

/// Why a post fails the VM.
enum Overflow {
    /// Too many posts held after the missing one.
    Held(u64),
    /// The input waiting for the VM, held and queued, past [`MAX_PENDING_HOST_BYTES`].
    Bytes(usize),
}

pub struct Session {
    pub vm_id: String,
    pub ns: String,
    vm: WorkerVm,
    outbox: Arc<Outbox>,
    input: Mutex<InputOrder>,
    lease_until: Mutex<Instant>,
    /// A sweep found the VM ended and left it, for its failure on its way to take it out: the next one takes it.
    swept: AtomicBool,
}

impl Session {
    fn renew(&self, lease: Duration) {
        *self.lease_until.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now() + lease;
    }

    fn apply(&self, entries: Vec<PostEntry>) {
        for e in entries {
            self.vm.post(e.text, e.key, e.drop);
        }
    }
}

struct RtInner {
    config: RuntimeConfig,
    cache: Arc<BytecodeCache>,
    sink: Arc<dyn EventSink>,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    /// Ids whose `open` is fetching the bundle: counted against `max_vms`, refused as `VM_EXISTS`.
    opening: Mutex<HashSet<String>>,
}

impl RtInner {
    fn sessions(&self) -> MutexGuard<'_, HashMap<String, Arc<Session>>> {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn opening(&self) -> MutexGuard<'_, HashSet<String>> {
        self.opening.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// An `open` in progress: the id is taken until [`Runtime::start`] or the drop.
#[derive(Debug)]
pub struct Reservation {
    vm_id: String,
    runtime: Weak<RtInner>,
}

impl Reservation {
    pub fn vm_id(&self) -> &str {
        &self.vm_id
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Some(rt) = self.runtime.upgrade() {
            rt.opening().remove(&self.vm_id);
        }
    }
}

#[derive(Clone)]
pub struct Runtime {
    inner: Arc<RtInner>,
}

impl Runtime {
    pub fn new(config: RuntimeConfig, sink: Arc<dyn EventSink>) -> Self {
        Self {
            inner: Arc::new(RtInner {
                config,
                cache: Arc::new(BytecodeCache::default()),
                sink,
                sessions: Mutex::new(HashMap::new()),
                opening: Mutex::new(HashSet::new()),
            }),
        }
    }

    pub fn config(&self) -> &RuntimeConfig {
        &self.inner.config
    }

    pub fn len(&self) -> usize {
        self.inner.sessions().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Takes `vm_id` for an `open`: `VM_EXISTS` when it is open or opening, `CAPACITY` past `max_vms`.
    pub fn reserve(&self, vm_id: &str) -> Result<Reservation, RtError> {
        validate_vm_id(vm_id)?;
        let sessions = self.inner.sessions();
        let mut opening = self.inner.opening();
        if sessions.contains_key(vm_id) || opening.contains(vm_id) {
            return Err(RtError::VmExists(vm_id.to_string()));
        }
        if sessions.len() + opening.len() >= self.inner.config.max_vms {
            return Err(RtError::Capacity(self.inner.config.max_vms));
        }
        opening.insert(vm_id.to_string());
        Ok(Reservation {
            vm_id: vm_id.to_string(),
            runtime: Arc::downgrade(&self.inner),
        })
    }

    /// Starts the VM of a reserved id with the bundle's checked source; its thread is loading when this returns.
    pub fn start(&self, reservation: Reservation, ns: &str, source: Vec<u8>, sha256: &str) {
        let vm_id = reservation.vm_id.clone();
        let vm = WorkerVm::new(ns, self.inner.config.limits, self.inner.cache.clone());
        let outbox = Arc::new(Outbox {
            vm_id: vm_id.clone(),
            sink: self.inner.sink.clone(),
            state: Mutex::new(OutState::default()),
            runtime: Arc::downgrade(&self.inner),
        });
        // Heard before the session is in the map: a post or the sweep may fail the VM before its thread starts.
        vm.listen(outbox.clone());
        let session = Arc::new(Session {
            vm_id: vm_id.clone(),
            ns: ns.to_string(),
            vm: vm.clone(),
            outbox: outbox.clone(),
            input: Mutex::new(InputOrder::default()),
            lease_until: Mutex::new(Instant::now() + self.inner.config.lease),
            swept: AtomicBool::new(false),
        });
        // In the map before the thread starts, so a failure while loading finds it to forget.
        self.inner.sessions().insert(vm_id.clone(), session);
        drop(reservation);
        // The VM takes the cached bytecode when there is one; the source covers a cache that lost it meanwhile.
        vm.start(Some(source), sha256.to_string(), outbox);
        tracing::info!(vm_id, ns, "vm opened");
    }

    fn session(&self, vm_id: &str) -> Result<Arc<Session>, RtError> {
        self.inner
            .sessions()
            .get(vm_id)
            .cloned()
            .ok_or(RtError::UnknownVm)
    }

    /// The host's entries, applied in `seq` order: a duplicate is ignored (applied or still held: the first stays),
    /// one ahead waits for the missing ones.
    /// The input waiting for the VM, held posts and queued entries together, fails the VM past 64 MiB.
    pub fn post(&self, vm_id: &str, seq: u64, entries: Vec<PostEntry>) -> Result<(), RtError> {
        let s = self.session(vm_id)?;
        s.renew(self.inner.config.lease);
        let overflow = {
            let mut input = s.input.lock().unwrap_or_else(|e| e.into_inner());
            if seq < input.next || input.held.contains_key(&seq) {
                return Ok(());
            }
            if seq > input.next {
                let bytes = post_bytes(&entries);
                let total = input.held_bytes + bytes + s.vm.pending_bytes();
                if total > MAX_PENDING_HOST_BYTES {
                    // Not kept: the VM fails.
                    Some(Overflow::Bytes(total))
                } else {
                    input.held.insert(seq, entries);
                    input.held_bytes += bytes;
                    if input.waiting_since.is_none() {
                        input.waiting_since = Some(Instant::now());
                    }
                    (input.held.len() > self.inner.config.hold_max_posts)
                        .then_some(Overflow::Held(input.next))
                }
            } else {
                s.apply(entries);
                input.next += 1;
                loop {
                    let next = input.next;
                    let Some(held) = input.held.remove(&next) else {
                        break;
                    };
                    input.held_bytes -= post_bytes(&held);
                    s.apply(held);
                    input.next += 1;
                }
                input.waiting_since = if input.held.is_empty() {
                    None
                } else {
                    Some(Instant::now())
                };
                let total = input.held_bytes + s.vm.pending_bytes();
                (total > MAX_PENDING_HOST_BYTES).then_some(Overflow::Bytes(total))
            }
        };
        match overflow {
            Some(Overflow::Held(missing)) => s.vm.fail(
                FailureKind::Protocol,
                "Lost part of the app's input to the UI.",
                Some(format!(
                    "post {missing} never came; more than {} posts held after it",
                    self.inner.config.hold_max_posts
                )),
            ),
            Some(Overflow::Bytes(total)) => s.vm.fail(
                FailureKind::Protocol,
                "The app's input to the UI piled up.",
                Some(format!(
                    "{total} bytes of input waiting for the VM (held posts and queued entries), more than \
                     {MAX_PENDING_HOST_BYTES}"
                )),
            ),
            None => {}
        }
        if s.vm.disposed() {
            return Err(RtError::UnknownVm);
        }
        Ok(())
    }

    /// The lease, renewed: how long it lasts now.
    pub fn renew(&self, vm_id: &str) -> Result<Duration, RtError> {
        let s = self.session(vm_id)?;
        s.renew(self.inner.config.lease);
        Ok(self.inner.config.lease)
    }

    /// Disposes the VM without an event. An unknown id is fine.
    pub fn close(&self, vm_id: &str) {
        // Silenced under the map's lock, as the sweep does: a failure of this VM on its way after that finds its
        // outbox closed, and never reaches a VM opened with the same id once it is free.
        let s = {
            let mut sessions = self.inner.sessions();
            let s = sessions.remove(vm_id);
            if let Some(s) = &s {
                s.outbox.close();
            }
            s
        };
        if let Some(s) = s {
            s.vm.dispose();
            tracing::info!(vm_id, ns = %s.ns, "vm closed");
        }
    }

    pub fn gc(&self, vm_id: &str) -> Result<(), RtError> {
        self.session(vm_id)?.vm.gc();
        Ok(())
    }

    /// The lease and the post order, checked once a second by the worker: a VM whose lease ran out fails with
    /// `lease`, one that waited too long for a missing post with `protocol`.
    pub fn sweep(&self, now: Instant) {
        let sessions: Vec<Arc<Session>> = self.inner.sessions().values().cloned().collect();
        for s in sessions {
            let expired = *s.lease_until.lock().unwrap_or_else(|e| e.into_inner()) <= now;
            if expired {
                s.vm.fail(
                    FailureKind::Lease,
                    "The app stopped renewing its lease.",
                    None,
                );
                continue;
            }
            let stuck = {
                let input = s.input.lock().unwrap_or_else(|e| e.into_inner());
                input
                    .waiting_since
                    .filter(|since| now.duration_since(*since) >= self.inner.config.hold_max)
                    .map(|_| input.next)
            };
            if let Some(missing) = stuck {
                s.vm.fail(
                    FailureKind::Protocol,
                    "Lost part of the app's input to the UI.",
                    Some(format!(
                        "post {missing} never came within {} s",
                        self.inner.config.hold_max.as_secs()
                    )),
                );
            }
        }
        // A VM that ended without its failure taking it out leaves too, at the second sweep that finds it ended (at
        // the first, its failure may be on its way), silenced under the lock: a VM opened later with the same id
        // never hears from it.
        self.inner.sessions().retain(|_, s| {
            if !s.vm.disposed() || !s.swept.swap(true, Ordering::Relaxed) {
                return true;
            }
            s.outbox.close();
            false
        });
    }

    /// Disposes every VM (the worker's shutdown).
    pub fn close_all(&self) {
        let all: Vec<Arc<Session>> = self.inner.sessions().drain().map(|(_, s)| s).collect();
        for s in all {
            s.vm.dispose();
        }
    }
}

/// `^[A-Za-z0-9._:-]{1,128}$`.
pub fn validate_vm_id(vm_id: &str) -> Result<(), RtError> {
    let ok = (1..=128).contains(&vm_id.len())
        && vm_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'));
    if ok {
        Ok(())
    } else {
        Err(RtError::InvalidArgs(
            "vm_id must match ^[A-Za-z0-9._:-]{1,128}$".into(),
        ))
    }
}

/// `^[a-z0-9][a-z0-9_-]{0,63}$`.
pub fn validate_ns(ns: &str) -> Result<(), RtError> {
    let mut b = ns.bytes();
    let first = b
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let ok = first
        && ns.len() <= 64
        && b.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-');
    if ok {
        Ok(())
    } else {
        Err(RtError::InvalidArgs(
            "ns must match ^[a-z0-9][a-z0-9_-]{0,63}$".into(),
        ))
    }
}

/// 64 lowercase hex.
pub fn validate_hash(hash: &str) -> Result<(), RtError> {
    if hash.len() == 64 && hash.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
        Ok(())
    } else {
        Err(RtError::InvalidArgs("hash must be 64 lowercase hex".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quickjs::{Options, QuickJs};

    #[derive(Default)]
    struct Events(Mutex<Vec<Value>>);

    impl EventSink for Events {
        fn emit(&self, event: Value) {
            self.0.lock().unwrap().push(event);
        }
    }

    const READY: &str = "__vm_receive = function () {}; __host_send([[23, {}]]);";

    fn open(rt: &Runtime, vm_id: &str) -> Arc<Session> {
        let r = rt.reserve(vm_id).unwrap();
        rt.start(
            r,
            "test",
            READY.as_bytes().to_vec(),
            &crate::sha256_hex(READY.as_bytes()),
        );
        rt.inner.sessions()[vm_id].clone()
    }

    fn failures(events: &Events) -> usize {
        events
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "failure")
            .count()
    }

    fn lease() -> VmFailure {
        VmFailure {
            kind: FailureKind::Lease,
            message: "late".into(),
            details: None,
        }
    }

    fn entry(text: &str) -> Vec<PostEntry> {
        vec![PostEntry {
            text: text.into(),
            key: Some("k".into()),
            drop: false,
        }]
    }

    #[test]
    fn held_posts_count_their_bytes_until_they_apply() {
        let rt = Runtime::new(RuntimeConfig::default(), Arc::new(Events::default()));
        let s = open(&rt, "vm-1");
        let held = || s.input.lock().unwrap().held_bytes;
        rt.post("vm-1", 2, entry("[2]")).unwrap();
        assert_eq!(held(), post_bytes(&entry("[2]")));
        // The same post again is ignored, as once applied: the first stays.
        rt.post("vm-1", 2, entry("[2,2]")).unwrap();
        assert_eq!(held(), post_bytes(&entry("[2]")));
        assert_eq!(s.input.lock().unwrap().held[&2][0].text, "[2]");
        // Even one too large to keep: it fails nothing.
        let huge = vec![PostEntry {
            text: format!("[\"{}\"]", "x".repeat(65 << 20)),
            key: None,
            drop: false,
        }];
        rt.post("vm-1", 2, huge).unwrap();
        assert_eq!(held(), post_bytes(&entry("[2]")));
        // 0 applies, 2 still waits for 1.
        rt.post("vm-1", 0, entry("[0]")).unwrap();
        assert_eq!(held(), post_bytes(&entry("[2]")));
        rt.post("vm-1", 1, entry("[1]")).unwrap();
        assert_eq!(held(), 0);
        rt.close("vm-1");
    }

    #[test]
    fn held_posts_past_the_byte_cap_fail_the_vm() {
        let events = Arc::new(Events::default());
        let rt = Runtime::new(RuntimeConfig::default(), events.clone());
        open(&rt, "vm-1");
        // Two posts of 33 MiB ahead of a missing one: far fewer than the 64 posts held at most.
        let big = vec![PostEntry {
            text: format!("[\"{}\"]", "x".repeat(33 << 20)),
            key: None,
            drop: false,
        }];
        rt.post("vm-1", 1, big.clone()).unwrap();
        assert_eq!(rt.post("vm-1", 2, big).unwrap_err().code(), "UNKNOWN_VM");
        let evs = events.0.lock().unwrap().clone();
        let f = evs.iter().find(|e| e["kind"] == "failure").unwrap();
        assert_eq!(f["failure"], "protocol");
        assert_eq!(f["message"], "The app's input to the UI piled up.");
        assert_eq!(rt.len(), 0);
    }

    #[test]
    fn a_cached_bundle_lost_before_the_thread_reads_it_still_loads() {
        let events = Arc::new(Events::default());
        let rt = Runtime::new(RuntimeConfig::default(), events.clone());
        let sha = crate::sha256_hex(READY.as_bytes());
        let mut compiler = QuickJs::new(Options::default()).unwrap();
        let code = Arc::new(compiler.compile(READY.as_bytes(), "t.js").unwrap());
        // Each time: cached when the VM opens, and evicted at once (other VMs' compiles), before or after the
        // VM's thread looks.
        for i in 0..50 {
            rt.inner.cache.put(&sha, code.clone());
            let id = format!("vm-{i}");
            let r = rt.reserve(&id).unwrap();
            rt.start(r, "test", READY.as_bytes().to_vec(), &sha);
            rt.inner.cache.remove(&sha);
            let until = Instant::now() + Duration::from_secs(5);
            let outcome = loop {
                let found = events
                    .0
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|e| e["vm_id"] == id.as_str() && e["kind"] != "log")
                    .cloned();
                if let Some(e) = found {
                    break e;
                }
                assert!(Instant::now() < until, "{id}: no event");
                std::thread::sleep(Duration::from_millis(2));
            };
            assert_eq!(outcome["kind"], "batch", "{outcome}");
            rt.close(&id);
        }
    }

    #[test]
    fn a_swept_vm_never_speaks_to_a_later_open_of_its_id() {
        let events = Arc::new(Events::default());
        let rt = Runtime::new(RuntimeConfig::default(), events.clone());
        let a = open(&rt, "vm-1");
        // A's failure is on its way: the VM is disposed, its callback hasn't run yet.
        a.vm.dispose();
        rt.sweep(Instant::now());
        rt.sweep(Instant::now());
        assert_eq!(rt.len(), 0);
        // A new open of the id, still fetching its bundle (not in the map); then A's late failure.
        let _opening = rt.reserve("vm-1").unwrap();
        a.outbox.on_failure(lease());
        assert_eq!(failures(&events), 0);
    }

    #[test]
    fn a_failure_on_its_way_at_the_sweep_still_goes_out() {
        let events = Arc::new(Events::default());
        let rt = Runtime::new(RuntimeConfig::default(), events.clone());
        let a = open(&rt, "vm-1");
        a.vm.dispose();
        rt.sweep(Instant::now());
        assert_eq!(rt.len(), 1);
        a.outbox.on_failure(lease());
        assert_eq!(failures(&events), 1);
        assert_eq!(rt.len(), 0);
    }

    /// A sink that takes `room` events, then is full.
    struct Bounded {
        events: Events,
        room: usize,
    }

    impl EventSink for Bounded {
        fn emit(&self, event: Value) {
            self.events.emit(event);
        }
        fn try_emit(&self, event: Value) -> Result<(), String> {
            let mut events = self.events.0.lock().unwrap();
            if events.len() >= self.room {
                return Err("the test's bound".to_string());
            }
            events.push(event);
            Ok(())
        }
    }

    #[test]
    fn a_vm_whose_output_the_sink_cannot_take_fails() {
        let sink = Arc::new(Bounded {
            events: Events::default(),
            room: 3,
        });
        let rt = Runtime::new(RuntimeConfig::default(), sink.clone());
        // Ready, then a batch every millisecond.
        let src = "__vm_receive = function () {}; __host_send([[23, {}]]); \
                   setInterval(function () { __host_send([[96]]); }, 1);";
        let r = rt.reserve("vm-1").unwrap();
        rt.start(
            r,
            "test",
            src.as_bytes().to_vec(),
            &crate::sha256_hex(src.as_bytes()),
        );
        let until = Instant::now() + Duration::from_secs(5);
        while failures(&sink.events) == 0 {
            assert!(Instant::now() < until, "no failure");
            std::thread::sleep(Duration::from_millis(2));
        }
        let evs = sink.events.0.lock().unwrap().clone();
        // The room's events, then the failure: the last one.
        assert_eq!(evs.len(), 4, "{evs:?}");
        let f = &evs[3];
        assert_eq!(f["kind"], "failure");
        assert_eq!(f["failure"], "internal");
        assert_eq!(f["details"], "the test's bound");
        assert_eq!(f["seq"], 3);
        assert_eq!(rt.len(), 0);
    }

    /// A sink whose memory samples panic (a bug of the worker's).
    struct PanicsOnMemory(Events);

    impl EventSink for PanicsOnMemory {
        fn emit(&self, event: Value) {
            self.0.emit(event);
        }
        fn try_emit(&self, event: Value) -> Result<(), String> {
            assert_ne!(event["kind"], "memory", "the sink's bug");
            self.0.emit(event);
            Ok(())
        }
    }

    #[test]
    fn a_vm_whose_thread_panics_fails_and_leaves() {
        let sink = Arc::new(PanicsOnMemory(Events::default()));
        let rt = Runtime::new(RuntimeConfig::default(), sink.clone());
        let s = open(&rt, "vm-1");
        assert!(s.vm.await_termination(Duration::from_secs(5)));
        assert_eq!(rt.len(), 0);
        assert_eq!(
            rt.post("vm-1", 0, entry("[0]")).unwrap_err().code(),
            "UNKNOWN_VM"
        );
        let evs = sink.0.0.lock().unwrap().clone();
        let f = evs.last().unwrap();
        assert_eq!(f["kind"], "failure");
        assert_eq!(f["failure"], "internal");
    }

    #[test]
    fn close_frees_the_id_only_with_the_outbox_closed() {
        let events = Arc::new(Events::default());
        let rt = Arc::new(Runtime::new(RuntimeConfig::default(), events.clone()));
        let a = open(&rt, "vm-1");
        // The outbox's lock held: a close under way stops where it closes the outbox.
        let held = a.outbox.state.lock().unwrap();
        let closing = {
            let rt = rt.clone();
            std::thread::spawn(move || rt.close("vm-1"))
        };
        let until = Instant::now() + Duration::from_millis(200);
        while Instant::now() < until {
            if let Ok(sessions) = rt.inner.sessions.try_lock() {
                assert!(
                    sessions.contains_key("vm-1"),
                    "the id is free while the outbox is open"
                );
            }
            std::thread::yield_now();
        }
        drop(held);
        closing.join().unwrap();
        assert_eq!(rt.len(), 0);
        a.outbox.on_failure(lease());
        assert_eq!(failures(&events), 0);
    }

    #[test]
    fn a_closed_vms_late_failure_leaves_its_successor_alone() {
        let events = Arc::new(Events::default());
        let rt = Runtime::new(RuntimeConfig::default(), events.clone());
        let a = open(&rt, "vm-1");
        rt.close("vm-1");
        // A's failure, reported after the close: the close is silent.
        a.outbox.on_failure(lease());
        assert_eq!(failures(&events), 0);
        // And after B's open with the same id.
        open(&rt, "vm-1");
        a.outbox.on_failure(lease());
        assert!(rt.renew("vm-1").is_ok());
        assert_eq!(failures(&events), 0);
        rt.close("vm-1");
    }

    #[test]
    fn a_swept_vms_late_failure_leaves_its_successor_alone() {
        let events = Arc::new(Events::default());
        let rt = Runtime::new(RuntimeConfig::default(), events.clone());
        let a = open(&rt, "vm-1");
        // The sweep took A out (it was disposed), and B took its id.
        rt.inner.sessions().remove("vm-1");
        let b = open(&rt, "vm-1");
        a.outbox.on_failure(lease());
        assert!(rt.renew("vm-1").is_ok());
        assert_eq!(failures(&events), 0);
        // B's own failure still goes out, and B leaves.
        b.outbox.on_failure(lease());
        assert_eq!(rt.len(), 0);
        assert_eq!(failures(&events), 1);
        a.vm.dispose();
        b.vm.dispose();
    }
}
