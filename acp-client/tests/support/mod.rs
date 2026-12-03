#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use acp_client::host::{FunctionDef, Handler, Host, Registration};
use serde_json::{Value, json};

/// Polls `check` every 10 ms for 5 s, then panics with `what`. Copied from
/// `mcp-client/tests/support/mod.rs`.
pub async fn eventually<F, Fut>(what: &str, check: F)
where
    F: Fn() -> Fut,
    Fut: Future<Output = bool>,
{
    let deadline = Instant::now() + Duration::from_secs(5);
    while !check().await {
        assert!(Instant::now() < deadline, "timed out waiting: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RegOp {
    Register(String),
    Unregister(String),
}

#[derive(Default)]
struct State {
    defs: HashMap<String, FunctionDef>,
    handlers: HashMap<String, Handler>,
    ops: Vec<RegOp>,
    /// `state::*`, keyed by (scope, key).
    store: BTreeMap<(String, String), Value>,
    answers: HashMap<String, Value>,
    calls: Vec<(String, Value)>,
}

/// An in-memory `Host`, copied without the secrets from
/// `mcp-client/tests/support/mod.rs`. Like the SDK, it panics when a live id
/// is registered again.
pub struct FakeHost {
    state: Arc<Mutex<State>>,
}

struct FakeRegistration {
    id: String,
    state: Arc<Mutex<State>>,
}

impl Registration for FakeRegistration {
    fn unregister(&self) {
        let mut s = self.state.lock().unwrap();
        s.ops.push(RegOp::Unregister(self.id.clone()));
        s.handlers.remove(&self.id);
        s.defs.remove(&self.id);
    }
}

impl FakeHost {
    pub fn new() -> Arc<FakeHost> {
        Arc::new(FakeHost {
            state: Arc::default(),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn registered_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.state().handlers.keys().cloned().collect();
        ids.sort();
        ids
    }

    pub fn def(&self, id: &str) -> Option<FunctionDef> {
        self.state().defs.get(id).cloned()
    }

    pub fn ops(&self) -> Vec<RegOp> {
        self.state().ops.clone()
    }

    /// Runs the registered handler of `id`. Not named `call`: an inherent
    /// `call` would shadow `Host::call` on a `FakeHost`.
    pub async fn invoke(&self, id: &str, payload: Value) -> Result<Value, String> {
        let handler = self.state().handlers.get(id).cloned();
        match handler {
            Some(handler) => handler(payload).await,
            None => Err(format!("function not found: {id}")),
        }
    }

    /// What `Host::call` of `function_id` answers from now on.
    pub fn answer(&self, function_id: &str, value: Value) {
        self.state().answers.insert(function_id.into(), value);
    }

    /// Every `Host::call` so far, in order.
    pub fn calls(&self) -> Vec<(String, Value)> {
        self.state().calls.clone()
    }

    pub fn state_value(&self, scope: &str, key: &str) -> Option<Value> {
        self.state().store.get(&(scope.into(), key.into())).cloned()
    }

    pub fn set_state_value(&self, scope: &str, key: &str, value: Value) {
        self.state().store.insert((scope.into(), key.into()), value);
    }
}

#[async_trait::async_trait]
impl Host for FakeHost {
    fn register(&self, def: &FunctionDef, handler: Handler) -> Box<dyn Registration> {
        let mut s = self.state();
        if s.handlers.contains_key(&def.id) {
            // Unlock first so the panic does not poison the state.
            drop(s);
            panic!("already registered: {}", def.id);
        }
        s.ops.push(RegOp::Register(def.id.clone()));
        s.handlers.insert(def.id.clone(), handler);
        s.defs.insert(def.id.clone(), def.clone());
        Box::new(FakeRegistration {
            id: def.id.clone(),
            state: self.state.clone(),
        })
    }

    async fn call(
        &self,
        function_id: &str,
        payload: Value,
        _timeout_ms: u64,
    ) -> Result<Value, String> {
        let mut s = self.state();
        s.calls.push((function_id.into(), payload.clone()));
        let scope = payload["scope"].as_str().unwrap_or_default().to_string();
        let key = payload["key"].as_str().unwrap_or_default().to_string();
        let at = (scope.clone(), key);
        Ok(match function_id {
            "state::get" => s.store.get(&at).cloned().unwrap_or(Value::Null),
            "state::set" => {
                let new_value = payload["value"].clone();
                let old_value = s.store.insert(at, new_value.clone());
                json!({"old_value": old_value, "new_value": new_value})
            }
            "state::delete" => s.store.remove(&at).unwrap_or(Value::Null),
            "state::list" => s
                .store
                .iter()
                .filter(|((row_scope, _), _)| *row_scope == scope)
                .map(|(_, value)| value.clone())
                .collect(),
            other => s.answers.get(other).cloned().unwrap_or_else(|| json!({})),
        })
    }
}

/// The one module that names the fake ACP agent.
#[cfg(feature = "test-fixtures")]
pub mod fake_agent {
    use std::path::PathBuf;

    use serde_json::{Value, json};

    pub const BIN: &str = env!("CARGO_BIN_EXE_fake-acp-agent");

    /// A folder with the agent's script and the log of every frame it received.
    pub struct Scripted {
        pub dir: tempfile::TempDir,
    }

    impl Scripted {
        pub fn new(script: Value) -> Scripted {
            let scripted = Scripted {
                dir: tempfile::tempdir().unwrap(),
            };
            scripted.rewrite(script);
            scripted
        }

        /// Read by the next process the agent starts, never by a running one.
        pub fn rewrite(&self, script: Value) {
            std::fs::write(self.script_path(), script.to_string()).unwrap();
        }

        pub fn script_path(&self) -> PathBuf {
            self.dir.path().join("script.json")
        }

        pub fn log_path(&self) -> PathBuf {
            self.dir.path().join("log.jsonl")
        }

        /// An `agents` configuration entry that runs this script.
        pub fn entry(&self) -> Value {
            json!({
                "name": "Fake",
                "command": BIN,
                "args": [],
                "env": {
                    "FAKE_ACP_SCRIPT": self.script_path().to_str().unwrap(),
                    "FAKE_ACP_LOG": self.log_path().to_str().unwrap(),
                },
            })
        }

        /// Every frame the agent received so far, in order, across its processes.
        pub fn log(&self) -> Vec<Value> {
            let text = std::fs::read_to_string(self.log_path()).unwrap_or_default();
            // A line still being written has no newline yet; the next poll reads it whole.
            let done = &text[..text.rfind('\n').map_or(0, |end| end + 1)];
            done.lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
        }
    }
}
