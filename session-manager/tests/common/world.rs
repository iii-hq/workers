//! Per-scenario World.
//!
//! Carries two stacks side by side:
//!
//! - **@pure**: a fresh production stack per scenario — real handlers,
//!   real service, real emitter — backed by a real `FsStore` over a
//!   per-scenario tempdir, deterministic `SeqIds` / `FakeClock`, and a
//!   recording deliverer that applies observers' filters the way iii
//!   does. No engine involved; ids, timestamps and on-disk files are
//!   exact. `reopen_fs` swaps in a fresh `FsStore` over the same
//!   directory (same ids/clock) to simulate a worker restart.
//! - **@engine**: the shared engine connection (`None` when
//!   unreachable, so `@engine` steps soft-skip), alias bookkeeping for
//!   the real (random) ids, the scenario's engine observers, named
//!   in-process bridged-instance stacks for the bridge propagation
//!   scenarios, and a second fs-mode runtime for the adapter hot-reload
//!   scenarios.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use cucumber::World;
use iii_sdk::{IIIClient, ObserverHandle};
use serde_json::Value;

use session_manager::config::WorkerConfig;
use session_manager::error::SessionError;
use session_manager::events::Emitter;
use session_manager::functions::{
    Deps, append, append_many, archive, attachment_mention, create, delete, delete_attachment,
    ensure, fork, get, get_attachment, get_message, list, list_attachments, mention, messages,
    messages_range, messages_tail, patch_meta, put_attachment, read_attachment, search,
    set_active_leaf, set_draft, set_harness, set_meta, set_status, sizes, unarchive,
    update_message, upload_abort, upload_chunk, upload_finish, upload_start, upload_status,
};
use session_manager::reader::Reader;
use session_manager::service::SessionService;
use session_manager::store::FsStore;

use super::bridge::BridgeStack;
use super::ids::{FakeClock, SeqIds};
use super::recorder::{Recorder, RecorderDeliverer};
use super::reload::ReloadableInstance;

#[derive(World)]
#[world(init = Self::new)]
pub struct SessionWorld {
    /// @pure stack, rebuilt before every scenario.
    pub deps: Arc<Deps>,
    pub store: Arc<FsStore>,
    pub emitter: Arc<Emitter>,
    pub recorder: Recorder,
    pub clock: Arc<FakeClock>,
    pub ids: Arc<SeqIds>,
    /// Data directory of the @pure FsStore (inside `_fs_guard`).
    pub fs_dir: PathBuf,
    _fs_guard: Option<tempfile::TempDir>,

    /// Outcome of the most recent call (pure, bridge, or engine).
    pub last_response: Option<Value>,
    pub last_error: Option<String>,
    /// Set when an engine-dependent step soft-skipped (no engine
    /// reachable); generic assertion steps then pass vacuously instead
    /// of panicking about a call that never happened.
    pub soft_skipped: bool,

    /// Alias -> value (e.g. "S1" -> a real session id) used by `${X}`
    /// substitution in payload docstrings.
    pub aliases: HashMap<String, String>,

    /// Shared engine connection; `None` soft-skips @engine steps.
    pub engine: Option<Arc<IIIClient>>,
    /// Alias -> the scenario's engine observers.
    pub engine_observers: HashMap<String, EngineObserver>,
    /// Named in-process bridged-instance stacks (@engine bridge tests).
    pub bridges: HashMap<String, BridgeStack>,
    /// A second fs-mode runtime whose adapter the scenario changes
    /// (@engine hot-reload tests).
    pub reloadable: Option<ReloadableInstance>,
}

/// An observer the scenario created on the engine, and the recorder
/// function it delivers to.
pub struct EngineObserver {
    pub target: String,
    pub handle: ObserverHandle,
}

impl std::fmt::Debug for SessionWorld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionWorld")
            .field("engine_connected", &self.engine.is_some())
            .field("last_error", &self.last_error)
            .finish()
    }
}

impl SessionWorld {
    pub fn new() -> Self {
        let pure = build_pure_stack();
        Self {
            deps: pure.deps,
            store: pure.store,
            emitter: pure.emitter,
            recorder: pure.recorder,
            clock: pure.clock,
            ids: pure.ids,
            fs_dir: pure.fs_dir,
            _fs_guard: Some(pure.guard),
            last_response: None,
            last_error: None,
            soft_skipped: false,
            aliases: HashMap::new(),
            engine: None,
            engine_observers: HashMap::new(),
            bridges: HashMap::new(),
            reloadable: None,
        }
    }

