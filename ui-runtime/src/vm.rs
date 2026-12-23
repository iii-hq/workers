//! One VM for one worker's UI script (the port of the iii app's `WorkerVm.swift`; app
//! projects/worker-native-ui/design.md §3.2): a [`QuickJs`] without eval and with the host globals, on an OS thread
//! of its own named `iii-vm-<name>` with a 2 MiB stack.
//!
//! - **Load** (on the thread): the bytecode for the source's sha256 from the cache, or a compile of the source in a
//!   throwaway VM with eval (then cached); then the VM runs it and its microtasks within the load budget, and the
//!   bundle must send `ready` meanwhile. A cached bytecode the engine refuses is dropped and compiled again, once.
//! - **Turns**: the thread sleeps until an entry is posted, a timer is due or a memory sample is due; then it
//!   delivers the queued entries as one json-v0 message (`[e1,e2,…]`, at most 256) to the script's `__vm_receive`,
//!   runs the due timers, then the microtasks (where the SDK sends its one batch of the turn with `__host_send`,
//!   which reaches [`VmListener::on_message`] as bin-v1), each step within the step budget.
//! - **Failures** ([`VmFailure`]): a step or the load past its budget, the heap cap (or a sample above 95 % of it),
//!   an exception while loading or five uncaught ones in turns within 10 s (fewer are logged), no `ready`, a
//!   listener that refuses a message, more than 64 MiB of posted entries waiting, or the host's own reason
//!   ([`WorkerVm::fail`]: the lease, the post order). The listener hears `on_failure` once and the VM is disposed.
//!
//! On the device the host's backpressure may hold the VM's thread while main applies; here the listener never
//! blocks (it hands the message to the event stream), so the deadline is never paused.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use crate::limits::{
    EXCEPTION_WINDOW_MS, EXCEPTIONS_FATAL, MAX_ENTRIES_PER_TURN, MAX_MESSAGE_BYTES,
    MAX_PENDING_HOST_BYTES, MEMORY_FATAL_SHARE, MEMORY_SAMPLE_MS, THREAD_STACK_BYTES, VmLimits,
};
use crate::queue::{Entry, HostQueue};
use crate::quickjs::{
    self, Bytecode, HOST_GLOBALS, Kind, LOG_ERROR, LOG_WARN, Memory, NO_EVAL, Options, QuickJs,
    RawVm, ScriptError, Status,
};
use crate::skim;

/// Why a VM stopped for good. The wire names are the `failure` of the `on-vm-event` failure event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// The script threw while loading, or kept throwing in turns.
    Exception,
    /// The engine hit the heap cap, or a sample found the heap above 95 % of it.
    OutOfMemory,
    /// A load or a step ran past its budget.
    Watchdog,
    /// No usable bytecode: the cached one was refused and there was no source to compile again.
    Bytecode,
    /// The bundle broke the protocol (no `ready`), or the host's input came out of order or piled up.
    Protocol,
    /// A bug (a listener refused a message, the source doesn't match its hash, the VM couldn't be created).
    Internal,
    /// The app stopped renewing its lease.
    Lease,
}

impl FailureKind {
    pub fn wire(self) -> &'static str {
        match self {
            FailureKind::Exception => "exception",
            FailureKind::OutOfMemory => "out_of_memory",
            FailureKind::Watchdog => "watchdog",
            FailureKind::Bytecode => "bytecode",
            FailureKind::Protocol => "protocol",
            FailureKind::Internal => "internal",
            FailureKind::Lease => "lease",
        }
    }
}

/// `message` is one sentence for the app's failure screen (it adds the app's name); `details` is the engine's
/// error and stack, or whatever else helps "Copy details".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmFailure {
    pub kind: FailureKind,
    pub message: String,
    pub details: Option<String>,
}

