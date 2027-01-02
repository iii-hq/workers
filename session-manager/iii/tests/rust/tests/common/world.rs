//! What one scenario has: a worker of its own, started when the scenario first calls it.
//!
//! The scenarios name sessions, entries, attachments and uploads in the order in which they are made (`s_001`), which the
//! library of the Rust worker does for them. A program gives its own ids, so `Names` puts those in what it is asked, and the
//! names in what it answers and tells. `fs_dir` shows its folder with the names.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cucumber::World;
use iii_sdk::{Capture, Error, IIIClient, ObserverHandle, RegisterFunction, Source};
use regex::Regex;
use serde_json::{Value, json};
use session_manager::config::WorkerConfig;
use session_manager::types::SessionEntry;
use tokio::runtime::Handle;
use tokio::task::block_in_place;

use super::bridge::BridgeStack;
use super::program::{Program, call, client};
use super::recorder::Delivery;
use super::reload::ReloadableInstance;

/// An id of the program.
const OWN: &str = r"\b([seau])_[0-9a-f]{32}\b";
/// The ids of the program, by the names of the scenario.
#[derive(Clone, Default)]
struct Names(Arc<Mutex<HashMap<char, Vec<String>>>>);
impl Names {
    fn learn(&self, text: &str) {
        for m in Regex::new(OWN).unwrap().find_iter(text) {
            let (mut names, id) = (self.0.lock().unwrap(), m.as_str());
            let known = names.entry(id.chars().next().unwrap()).or_default();
            if !known.iter().any(|k| k == id) {
                known.push(id.into());
            }
        }
    }
    fn put(&self, text: &str) -> String {
        let named = Regex::new(r"\b([seau])_(\d{3})\b").unwrap();
        let names = self.0.lock().unwrap();
        let id = |c: &regex::Captures| {
            let at = c[2].parse::<usize>().unwrap().checked_sub(1);
            let id = at.and_then(|i| names.get(&c[1].chars().next().unwrap())?.get(i).cloned());
            id.unwrap_or_else(|| c[0].to_string())
        };
        named.replace_all(text, id).into_owned()
    }
    fn back(&self, text: &str) -> String {
        let names = self.0.lock().unwrap();
        let name = |c: &regex::Captures| {
            let (id, kind) = (&c[0], c[1].chars().next().unwrap());
            let at = names
                .get(&kind)
                .and_then(|all| all.iter().position(|k| k == id));
            at.map_or(id.to_string(), |i| format!("{kind}_{:03}", i + 1))
        };
        Regex::new(OWN)
            .unwrap()
            .replace_all(text, name)
            .into_owned()
    }
    /// What the program says, with the names.
    fn read(&self, v: &Value) -> Value {
        let text = v.to_string();
        self.learn(&text);
        serde_json::from_str(&self.back(&text)).unwrap()
    }
    fn write(&self, v: &Value) -> Value {
        serde_json::from_str(&self.put(&v.to_string())).unwrap()
    }
}

/// The time that the program sees.
pub struct Clock(PathBuf);
impl Clock {
    pub fn set(&self, ms: i64) {
        // In place: the program has the file open.
        use std::io::{Seek, Write};
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&self.0)
            .unwrap();
        f.rewind()
            .and_then(|_| f.write_all(&ms.to_ne_bytes()))
            .unwrap();
    }
    pub fn advance(&self, ms: i64) {
        let now = std::fs::read(&self.0).unwrap();
        self.set(i64::from_ne_bytes(now.try_into().unwrap()) + ms);
    }
}