    /// Dispose the scenario's engine observers and bridge relays, so their
    /// targets stop receiving events. Runs after every scenario.
    pub async fn retire_engine_observers(&mut self) {
        for (_, observer) in self.engine_observers.drain() {
            let _ = observer.handle.dispose().await;
        }
        for (_, stack) in self.bridges.drain() {
            stack.relay.detach().await;
        }
    }

    /// Fresh pure stack + cleared bookkeeping. Runs before every scenario.
    pub fn reset_pure(&mut self) {
        let pure = build_pure_stack();
        self.deps = pure.deps;
        self.store = pure.store;
        self.emitter = pure.emitter;
        self.recorder = pure.recorder;
        self.clock = pure.clock;
        self.ids = pure.ids;
        self.fs_dir = pure.fs_dir;
        self._fs_guard = Some(pure.guard);
        self.last_response = None;
        self.last_error = None;
        self.soft_skipped = false;
        self.aliases.clear();
        self.engine_observers.clear();
        self.bridges.clear();
        self.reloadable = None;
    }

    /// Mark the scenario as engine-dependent-but-skipped. Returns true
    /// (and records the skip) when no engine is reachable.
    pub fn skip_without_engine(&mut self) -> bool {
        if self.engine.is_none() {
            self.soft_skipped = true;
            return true;
        }
        false
    }

    /// Simulate a worker restart: a brand-new `FsStore` (empty cache)
    /// over the same directory, same ids/clock so the sequence
    /// continues, same emitter/observers/recorder.
    pub fn reopen_fs(&mut self) {
        self.reopen_fs_with(WorkerConfig::default());
    }

    /// Like [`Self::reopen_fs`], with an operator config — the way a
    /// `configuration::set` of a per-call limit reaches the service.
    pub fn reopen_fs_with(&mut self, cfg: WorkerConfig) {
        let store = Arc::new(FsStore::new(&self.fs_dir).expect("reopen FsStore"));
        let service = Arc::new(SessionService::with_parts(
            store,
            self.ids.clone(),
            self.clock.clone(),
            &cfg,
        ));
        self.deps = Arc::new(Deps {
            service,
            sink: self.emitter.clone(),
            reader: Reader::Anybody,
        });
    }

    /// Replace `${alias}` placeholders with stashed values.
    pub fn substitute(&self, text: &str) -> String {
        let mut out = text.to_string();
        for (alias, value) in &self.aliases {
            out = out.replace(&format!("${{{alias}}}"), value);
        }
        out
    }

    /// Drive a `session::*` function through the production handler
    /// (@pure). Mirrors the bus contract: serde rejects malformed
    /// requests, handler errors carry `code: message`.
    pub async fn call_pure(&mut self, function: &str, payload: Value) {
        let result = dispatch(&self.deps, function, payload).await;
        self.record_outcome(result);
    }

    /// [`Self::call_pure`] with a call the harness makes for an agent.
    pub async fn call_as_agent(&mut self, function: &str, payload: Value) {
        let deps = Deps {
            service: self.deps.service.clone(),
            sink: self.deps.sink.clone(),
            reader: Reader::Agent,
        };
        let result = dispatch(&deps, function, payload).await;
        self.record_outcome(result);
    }

    /// Drive a function through a named bridged-instance stack
    /// (@engine bridge scenarios).
    pub async fn call_via_bridge(&mut self, instance: &str, function: &str, payload: Value) {
        let deps = self
            .bridges
            .get(instance)
            .unwrap_or_else(|| panic!("no bridged instance named `{instance}`"))
            .deps
            .clone();
        let result = dispatch(&deps, function, payload).await;
        self.record_outcome(result);
    }

    fn record_outcome(&mut self, result: Result<Value, String>) {
        match result {
            Ok(v) => {
                self.last_response = Some(v);
                self.last_error = None;
            }
            Err(e) => {
                self.last_response = None;
                self.last_error = Some(e);
            }
        }
    }
}

struct PureStack {
    deps: Arc<Deps>,
    store: Arc<FsStore>,
    emitter: Arc<Emitter>,
    recorder: Recorder,
    clock: Arc<FakeClock>,
    ids: Arc<SeqIds>,
    fs_dir: PathBuf,
    guard: tempfile::TempDir,
}

fn build_pure_stack() -> PureStack {
    let cfg = WorkerConfig::default();
    let guard = tempfile::tempdir().expect("create scenario tempdir");
    let fs_dir = guard.path().to_path_buf();
    let clock = Arc::new(FakeClock::new());
    let ids = Arc::new(SeqIds::default());
    let store = Arc::new(FsStore::new(&fs_dir).expect("open scenario FsStore"));
    let service = Arc::new(SessionService::with_parts(
        store.clone(),
        ids.clone(),
        clock.clone(),
        &cfg,
    ));
    let recorder = Recorder::new();
    let emitter = Arc::new(Emitter::new(Arc::new(RecorderDeliverer(recorder.clone()))));
    let deps = Arc::new(Deps {
        service,
        sink: emitter.clone(),
        reader: Reader::Anybody,
    });
    PureStack {
        deps,
        store,
        emitter,
        recorder,
        clock,
        ids,
        fs_dir,
        guard,
    }
}