/// Called on the VM's thread, except `on_failure`, which also comes from the thread that called
/// [`WorkerVm::fail`]. Never blocks.
pub trait VmListener: Send + Sync {
    /// One VM→host message: the entries array `__host_send` got, encoded by the C side as bin-v1. An error ends
    /// the VM with an `Internal` failure (the script's `__host_send` throws first).
    fn on_message(&self, bin: &[u8]) -> Result<(), String>;
    /// A `console.*` line of the script, or the VM's own note about it; `level` is `LOG_DEBUG`…`LOG_ERROR`.
    fn on_log(&self, level: i32, message: &str);
    /// A memory sample (after the load, then every 2 s while the VM runs something).
    fn on_memory(&self, _memory: Memory) {}
    /// The VM stopped for good; nothing else arrives after this.
    fn on_failure(&self, failure: VmFailure);
}

/// Compiled bundles by the sha256 of their source, the most recent 64 (in memory: a restart compiles again).
/// Bytecode is only ever this process's own compile (the engine does not verify bytecode, app D6).
pub struct BytecodeCache {
    capacity: usize,
    inner: Mutex<Lru>,
}

/// The cached bytecode by sha256, and the keys from the least to the most recently used.
type Lru = (HashMap<String, Arc<Bytecode>>, VecDeque<String>);

impl Default for BytecodeCache {
    fn default() -> Self {
        Self::new(64)
    }
}

impl BytecodeCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            inner: Mutex::new((HashMap::new(), VecDeque::new())),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Lru> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn contains(&self, sha256: &str) -> bool {
        self.lock().0.contains_key(sha256)
    }

    pub fn get(&self, sha256: &str) -> Option<Arc<Bytecode>> {
        let mut g = self.lock();
        let code = g.0.get(sha256).cloned()?;
        g.1.retain(|k| k != sha256);
        g.1.push_back(sha256.to_string());
        Some(code)
    }

    pub fn put(&self, sha256: &str, code: Arc<Bytecode>) {
        let mut g = self.lock();
        g.1.retain(|k| k != sha256);
        g.1.push_back(sha256.to_string());
        g.0.insert(sha256.to_string(), code);
        while g.1.len() > self.capacity {
            if let Some(old) = g.1.pop_front() {
                g.0.remove(&old);
            }
        }
    }

    pub fn remove(&self, sha256: &str) {
        let mut g = self.lock();
        g.0.remove(sha256);
        g.1.retain(|k| k != sha256);
    }
}

#[derive(Default)]
struct Shared {
    started: bool,
    ended: bool,
    /// Set by dispose or a failure: the thread leaves, and the listener hears nothing more.
    disposed: bool,
    gc_requested: bool,
    /// The live VM, for dispose's interrupt from another thread; cleared before the VM is freed.
    vm: Option<RawVm>,
    /// The throwaway compiler while it compiles, the same way.
    compiler: Option<RawVm>,
    last_memory: Memory,
}

struct Inner {
    name: String,
    limits: VmLimits,
    cache: Arc<BytecodeCache>,
    queue: HostQueue,
    shared: Mutex<Shared>,
    ended: Condvar,
    listener: OnceLock<Arc<dyn VmListener>>,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn disposed(&self) -> bool {
        self.lock().disposed
    }

    fn log(&self, level: i32, message: &str) {
        if let Some(l) = self.listener.get() {
            l.on_log(level, message);
        }
    }

    /// Reports a failure once, from any thread; a script running now is stopped, and the thread leaves.
    fn fail(&self, kind: FailureKind, message: String, details: Option<String>) {
        let first = {
            let mut s = self.lock();
            let first = !s.disposed;
            s.disposed = true;
            if first {
                s.interrupt();
            }
            // No thread to end it: `start` won't run one now.
            if first && !s.started {
                Self::mark_ended(&mut s, &self.ended);
            }
            first
        };
        if !first {
            return;
        }
        self.queue.close();
        if let Some(l) = self.listener.get() {
            l.on_failure(VmFailure {
                kind,
                message,
                details,
            });
        }
    }