/// Who observes the worker, and what they were told.
pub struct Heard {
    namespace: String,
    names: Names,
    observers: HashMap<String, ObserverHandle>,
    told: Arc<Mutex<Vec<Delivery>>>,
}
/// Takes note of every event of an observed kind, for the number of times that it was told.
const EVERY: &str = "every one: ";
impl Heard {
    pub fn observe(
        &mut self,
        id: &str,
        source: &str,
        filters: &Value,
        target: &str,
    ) -> Result<(), String> {
        block_in_place(|| {
            Handle::current().block_on(async {
                if !self.observers.contains_key(&format!("{EVERY}{source}")) {
                    self.add(&format!("{EVERY}{source}"), source, &json!({}), EVERY)
                        .await?;
                }
                self.add(id, source, filters, target).await
            })
        })
    }
    async fn add(
        &mut self,
        id: &str,
        source: &str,
        filters: &Value,
        target: &str,
    ) -> Result<(), String> {
        let (iii, told, names) = (client().await, self.told.clone(), self.names.clone());
        let (to, from) = (target.to_string(), source.to_string());
        let function = format!("bdd::heard-{}", uuid::Uuid::new_v4().simple());
        iii.register_function(
            function.clone(),
            RegisterFunction::new(move |call: Value| {
                let payload = names.read(&call["output"]);
                let heard = Delivery {
                    source: from.clone(),
                    function_id: to.clone(),
                    payload,
                };
                told.lock().unwrap().push(heard);
                Ok::<_, Error>(json!({}))
            }),
        );
        let source = Source::function(source)
            .namespace(self.namespace.as_str())
            .filters(self.names.write(filters));
        let observer = iii.observe(source.capture([Capture::Output]), function.as_str());
        match tokio::time::timeout(Duration::from_secs(10), observer.ready()).await {
            Ok(Ok(())) => self.observers.insert(id.into(), observer),
            Ok(Err(e)) => return Err(e.to_string()),
            Err(_) => return Err("the observer is not active".into()),
        };
        Ok(())
    }
    pub fn dispose(&mut self, id: &str) {
        let observer = self.observers.remove(id).expect("an observer");
        block_in_place(|| Handle::current().block_on(observer.dispose())).expect("dispose");
    }
    /// Everything that was told, once nothing more comes.
    fn heard(&self) -> Vec<Delivery> {
        let mut before = usize::MAX;
        loop {
            let told = self.told.lock().unwrap().clone();
            if self.observers.is_empty() || told.len() == before {
                return told;
            }
            before = told.len();
            std::thread::sleep(Duration::from_millis(60));
        }
    }
    pub fn all(&self) -> Vec<Delivery> {
        self.heard()
            .into_iter()
            .filter(|d| d.function_id != EVERY)
            .collect()
    }
    pub fn to_function(&self, id: &str) -> Vec<Delivery> {
        self.heard()
            .into_iter()
            .filter(|d| d.function_id == id)
            .collect()
    }
    /// How often an event was told. One that nobody observes can't be seen from here.
    pub fn calls_to(&self, source: &str) -> Vec<Value> {
        let all = self
            .heard()
            .into_iter()
            .filter(|d| d.function_id == EVERY && d.source == source);
        all.map(|d| d.payload).collect()
    }
    pub fn clear(&self) {
        self.heard();
        self.told.lock().unwrap().clear();
    }
}

/// The store below the worker, by its functions for the other side of a bridge.
pub struct Store(String, Names);
impl Store {
    pub async fn put_entry(&self, session_id: &str, entry: &SessionEntry) -> Result<(), String> {
        let asked = json!({ "session_id": session_id, "entry": entry });
        call(&self.0, "session::store::put-entry", self.1.write(&asked))
            .await
            .map(|_| ())
    }
}

pub struct EngineObserver {
    pub target: String,
    pub handle: ObserverHandle,
}

#[derive(World)]
#[world(init = Self::new)]
pub struct SessionWorld {
    namespace: String,
    program: Option<Program>,
    names: Names,
    guard: tempfile::TempDir,
    pub store: Store,
    pub recorder: Heard,
    pub clock: Clock,
    pub fs_dir: PathBuf,

    pub last_response: Option<Value>,
    pub last_error: Option<String>,
    pub soft_skipped: bool,
    pub aliases: HashMap<String, String>,
    pub engine: Option<Arc<IIIClient>>,
    pub engine_observers: HashMap<String, EngineObserver>,
    pub bridges: HashMap<String, BridgeStack>,
    pub reloadable: Option<ReloadableInstance>,
}

impl std::fmt::Debug for SessionWorld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionWorld")
            .field("last_error", &self.last_error)
            .finish()
    }
}