fn parse<T: serde::de::DeserializeOwned>(payload: Value) -> Result<T, String> {
    serde_json::from_value(payload).map_err(|e| format!("invalid request: {e}"))
}

fn out<T: serde::Serialize>(result: Result<T, SessionError>) -> Result<Value, String> {
    result
        .map(|v| serde_json::to_value(v).expect("responses always serialize"))
        .map_err(|e| e.to_string())
}

/// An engine with this worker alone: a text file needs no other.
struct NoOtherWorker;

#[async_trait::async_trait]
impl read_attachment::Bus for NoOtherWorker {
    async fn registered(&self, _function_id: &str) -> bool {
        false
    }

    async fn call(
        &self,
        function_id: &str,
        _payload: Value,
        _timeout_ms: u64,
    ) -> Result<Value, String> {
        Err(format!("no worker has {function_id}"))
    }
}

/// Dispatch by function id to the same `handle` functions the binary
/// registers — the full production path minus the WebSocket.
pub async fn dispatch(deps: &Deps, function: &str, payload: Value) -> Result<Value, String> {
    match function {
        "session::create" => out(create::handle(deps, parse(payload)?).await),
        "session::ensure" => out(ensure::handle(deps, parse(payload)?).await),
        "session::get" => out(get::handle(deps, parse(payload)?).await),
        "session::list" => out(list::handle(deps, parse(payload)?).await),
        "session::set-meta" => out(set_meta::handle(deps, parse(payload)?).await),
        "session::patch-meta" => out(patch_meta::handle(deps, parse(payload)?).await),
        "session::archive" => out(archive::handle(deps, parse(payload)?).await),
        "session::unarchive" => out(unarchive::handle(deps, parse(payload)?).await),
        "session::sizes" => out(sizes::handle(deps, parse(payload)?).await),
        "session::search" => out(search::handle(deps, parse(payload)?).await),
        "session::mention::search" => out(mention::search(deps, parse(payload)?).await),
        "session::attachments::mention::search" => {
            out(attachment_mention::search(deps, parse(payload)?).await)
        }
        "session::attachments::mention::get" => {
            out(attachment_mention::get(deps, parse(payload)?).await)
        }
        "session::read-attachment" => {
            out(read_attachment::handle(deps, &NoOtherWorker, parse(payload)?).await)
        }
        "session::set-harness" => out(set_harness::handle(deps, parse(payload)?).await),
        "session::set-draft" => out(set_draft::handle(deps, parse(payload)?).await),
        "session::set-status" => out(set_status::handle(deps, parse(payload)?).await),
        "session::delete" => out(delete::handle(deps, parse(payload)?).await),
        "session::append" => out(append::handle(deps, parse(payload)?).await),
        "session::append-many" => out(append_many::handle(deps, parse(payload)?).await),
        "session::update-message" => out(update_message::handle(deps, parse(payload)?).await),
        "session::messages" => out(messages::handle(deps, parse(payload)?).await),
        "session::get-message" => out(get_message::handle(deps, parse(payload)?).await),
        "session::messages-tail" => out(messages_tail::handle(deps, parse(payload)?).await),
        "session::messages-range" => out(messages_range::handle(deps, parse(payload)?).await),
        "session::fork" => out(fork::handle(deps, parse(payload)?).await),
        "session::set-active-leaf" => out(set_active_leaf::handle(deps, parse(payload)?).await),
        "session::put-attachment" => out(put_attachment::handle(deps, parse(payload)?).await),
        "session::upload-start" => out(upload_start::handle(deps, parse(payload)?).await),
        "session::upload-chunk" => out(upload_chunk::handle(deps, parse(payload)?).await),
        "session::upload-status" => out(upload_status::handle(deps, parse(payload)?).await),
        "session::upload-finish" => out(upload_finish::handle(deps, parse(payload)?).await),
        "session::upload-abort" => out(upload_abort::handle(deps, parse(payload)?).await),
        "session::get-attachment" => out(get_attachment::handle(deps, parse(payload)?).await),
        "session::list-attachments" => out(list_attachments::handle(deps, parse(payload)?).await),
        "session::delete-attachment" => out(delete_attachment::handle(deps, parse(payload)?).await),
        other => Err(format!("unknown function {other}")),
    }
}