    fn mark_ended(s: &mut Shared, ended: &Condvar) {
        s.ended = true;
        ended.notify_all();
    }
}

impl Shared {
    /// Stops what runs now, the VM's script or the compile, at its next poll.
    fn interrupt(&self) {
        for vm in [self.vm, self.compiler].into_iter().flatten() {
            // SAFETY: each is cleared under this lock before its VM is freed.
            unsafe { vm.set_deadline(1) };
        }
    }
}

/// See the module's documentation. `post`, `gc`, `dispose` and `fail` are safe from any thread; `dispose`
/// interrupts a running script at once and the thread frees the VM as it leaves, without another callback.
#[derive(Clone)]
pub struct WorkerVm {
    inner: Arc<Inner>,
}

impl WorkerVm {
    pub fn new(name: impl Into<String>, limits: VmLimits, cache: Arc<BytecodeCache>) -> Self {
        Self {
            inner: Arc::new(Inner {
                name: name.into(),
                limits,
                cache,
                queue: HostQueue::default(),
                shared: Mutex::new(Shared::default()),
                ended: Condvar::new(),
                listener: OnceLock::new(),
            }),
        }
    }

    pub fn name(&self) -> &str {
        &self.inner.name
    }

    /// Installs the listener before [`start`](Self::start), for a VM that other threads reach first (`post` and
    /// `fail` from the runtime): a failure before the thread starts is heard too. The first listener stays.
    pub fn listen(&self, listener: Arc<dyn VmListener>) {
        let _ = self.inner.listener.set(listener);
    }