impl SessionWorld {
    pub fn new() -> Self {
        let namespace = format!("bdd-{}", uuid::Uuid::new_v4().simple());
        let (guard, names) = (tempfile::tempdir().expect("a folder"), Names::default());
        let clock = Clock(guard.path().join("clock"));
        clock.set(1_000_000);
        Self {
            fs_dir: guard.path().join("named"),
            store: Store(namespace.clone(), names.clone()),
            recorder: Heard {
                namespace: namespace.clone(),
                names: names.clone(),
                observers: HashMap::new(),
                told: Arc::default(),
            },
            namespace,
            program: None,
            names,
            guard,
            clock,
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
    /// Each scenario has a new world. Its worker is there before someone observes it.
    pub fn reset_pure(&mut self) {
        self.reopen_fs();
    }

    pub async fn retire_engine_observers(&mut self) {
        let own = self.recorder.observers.drain().map(|o| o.1);
        for handle in self.engine_observers.drain().map(|o| o.1.handle).chain(own) {
            let _ = handle.dispose().await;
        }
        for (_, stack) in self.bridges.drain() {
            stack.relay.detach().await;
        }
    }
    pub fn skip_without_engine(&mut self) -> bool {
        self.soft_skipped |= self.engine.is_none();
        self.engine.is_none()
    }

    fn data_dir(&self) -> PathBuf {
        self.guard.path().join("sessions")
    }
    /// Learns the ids in the order in which the files have them, and shows the files under their names.
    fn look(&self) {
        let _ = std::fs::remove_dir_all(&self.fs_dir);
        for part in ["", "attachments"] {
            std::fs::create_dir_all(self.fs_dir.join(part)).unwrap();
            for file in std::fs::read_dir(self.data_dir().join(part))
                .into_iter()
                .flatten()
                .flatten()
            {
                if file.path().extension().is_some_and(|e| e == "jsonl") {
                    self.names
                        .learn(&std::fs::read_to_string(file.path()).unwrap_or_default());
                }
                if part.is_empty() == file.path().is_file() {
                    let name = self.names.back(&file.file_name().to_string_lossy());
                    std::os::unix::fs::symlink(file.path(), self.fs_dir.join(part).join(name))
                        .unwrap();
                }
            }
        }
    }

    async fn start(&mut self, cfg: &WorkerConfig) {
        self.program = None;
        self.program =
            Some(Program::start(&self.namespace, &self.data_dir(), cfg, Some(&self.clock.0)).await);
    }
    pub fn reopen_fs(&mut self) {
        self.reopen_fs_with(WorkerConfig::default());
    }
    pub fn reopen_fs_with(&mut self, cfg: WorkerConfig) {
        block_in_place(|| Handle::current().block_on(self.start(&cfg)));
    }

    pub fn substitute(&self, text: &str) -> String {
        self.aliases.iter().fold(text.to_string(), |t, (k, v)| {
            t.replace(&format!("${{{k}}}"), v)
        })
    }

    pub async fn call_pure(&mut self, function: &str, payload: Value) {
        let result = call(&self.namespace, function, self.names.write(&payload)).await;
        if let Ok(v) = &result {
            self.names.learn(&v["session_id"].to_string()); // before those that the files have besides
        }
        self.look();
        // The library is asked with its types, and these words are of the test that makes them.
        let result = result.map_err(|e| e.replace("(invalid_input)", "invalid request"));
        let result = result
            .map(|v| self.names.read(&v))
            .map_err(|e| self.names.back(&e));
        self.record_outcome(result);
    }
    pub async fn call_via_bridge(&mut self, instance: &str, function: &str, payload: Value) {
        let deps = self
            .bridges
            .get(instance)
            .expect("a bridged instance")
            .deps
            .clone();
        let result = dispatch(&deps, function, payload).await;
        self.record_outcome(result);
    }
    fn record_outcome(&mut self, result: Result<Value, String>) {
        (self.last_response, self.last_error) = match result {
            Ok(v) => (Some(v), None),
            Err(e) => (None, Some(e)),
        };
    }
}

/// What the scenarios call through a bridge, which stays the one in Rust.
async fn dispatch(
    deps: &session_manager::functions::Deps,
    function: &str,
    payload: Value,
) -> Result<Value, String> {
    use session_manager::functions::*;
    macro_rules! on {
        ($($id:literal $handle:path),* $(,)?) => {
            match function {
                $($id => {
                    let request = serde_json::from_value(payload).map_err(|e| format!("invalid request: {e}"))?;
                    $handle(deps, request).await.map(|v| json!(v)).map_err(|e| e.to_string())
                })*
                other => Err(format!("unknown function {other}")),
            }
        };
    }
    on! {
        "session::create" create::handle_create,
        "session::get" get::handle_get,
        "session::append" append::handle_append,
        "session::set-status" set_status::handle_set_status,
        "session::messages" messages::handle_messages,
        "session::delete" delete::handle_delete,
        "session::upload-start" upload_start::handle_upload_start,
        "session::upload-chunk" upload_chunk::handle_upload_chunk,
        "session::upload-status" upload_status::handle_upload_status,
        "session::upload-finish" upload_finish::handle_upload_finish,
        "session::put-attachment" put_attachment::handle_put_attachment,
        "session::get-attachment" get_attachment::handle_get_attachment,
        "session::list-attachments" list_attachments::handle_list_attachments,
    }
}