    /// Starts the thread, loads (cached bytecode or a compile of `source`) and evaluates the bundle. `listener` is
    /// the VM's unless [`listen`](Self::listen) installed one already.
    pub fn start(&self, source: Option<Vec<u8>>, sha256: String, listener: Arc<dyn VmListener>) {
        {
            let mut s = self.inner.lock();
            assert!(!s.started, "WorkerVm {} started twice", self.inner.name);
            s.started = true;
            if s.disposed {
                Inner::mark_ended(&mut s, &self.inner.ended);
                return;
            }
        }
        self.listen(listener);
        let inner = self.inner.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("iii-vm-{}", self.inner.name))
            .stack_size(THREAD_STACK_BYTES)
            .spawn(move || Runner::new(inner).run(source, &sha256));
        if let Err(e) = spawned {
            self.inner.fail(
                FailureKind::Internal,
                "The VM couldn't be created.".into(),
                Some(format!("thread: {e}")),
            );
            let mut s = self.inner.lock();
            Inner::mark_ended(&mut s, &self.inner.ended);
        }
    }

    /// Queues one host→VM entry (a JSON array as text) for the next turn; false when the VM is gone. Past 64 MiB of
    /// entries waiting (the VM fell that far behind) the VM fails with `Protocol`.
    pub fn post(&self, text: String, key: Option<String>, droppable: bool) -> bool {
        if !self.inner.queue.post(text, key, droppable) {
            return false;
        }
        let bytes = self.inner.queue.bytes();
        if bytes > MAX_PENDING_HOST_BYTES {
            self.inner.fail(
                FailureKind::Protocol,
                "The app's input to the UI piled up.".into(),
                Some(format!(
                    "{bytes} bytes of entries waiting for the VM, more than {MAX_PENDING_HOST_BYTES}"
                )),
            );
            return false;
        }
        true
    }

    /// What the entries waiting for the VM's next turns hold ([`HostQueue::bytes`]).
    pub fn pending_bytes(&self) -> usize {
        self.inner.queue.bytes()
    }

    pub fn gc(&self) {
        let live = {
            let mut s = self.inner.lock();
            if !s.disposed {
                s.gc_requested = true;
            }
            !s.disposed
        };
        if live {
            self.inner.queue.wake();
        }
    }

    /// The last sample (every 2 s on the VM thread).
    pub fn memory(&self) -> Memory {
        self.inner.lock().last_memory
    }

    pub fn disposed(&self) -> bool {
        self.inner.disposed()
    }

    /// Stops the thread and frees the VM. Idempotent; pending entries are dropped; the listener hears nothing more.
    pub fn dispose(&self) {
        let first = {
            let mut s = self.inner.lock();
            if s.disposed {
                false
            } else {
                s.disposed = true;
                s.interrupt();
                if !s.started {
                    Inner::mark_ended(&mut s, &self.inner.ended);
                }
                true
            }
        };
        if first {
            self.inner.queue.close();
        }
    }

    /// Stops the VM for a reason of the host's (the lease, the order of the posts): the listener hears it as the
    /// VM's own failure, once.
    pub fn fail(&self, kind: FailureKind, message: impl Into<String>, details: Option<String>) {
        self.inner.fail(kind, message.into(), details);
    }

    /// Waits until the thread has freed the VM (tests; the runtime never waits).
    pub fn await_termination(&self, timeout: Duration) -> bool {
        let until = Instant::now() + timeout;
        let mut s = self.inner.lock();
        while !s.ended {
            let now = Instant::now();
            if now >= until {
                return false;
            }
            s = self
                .inner
                .ended
                .wait_timeout(s, until - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        true
    }
}

/// What the script's `__host_send` and the runner share on the VM thread.
#[derive(Default)]
struct SinkState {
    loading: bool,
    ready_seen: bool,
    listener_error: Option<String>,
    warned_kind: bool,
}

/// The VM thread's side.
struct Runner {
    inner: Arc<Inner>,
    sink: Rc<RefCell<SinkState>>,
    warned_watchdog: bool,
    exceptions: FailureWindow,
}

impl Runner {
    fn new(inner: Arc<Inner>) -> Self {
        Self {
            inner,
            sink: Rc::new(RefCell::new(SinkState::default())),
            warned_watchdog: false,
            exceptions: FailureWindow::new(
                EXCEPTIONS_FATAL,
                Duration::from_millis(EXCEPTION_WINDOW_MS),
            ),
        }
    }

    fn fail(&self, kind: FailureKind, message: impl Into<String>, details: Option<String>) {
        self.inner.fail(kind, message.into(), details);
    }

    fn log(&self, level: i32, message: &str) {
        self.inner.log(level, message);
    }

    fn run(mut self, source: Option<Vec<u8>>, sha256: &str) {
        // Also when a listener's panic unwinds the thread.
        let mut end = Ending {
            inner: self.inner.clone(),
            slot: None,
        };
        self.run_inner(source, sha256, &mut end.slot);
    }

    fn run_inner(&mut self, source: Option<Vec<u8>>, sha256: &str, slot: &mut Option<QuickJs>) {
        let Some(code) = self.bytecode(source.as_deref(), sha256, false) else {
            return;
        };
        let vm = match QuickJs::new(Options {
            memory_limit: self.inner.limits.heap_bytes,
            max_stack_size: self.inner.limits.stack_bytes,
            flags: NO_EVAL | HOST_GLOBALS,
            max_message_bytes: MAX_MESSAGE_BYTES,
            host: Some(self.host_sink()),
            log: Some(self.log_sink()),
        }) {
            Ok(vm) => vm,
            Err(e) => {
                self.fail(
                    FailureKind::Internal,
                    "The VM couldn't be created.",
                    Some(e.message),
                );
                return;
            }
        };
        {
            let mut s = self.inner.lock();
            if s.disposed {
                return;
            }
            s.vm = Some(vm.raw());
        }
        let vm = slot.insert(vm);
        let loaded = self.load(vm, code, source.as_deref(), sha256);
        // Needed only to compile again a cached bytecode the engine refused while loading.
        drop(source);
        if loaded {
            self.turns(vm);
        }
    }

    fn host_sink(&self) -> quickjs::HostSink {
        let inner = self.inner.clone();
        let state = self.sink.clone();
        Box::new(move |data: &[u8], kind: Kind| {
            if inner.disposed() {
                return false;
            }
            if kind != Kind::BinV1 {
                let warn = {
                    let mut s = state.borrow_mut();
                    let first = !s.warned_kind;
                    s.warned_kind = true;
                    first
                };
                if warn {
                    let what = if kind == Kind::Text {
                        "string"
                    } else {
                        "byte buffer"
                    };
                    inner.log(
                        LOG_WARN,
                        &format!("__host_send takes an array of entries; a {what} was refused."),
                    );
                }
                return false;
            }
            {
                let mut s = state.borrow_mut();
                if s.loading && !s.ready_seen && skim::has_entry(data, skim::READY) {
                    s.ready_seen = true;
                }
            }
            let Some(listener) = inner.listener.get() else {
                return false;
            };
            match listener.on_message(data) {
                Ok(()) => true,
                Err(e) => {
                    // The script's call throws; the turn ends with a failure.
                    let mut s = state.borrow_mut();
                    if s.listener_error.is_none() {
                        s.listener_error = Some(e);
                    }
                    false
                }
            }
        })
    }

    fn log_sink(&self) -> quickjs::LogSink {
        let inner = self.inner.clone();
        Box::new(move |level: i32, line: &str| {
            if !inner.disposed() {
                inner.log(level, line);
            }
        })
    }

    /// The bytecode for `sha256`: cached (unless `fresh`) or compiled from `source` and cached; None after a
    /// failure.
    fn bytecode(
        &mut self,
        source: Option<&[u8]>,
        sha256: &str,
        fresh: bool,
    ) -> Option<Arc<Bytecode>> {
        if !fresh && let Some(cached) = self.inner.cache.get(sha256) {
            return Some(cached);
        }
        let Some(source) = source else {
            self.fail(
                FailureKind::Bytecode,
                "The UI's compiled script is gone and its source wasn't given.",
                Some(format!("sha256 {sha256}")),
            );
            return None;
        };
        let actual = crate::sha256_hex(source);
        if actual != sha256 {
            self.fail(
                FailureKind::Internal,
                "The script doesn't match its hash.",
                Some(format!("expected {sha256}, got {actual}")),
            );
            return None;
        }
        // A throwaway VM with eval: the script's VM can't compile. Within a budget of its own (here only: a regex
        // literal can keep the engine's regex compiler busy for seconds, and it polls the deadline), and in
        // `Shared::compiler` meanwhile, so dispose and a failure stop it too.
        let mut compiler = match QuickJs::new(Options {
            memory_limit: self.inner.limits.heap_bytes,
            max_stack_size: self.inner.limits.stack_bytes,
            ..Options::default()
        }) {
            Ok(c) => c,
            Err(e) => {
                self.fail(
                    FailureKind::Internal,
                    "The VM couldn't be created.",
                    Some(e.message),
                );
                return None;
            }
        };
        let budget_ms = self.inner.limits.compile_budget_ms;
        let watched = {
            let mut s = self.inner.lock();
            if s.disposed {
                return None;
            }
            s.compiler = Some(compiler.raw());
            compiler.set_deadline(budget_ms * 1_000_000)
        };
        self.warn_unwatched(watched);
        let compiled = compiler.compile(source, &format!("{}.js", self.inner.name));
        self.inner.lock().compiler = None;
        drop(compiler);
        let code = match compiled {
            Ok(code) => Arc::new(code),
            Err(e) if e.status == Status::Interrupted => {
                self.fail(
                    FailureKind::Watchdog,
                    format!("Compiling the UI took more than {budget_ms} ms."),
                    Some(e.message),
                );
                return None;
            }
            Err(e) => {
                self.sink.borrow_mut().loading = true;
                self.fail_with(&e);
                return None;
            }
        };
        // Returned as compiled: the cache may not keep it (a capacity of 0, or evicted at once).
        self.inner.cache.put(sha256, code.clone());
        Some(code)
    }

    /// Runs the bundle and its first microtasks; false after a failure (or a dispose).
    fn load(
        &mut self,
        vm: &mut QuickJs,
        first: Arc<Bytecode>,
        source: Option<&[u8]>,
        sha256: &str,
    ) -> bool {
        let mut code = first;
        self.sink.borrow_mut().loading = true;
        let mut attempt = 0;
        loop {
            if !self.arm(vm, self.inner.limits.load_budget_ms) {
                return false;
            }
            let result = vm
                .run_bytecode(&code)
                .and_then(|_| vm.run_jobs().map(|_| ()));
            self.disarm(vm);
            match result {
                Ok(()) => break,
                Err(e) if e.status == Status::Invalid && attempt == 0 => {
                    attempt += 1;
                    self.log(
                        LOG_WARN,
                        "The cached compiled script was refused; compiling it again.",
                    );
                    self.inner.cache.remove(sha256);
                    let Some(fresh) = self.bytecode(source, sha256, true) else {
                        return false;
                    };
                    code = fresh;
                }
                Err(e) => {
                    self.fail_with(&e);
                    return false;
                }
            }
        }
        let (listener_error, ready_seen) = {
            let mut s = self.sink.borrow_mut();
            s.loading = false;
            (s.listener_error.clone(), s.ready_seen)
        };
        if self.inner.disposed() {
            return false;
        }
        if let Some(e) = listener_error {
            self.fail(
                FailureKind::Internal,
                "The app failed to take a message from the script.",
                Some(e),
            );
            return false;
        }
        if !ready_seen {
            self.fail(
                FailureKind::Protocol,
                "This bundle didn't call defineApp.",
                None,
            );
            return false;
        }
        self.sample(vm);
        !self.inner.disposed()
    }

    fn turns(&mut self, vm: &mut QuickJs) {
        let mut batch: Vec<Entry> = Vec::with_capacity(MAX_ENTRIES_PER_TURN);
        let sample_every = (MEMORY_SAMPLE_MS * 1_000_000) as i64;
        let mut next_sample = now_ns() + sample_every;
        let mut ran_since_sample = false;
        while !self.inner.disposed() {
            // Sleep until an entry, a due timer, or (when something ran since the last one) the next sample; not at
            // all while promise jobs wait (a job that threw stops the run and leaves the ones after it).
            let timer = vm.next_timer();
            let to_sample = if ran_since_sample {
                (next_sample - now_ns()).max(0)
            } else {
                -1
            };
            let wait = if vm.has_jobs() {
                0
            } else if timer < 0 {
                to_sample
            } else if to_sample < 0 {
                timer
            } else {
                timer.min(to_sample)
            };
            if !self
                .inner
                .queue
                .drain(wait, MAX_ENTRIES_PER_TURN, &mut batch)
                || self.inner.disposed()
            {
                break;
            }
            let dropped = self.inner.queue.drop_report(Instant::now());
            if dropped > 0 {
                self.log(
                    LOG_WARN,
                    &format!("Dropped {dropped} trigger entries: the script fell behind."),
                );
            }
            let gc_now = {
                let mut s = self.inner.lock();
                std::mem::take(&mut s.gc_requested)
            };
            if gc_now {
                vm.gc();
                ran_since_sample = true;
                next_sample = now_ns();
            }
            if !batch.is_empty() {
                let mut message = String::with_capacity(
                    batch.iter().map(|e| e.text.len() + 1).sum::<usize>() + 2,
                );
                message.push('[');
                for (i, e) in batch.iter().enumerate() {
                    if i > 0 {
                        message.push(',');
                    }
                    message.push_str(&e.text);
                }
                message.push(']');
                batch.clear();
                self.step(vm, |vm| vm.deliver_text(message.as_bytes()));
                ran_since_sample = true;
            }
            if !self.inner.disposed() && vm.next_timer() == 0 {
                self.step(vm, |vm| vm.run_timers().map(|_| ()));
                ran_since_sample = true;
            }
            if !self.inner.disposed() && vm.has_jobs() {
                self.step(vm, |vm| vm.run_jobs().map(|_| ()));
                ran_since_sample = true;
            }
            if self.inner.disposed() {
                break;
            }
            let listener_error = self.sink.borrow().listener_error.clone();
            if let Some(e) = listener_error {
                self.fail(
                    FailureKind::Internal,
                    "The app failed to take a message from the script.",
                    Some(e),
                );
                break;
            }
            if ran_since_sample && now_ns() >= next_sample {
                self.sample(vm);
                ran_since_sample = false;
                next_sample = now_ns() + sample_every;
            }
        }
    }

    /// Sets the deadline for a call unless the VM is being disposed (under the lock, so dispose's interrupt can't
    /// be lost).
    fn arm(&mut self, vm: &mut QuickJs, budget_ms: u64) -> bool {
        let budget = budget_ms * 1_000_000;
        let (armed, watched) = {
            let s = self.inner.lock();
            if s.disposed {
                (false, true)
            } else {
                (true, vm.set_deadline(budget))
            }
        };
        self.warn_unwatched(watched);
        armed
    }

    fn warn_unwatched(&mut self, watched: bool) {
        if !watched && !self.warned_watchdog {
            self.warned_watchdog = true;
            self.log(
                LOG_WARN,
                "The watchdog's thread could not start: a step may run past its budget.",
            );
        }
    }

    fn disarm(&self, vm: &mut QuickJs) {
        vm.set_deadline(0);
    }

    /// One step of a turn, within the step budget.
    fn step(
        &mut self,
        vm: &mut QuickJs,
        call: impl FnOnce(&mut QuickJs) -> Result<(), ScriptError>,
    ) {
        if !self.arm(vm, self.inner.limits.step_budget_ms) {
            return;
        }
        let result = call(vm);
        self.disarm(vm);
        if let Err(e) = result {
            match e.status {
                Status::Exception | Status::Invalid => self.turn_exception(&e),
                _ => self.fail_with(&e),
            }
        }
    }

    /// An exception that escaped the script in a turn: logged, and fatal when they come too often.
    fn turn_exception(&mut self, e: &ScriptError) {
        if self.inner.disposed() {
            return;
        }
        self.log(LOG_ERROR, &e.message);
        if self.exceptions.record(Instant::now()) {
            self.fail(
                FailureKind::Exception,
                format!(
                    "It failed {EXCEPTIONS_FATAL} times in {} s. Last: {}",
                    EXCEPTION_WINDOW_MS / 1000,
                    first_line(&e.message)
                ),
                Some(e.message.clone()),
            );
        }
    }

    fn fail_with(&self, e: &ScriptError) {
        let details = Some(e.message.clone());
        let limits = self.inner.limits;
        match e.status {
            Status::Interrupted => {
                let message = if self.sink.borrow().loading {
                    format!("Loading took more than {} ms.", limits.load_budget_ms)
                } else {
                    format!("A script ran for more than {} ms.", limits.step_budget_ms)
                };
                self.fail(FailureKind::Watchdog, message, details)
            }
            Status::OutOfMemory => self.fail(
                FailureKind::OutOfMemory,
                format!("It used more than {} MB.", limits.heap_bytes >> 20),
                details,
            ),
            Status::Invalid => self.fail(
                FailureKind::Bytecode,
                "The UI's compiled script was refused.",
                details,
            ),
            Status::Exception => self.fail(
                FailureKind::Exception,
                first_line(&e.message).to_string(),
                details,
            ),
        }
    }

    fn sample(&self, vm: &mut QuickJs) {
        let m = vm.memory();
        self.inner.lock().last_memory = m;
        if let Some(l) = self.inner.listener.get()
            && !self.inner.disposed()
        {
            l.on_memory(m);
        }
        let heap = self.inner.limits.heap_bytes;
        if m.malloc_size as f64 > heap as f64 * MEMORY_FATAL_SHARE {
            self.fail(
                FailureKind::OutOfMemory,
                format!("It used more than {} MB.", heap >> 20),
                Some(format!("engine heap {} of {heap} bytes", m.malloc_size)),
            );
        }
    }
}

/// The end of a VM's thread, as it returns or unwinds: the VM out of dispose's reach under the lock, then freed
/// outside it; then the queue closed and the thread marked ended.
struct Ending {
    inner: Arc<Inner>,
    slot: Option<QuickJs>,
}

impl Drop for Ending {
    fn drop(&mut self) {
        if std::thread::panicking() {
            // A listener's panic unwound the thread: the VM fails (disposed, so its runtime session leaves), unlike
            // a dispose. A second panic, from the listener's failure, stays here: out of a drop it would abort.
            let inner = self.inner.clone();
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                inner.fail(
                    FailureKind::Internal,
                    "The UI stopped on an error of the runtime's.".into(),
                    Some("the VM's thread panicked".into()),
                );
            }));
        }
        self.inner.lock().vm = None;
        drop(self.slot.take());
        self.inner.queue.close();
        let mut s = self.inner.lock();
        Inner::mark_ended(&mut s, &self.inner.ended);
    }
}

/// Up to the first line break of any kind.
fn first_line(s: &str) -> &str {
    s.split([
        '\n', '\r', '\u{2028}', '\u{2029}', '\u{85}', '\u{0B}', '\u{0C}',
    ])
    .next()
    .unwrap_or("")
}

/// Counts events in a sliding window: `record` says when `limit` of them fell within `window`.
pub struct FailureWindow {
    limit: usize,
    window: Duration,
    times: VecDeque<Instant>,
}

impl FailureWindow {
    pub fn new(limit: usize, window: Duration) -> Self {
        Self {
            limit,
            window,
            times: VecDeque::new(),
        }
    }

    pub fn record(&mut self, now: Instant) -> bool {
        self.times.push_back(now);
        while let Some(&first) = self.times.front() {
            if now.duration_since(first) >= self.window {
                self.times.pop_front();
            } else {
                break;
            }
        }
        self.times.len() >= self.limit
    }
}

/// A monotonic clock in ns, from the process's first call.
fn now_ns() -> i64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_counts_within_its_span() {
        let mut w = FailureWindow::new(3, Duration::from_secs(10));
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert!(!w.record(at(0)));
        assert!(!w.record(at(1)));
        // The first two leave the window before the third comes.
        assert!(!w.record(at(11)));
        assert!(!w.record(at(12)));
        assert!(w.record(at(13)));
    }

    #[test]
    fn first_line_stops_at_any_break() {
        assert_eq!(first_line("Error: x\n  at y"), "Error: x");
        assert_eq!(first_line("a\r\nb"), "a");
        assert_eq!(first_line("one"), "one");
    }

    fn code() -> Arc<Bytecode> {
        let mut compiler = QuickJs::new(Options::default()).unwrap();
        Arc::new(compiler.compile(b"1", "t.js").unwrap())
    }

    #[test]
    fn the_cache_keeps_the_most_recent() {
        let c = BytecodeCache::new(2);
        c.put("a", code());
        c.put("b", code());
        assert!(c.get("a").is_some());
        c.put("c", code());
        assert!(c.contains("a"));
        assert!(!c.contains("b"));
        assert!(c.contains("c"));
        c.remove("a");
        assert!(!c.contains("a"));
    }
}
