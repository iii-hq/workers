#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use acp_client::host::{FunctionDef, Handler, Host, Registration};
use acp_client::runtime::RunTimings;
use serde_json::{Value, json};

#[cfg(all(feature = "test-fixtures", unix))]
pub mod pi_rpc;
pub mod replays;

/// How long a test waits for something: 5 s, or what `ACP_TEST_PATIENCE_S`
/// says, as a real agent takes longer than the made-up one.
fn patience() -> Duration {
    let seconds = std::env::var("ACP_TEST_PATIENCE_S").ok();
    let seconds = seconds.and_then(|seconds| seconds.parse().ok());
    Duration::from_secs(seconds.unwrap_or(5))
}

/// Polls `check` every 10 ms for as long as the test waits, then panics with
/// `what`. Copied from `mcp-client/tests/support/mod.rs`.
pub async fn eventually<F, Fut>(what: &str, check: F)
where
    F: Fn() -> Fut,
    Fut: Future<Output = bool>,
{
    let deadline = Instant::now() + patience();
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
    answer_fns: HashMap<String, AnswerFn>,
    calls: Vec<(String, Value)>,
    /// Each call's `timeout_ms`, beside `calls`.
    timeouts: Vec<(String, u64)>,
    /// The scopes `state::claim-namespace` reserved, with their accessors.
    claimed: Vec<String>,
    /// A claim came in; its accessors exist once it is stored.
    claiming: bool,
    /// `state::*` calls made to fail or wait, in order of matching.
    faults: Vec<StateFault>,
    /// The durable writes still stored on disk before one is not.
    flushes_left: Option<u32>,
    /// What that write answers; none: the state worker's flush error.
    flush_answer: Option<&'static str>,
    /// A state worker from before a durable write was acknowledged.
    no_durable_ack: bool,
}

/// A fault on `function` (`state::get`, …) in `scope`, for `key` or any.
struct StateFault {
    function: String,
    scope: String,
    key: Option<String>,
    /// The matching calls it lets through first.
    skip: u32,
    /// How many calls it still affects.
    times: u32,
    /// Waits this long first; then fails when `fail`.
    delay: Duration,
    fail: bool,
}

type AnswerFn = Arc<dyn Fn(&Value) -> Result<Value, String> + Send + Sync>;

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
        let host = Arc::new(FakeHost {
            state: Arc::default(),
        });
        // The renderer answers null when nothing came before the message.
        host.answer("harness::handoff::render", Value::Null);
        host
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

    /// What `Host::call` of `function_id` answers from now on, computed from
    /// the payload; it wins over `answer`. `Err(HANG)` waits out the call's
    /// timeout first, as a hung engine does; `Err(SLOW)` answers `{}` after
    /// 50 ms, as a slow one does.
    pub fn answer_with(
        &self,
        function_id: &str,
        f: impl Fn(&Value) -> Result<Value, String> + Send + Sync + 'static,
    ) {
        self.state()
            .answer_fns
            .insert(function_id.into(), Arc::new(f));
    }

    /// The session's entries as `{id, message|custom}`, replayed from the
    /// `session::append` and `session::update-message` calls so far.
    pub fn transcript(&self, session_id: &str) -> Vec<Value> {
        let mut entries: Vec<Value> = Vec::new();
        for (function_id, payload) in self.calls() {
            if payload["session_id"] != session_id {
                continue;
            }
            let id = &payload["entry_id"];
            match function_id.as_str() {
                // Idempotent on `entry_id`, so a retried append lands once.
                "session::append" if !entries.iter().any(|e| e["id"] == *id) => {
                    let mut entry = json!({"id": id});
                    for kind in ["message", "custom"] {
                        if let Some(value) = payload.get(kind) {
                            entry[kind] = value.clone();
                        }
                    }
                    entries.push(entry);
                }
                "session::update-message" => {
                    let Some(message) = entries
                        .iter_mut()
                        .find(|e| e["id"] == *id)
                        .and_then(|e| e.get_mut("message"))
                    else {
                        continue;
                    };
                    message["content"] = payload["content"].clone();
                    if let Some(reason) = payload.get("stop_reason") {
                        message["stop_reason"] = reason.clone();
                        message.as_object_mut().unwrap().remove("streaming");
                    }
                }
                _ => {}
            }
        }
        entries
    }

    /// The `harness::turn::report` payloads for `session_id`, in order.
    pub fn reports(&self, session_id: &str) -> Vec<Value> {
        self.calls()
            .into_iter()
            .filter(|(id, p)| id == "harness::turn::report" && p["session_id"] == session_id)
            .map(|(_, payload)| payload)
            .collect()
    }

    /// Every `Host::call` so far, in order.
    pub fn calls(&self) -> Vec<(String, Value)> {
        self.state().calls.clone()
    }

    pub fn timeouts(&self) -> Vec<(String, u64)> {
        self.state().timeouts.clone()
    }

    pub fn state_value(&self, scope: &str, key: &str) -> Option<Value> {
        self.state().store.get(&(scope.into(), key.into())).cloned()
    }

    pub fn set_state_value(&self, scope: &str, key: &str, value: Value) {
        self.state().store.insert((scope.into(), key.into()), value);
    }

    /// The next `times` calls of `function` (`state::get`, `state::set`,
    /// `state::list`) on `scope`, and `key` when given, fail.
    pub fn fail_state(&self, function: &str, scope: &str, key: Option<&str>, times: u32) {
        self.state().faults.push(StateFault {
            function: function.into(),
            scope: scope.into(),
            key: key.map(str::to_string),
            skip: 0,
            times,
            delay: Duration::ZERO,
            fail: true,
        });
    }

    /// As `fail_state` for any key, after the next `skip` such calls.
    pub fn fail_state_after(&self, function: &str, scope: &str, skip: u32, times: u32) {
        self.fail_state(function, scope, None, times);
        self.state().faults.last_mut().unwrap().skip = skip;
    }

    /// What a restart of the state worker with a volatile store does.
    pub fn forget_claims(&self) {
        let mut s = self.state();
        s.claimed.clear();
        s.claiming = false;
    }

    /// From now on the state worker swaps and does not say it stored it, as
    /// one from before durable writes does.
    pub fn old_state_worker(&self) {
        self.state().no_durable_ack = true;
    }

    /// The durable write after the next `stored` ones is swapped and then
    /// refused, as the state worker does when its disk fails.
    pub fn fail_flush_after(&self, stored: u32) {
        self.state().flushes_left = Some(stored);
        self.state().flush_answer = None;
    }

    /// The durable write after the next `stored` ones is stored, and its
    /// answer never comes: the call times out.
    pub fn lose_answer_after(&self, stored: u32) {
        self.state().flushes_left = Some(stored);
        self.state().flush_answer = Some("invocation timed out");
    }

    /// Every injected failure and delay ends.
    pub fn clear_faults(&self) {
        self.state().faults.clear();
    }

    /// The next `times` calls of `function` on `scope` wait `delay` first.
    pub fn delay_state(&self, function: &str, scope: &str, delay: Duration, times: u32) {
        self.state().faults.push(StateFault {
            function: function.into(),
            scope: scope.into(),
            key: None,
            skip: 0,
            times,
            delay,
            fail: false,
        });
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
        timeout_ms: u64,
    ) -> Result<Value, String> {
        let f = {
            let mut s = self.state();
            s.calls.push((function_id.into(), payload.clone()));
            s.timeouts.push((function_id.into(), timeout_ms));
            s.answer_fns.get(function_id).cloned()
        };
        if let Some(f) = f {
            let answer = f(&payload);
            if answer.as_ref().is_err_and(|e| e == HANG) {
                tokio::time::sleep(Duration::from_millis(timeout_ms)).await;
            }
            if answer.as_ref().is_err_and(|e| e == SLOW) {
                tokio::time::sleep(Duration::from_millis(50)).await;
                return Ok(json!({}));
            }
            return answer;
        }
        if function_id == "state::claim-namespace"
            && std::mem::replace(&mut self.state().claiming, true)
        {
            // As the state worker: owned already, also while the first claim
            // is still being stored.
            return Ok(json!({"claimed": false}));
        }
        let fault = {
            let mut s = self.state();
            let scope = payload["scope"].as_str().unwrap_or_default();
            let key = payload["key"].as_str().unwrap_or_default();
            s.faults
                .iter_mut()
                .find(|f| {
                    f.times > 0
                        && f.function == function_id
                        && f.scope == scope
                        && f.key.as_deref().is_none_or(|k| k == key)
                })
                .and_then(|f| {
                    if f.skip > 0 {
                        f.skip -= 1;
                        return None;
                    }
                    f.times -= 1;
                    Some((f.delay, f.fail))
                })
        };
        if let Some((delay, fail)) = fault {
            tokio::time::sleep(delay).await;
            if fail {
                return Err(format!("{function_id} failed (injected)"));
            }
        }
        let mut s = self.state();
        let scope = payload["scope"].as_str().unwrap_or_default().to_string();
        let key = payload["key"].as_str().unwrap_or_default().to_string();
        // As the state worker: a claimed scope leaves the public functions,
        // and the accessors exist once there is a claim.
        if function_id.starts_with("acp-client::state::") && s.claimed.is_empty() {
            return Err(format!("function_not_found: {function_id}"));
        }
        if function_id.starts_with("state::") && s.claimed.contains(&scope) {
            return Err(format!("RESERVED_SCOPE: {scope}"));
        }
        let at = (scope.clone(), key);
        Ok(match function_id {
            "state::claim-namespace" => {
                assert_eq!(payload["functions_prefix"], "acp-client");
                s.claimed = serde_json::from_value(payload["scopes"].clone()).unwrap();
                json!({"claimed": true})
            }
            "acp-client::state::get" => s.store.get(&at).cloned().unwrap_or(Value::Null),
            "acp-client::state::compare-and-set" => {
                let current = s.store.get(&at).cloned();
                // A null `expected` is none: only when the key is absent.
                let swapped = current.as_ref() == payload.get("expected").filter(|v| !v.is_null());
                if swapped {
                    if payload["value"].is_null() {
                        s.store.remove(&at);
                    } else {
                        s.store.insert(at, payload["value"].clone());
                    }
                }
                if payload["durable"] == true {
                    match s.flushes_left {
                        Some(0) => {
                            s.flushes_left = None;
                            let flush = "FLUSH_ERROR: private state could not be persisted";
                            return Err(s.flush_answer.unwrap_or(flush).into());
                        }
                        Some(left) => s.flushes_left = Some(left - 1),
                        None => {}
                    }
                }
                let mut answer = match swapped {
                    true => json!({"swapped": true}),
                    false => json!({"swapped": false, "current": current}),
                };
                if !s.no_durable_ack {
                    answer["durable"] = json!(payload["durable"] == true);
                }
                answer
            }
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

/// Answers `harness::ask::open` as the harness does: the card, awaiting
/// its answer.
pub fn ask_open_echo(host: &FakeHost) {
    host.answer_with("harness::ask::open", |payload| {
        let request = &payload["request"];
        Ok(json!({
            "status": "awaiting_answer",
            "question_id": payload["question_id"],
            "session_id": payload["session_id"],
            "turn_id": payload["turn_id"],
            "questions": request["questions"],
            "about": request["about"],
        }))
    });
}

/// The adapter's form for one question, as G3a's tests have it.
pub fn db_form() -> Value {
    let other = "Type your own answer, or add a note to the option you chose above (optional).";
    json!({"mode": "form", "message": "Which database?",
      "requestedSchema": {"type": "object", "properties": {
        "question_0": {"type": "string", "title": "DB", "oneOf": [
          {"const": "Postgres", "title": "Postgres", "description": "relational"},
          {"const": "Redis", "title": "Redis"}]},
        "question_0_custom": {"type": "string", "title": "Other", "description": other}}}})
}

/// `elicitation/create` with `db_form()` as request `id`, in `session` when given.
pub fn raw_question(id: &str, session: Option<&str>) -> Value {
    let mut params = db_form();
    if let Some(session) = session {
        params["sessionId"] = json!(session);
    }
    json!({"jsonrpc": "2.0", "id": id, "method": "elicitation/create", "params": params})
}

/// The `answer_with` error of a call that hangs until its timeout.
pub const HANG: &str = "hang";

/// The `answer_with` error of a call that answers `{}` 50 ms late.
pub const SLOW: &str = "slow";

/// Turn timings short enough for a test.
pub fn fast_run() -> RunTimings {
    RunTimings {
        rpc: Duration::from_secs(3),
        resume: Duration::from_secs(3),
        model_listed: Duration::from_millis(500),
        cancel_grace: Duration::from_millis(500),
        cancel_hold: Duration::from_millis(200),
        stop_grace: Duration::from_millis(300),
        stream_batch: Duration::from_millis(100),
        progress_every: Duration::from_millis(200),
        report_backoff: vec![Duration::from_millis(50)],
        idle: Some(Duration::from_secs(30)),
        turn_idle: Some(Duration::from_secs(10)),
        quiet: Duration::from_millis(300),
        shutdown: Duration::from_secs(8),
        render_timeout: Duration::from_millis(300),
    }
}

/// Answers `session::ensure` as session-manager does: the first call for
/// an id creates it with the payload's metadata, a later one returns what
/// is stored.
pub fn sessions_echo(host: &FakeHost) {
    let stored: Mutex<HashMap<String, Value>> = Mutex::default();
    host.answer_with("session::ensure", move |payload| {
        let id = payload["session_id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let mut stored = stored.lock().unwrap();
        let created = !stored.contains_key(&id);
        let meta = stored
            .entry(id.clone())
            .or_insert_with(|| json!({"session_id": id, "metadata": payload["metadata"]}));
        Ok(json!({"session_id": id, "meta": meta, "created": created}))
    });
}

/// Answers `session::get-message` from the transcript the writes built so far.
pub fn messages_echo(host: &Arc<FakeHost>) {
    let host_ref = Arc::downgrade(host);
    host.answer_with("session::get-message", move |payload| {
        let host = host_ref.upgrade().ok_or("the host is gone")?;
        let session = payload["session_id"].as_str().unwrap_or_default();
        let mut entries = host.transcript(session).into_iter();
        let entry = entries.find(|e| e["id"] == payload["entry_id"]);
        Ok(entry.map_or(Value::Null, |e| json!({"entry": {"message": e["message"]}})))
    });
}

/// The `entry_extra` that makes the `fake` entry want ACP v2, as the Codex
/// built-in does; only a test build reads its `protocol` key.
pub fn wants_v2() -> Value {
    json!({"protocol": 2})
}

/// The fake agent configured as `fake` on a fake host, its first probe ended.
#[cfg(feature = "test-fixtures")]
pub struct Started {
    pub host: Arc<FakeHost>,
    pub manager: Arc<acp_client::manager::Manager>,
    pub agent: fake_agent::Scripted,
    /// The conversation's working folder.
    pub folder: tempfile::TempDir,
    /// The configuration entry boot applied.
    pub config: Value,
    /// The cache folder the files of a message are written under for the
    /// agent, unless the options named one.
    pub uploads: tempfile::TempDir,
    /// The agent's log length when the probe ended.
    mark: usize,
}

/// Applies `{"agents": {"fake": agent.entry() ∪ entry_extra}, "auto_allow": false}` and waits for
/// the first probe to end, whatever state it leaves. The `env` of
/// `entry_extra` adds to the agent's own instead of replacing it.
#[cfg(feature = "test-fixtures")]
pub async fn boot(script: Value, entry_extra: Value, run: RunTimings) -> Started {
    boot_with(script, entry_extra, json!({}), run, None).await
}

/// `boot`, with `top` merged into the configuration entry and the worker
/// told it connected to `engine_url`.
#[cfg(feature = "test-fixtures")]
pub async fn boot_with(
    script: Value,
    entry_extra: Value,
    top: Value,
    run: RunTimings,
    engine_url: Option<&str>,
) -> Started {
    boot_with_options(script, entry_extra, top, options(run, engine_url)).await
}

/// Short probe timings, `run`, the worker told it connected to
/// `engine_url`, and the agent PATH sources of `ManagerOptions::default()`.
#[cfg(feature = "test-fixtures")]
pub fn options(run: RunTimings, engine_url: Option<&str>) -> acp_client::manager::ManagerOptions {
    use acp_client::manager::ManagerOptions;
    use acp_client::probe::ProbeTimings;
    let probe = ProbeTimings {
        initialize: Duration::from_secs(2),
        session_new: Duration::from_secs(2),
        usage_wait: Duration::from_millis(200),
        close: Duration::from_secs(1),
        stop_grace: Duration::from_millis(300),
        auth_status: Duration::from_secs(1),
        list: Duration::from_secs(2),
        history: Duration::from_secs(2),
        // As in production, so a write's own timeout shows; a test of the budget shortens it.
        history_write: Duration::from_secs(60),
    };
    ManagerOptions {
        probe,
        run,
        engine_url: engine_url.map(str::to_string),
        ..ManagerOptions::default()
    }
}

/// `boot_with`, on a manager built with `options`.
#[cfg(feature = "test-fixtures")]
pub async fn boot_with_options(
    script: Value,
    entry_extra: Value,
    top: Value,
    options: acp_client::manager::ManagerOptions,
) -> Started {
    use acp_client::config::RawConfig;
    use acp_client::manager::Manager;

    let host = FakeHost::new();
    let uploads = tempfile::tempdir().unwrap();
    let mut options = options;
    // A test never writes to the cache folder of the person running it.
    options
        .uploads_cache
        .get_or_insert_with(|| uploads.path().to_path_buf());
    // A deletion must never clean up profiles from the working directory.
    options
        .gateway_profiles
        .get_or_insert_with(|| uploads.path().join("gateway-profiles"));
    let manager = Manager::new(host.clone(), options);
    let agent = fake_agent::Scripted::new(script);
    let mut entry = agent.entry();
    let mut entry_extra = entry_extra;
    if let Some(env) = entry_extra.as_object_mut().and_then(|o| o.remove("env")) {
        merge(&mut entry["env"], env);
    }
    merge(&mut entry, entry_extra);
    // The chat's permission mode decides by default; tests boot with the
    // cards on, and the tests of the switch set it in `top`.
    let mut config = json!({"agents": {"fake": entry}, "auto_allow": false});
    merge(&mut config, top);
    let raw = RawConfig::from_value(&config);
    manager.apply_config(raw).await;
    eventually("the first probe ended", || async {
        manager.cache("fake").await.is_some()
    })
    .await;
    let mark = agent.log().len();
    Started {
        host,
        manager,
        agent,
        folder: tempfile::tempdir().unwrap(),
        config,
        uploads,
        mark,
    }
}

/// An executable `sh` script named `shell` in `dir` that runs `body`: a
/// login shell for the agent PATH tests, so none runs the person's own.
#[cfg(unix)]
pub fn fake_shell(dir: &std::path::Path, body: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let file = dir.join("shell");
    std::fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    file
}

/// Sets each key of `extra` on `target`; a null value is kept as null.
fn merge(target: &mut Value, extra: Value) {
    for (key, value) in extra.as_object().cloned().unwrap_or_default() {
        target[key] = value;
    }
}

#[cfg(feature = "test-fixtures")]
impl Started {
    /// The frames the agent received since the probe ended.
    pub fn log(&self) -> Vec<Value> {
        self.agent.log().split_off(self.mark)
    }

    /// The methods of `log()`, in order.
    pub fn methods(&self) -> Vec<String> {
        self.log()
            .iter()
            .filter_map(|f| f["method"].as_str().map(str::to_string))
            .collect()
    }

    /// Calls `acp-fake::harness::turn` with the message "hi" in `folder`;
    /// each key of `extra` replaces the default one.
    pub async fn turn(&self, session: &str, turn: &str, extra: Value) -> Result<Value, String> {
        self.turn_for("fake", session, turn, extra).await
    }

    /// Calls `acp-<agent>::harness::turn` with the message "hi" in `folder`;
    /// each key of `extra` replaces the default one.
    pub async fn turn_for(
        &self,
        agent: &str,
        session: &str,
        turn: &str,
        extra: Value,
    ) -> Result<Value, String> {
        let mut payload = json!({
            "session_id": session,
            "turn_id": turn,
            "harness": format!("acp-{agent}"),
            "message": {"role": "user", "content": [{"type": "text", "text": "hi"}], "timestamp": 0},
            "user_entry_id": format!("e_{turn}_user"),
            "cwd": self.folder.path(),
        });
        merge(&mut payload, extra);
        self.host
            .invoke(&format!("acp-{agent}::harness::turn"), payload)
            .await
    }

    /// Waits for the `completed` report of `turn`.
    pub async fn completed(&self, session: &str, turn: &str) -> Value {
        let find = || {
            self.host
                .reports(session)
                .into_iter()
                .find(|r| r["turn_id"] == turn && r["kind"] == "completed")
        };
        eventually(&format!("turn {turn} reported completed"), || async {
            find().is_some()
        })
        .await;
        find().unwrap()
    }

    /// Applies the boot entry again with `key`, an agent with the same script
    /// and launch as `fake`, and waits for its first probe.
    pub async fn add_agent(&self, key: &str) {
        let mut config = self.config.clone();
        config["agents"][key] = config["agents"]["fake"].clone();
        let raw = acp_client::config::RawConfig::from_value(&config);
        self.manager.apply_config(raw).await;
        eventually(&format!("the first probe of {key} ended"), || async {
            self.manager.cache(key).await.is_some()
        })
        .await;
    }
}

/// The one module that names the fake ACP agent.
#[cfg(feature = "test-fixtures")]
pub mod fake_agent {
    use std::path::PathBuf;

    use serde_json::{Value, json};

    pub const BIN: &str = env!("CARGO_BIN_EXE_fake-acp-agent");

    /// The fake agent under the name of another program, which is what an
    /// agent's habits go by: what its entry adds, and the folder that holds
    /// the program.
    #[cfg(unix)]
    pub fn as_program(name: &str) -> (tempfile::TempDir, Value) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(name);
        std::os::unix::fs::symlink(BIN, &file).unwrap();
        let entry = json!({"command": file});
        (dir, entry)
    }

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

        pub fn env_path(&self) -> PathBuf {
            self.dir.path().join("env.jsonl")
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
                    "FAKE_ACP_ENV": self.env_path().to_str().unwrap(),
                },
            })
        }

        /// An executable `#!/bin/sh` script `dir/name` that runs this agent
        /// with its paths exported: a stand-in for an installed agent CLI.
        #[cfg(unix)]
        pub fn wrapper(&self, dir: &std::path::Path, name: &str) -> PathBuf {
            use std::os::unix::fs::PermissionsExt;
            let file = dir.join(name);
            let export = |var: &str, path: PathBuf| {
                format!("export {var}={}\n", super::sh_quoted(path.display()))
            };
            let body = [
                export("FAKE_ACP_SCRIPT", self.script_path()),
                export("FAKE_ACP_LOG", self.log_path()),
                export("FAKE_ACP_ENV", self.env_path()),
                format!("exec {} \"$@\"\n", super::sh_quoted(BIN)),
            ];
            std::fs::write(&file, format!("#!/bin/sh\n{}", body.concat())).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
            file
        }

        /// The environment of each process the agent started, in order.
        pub fn envs(&self) -> Vec<Value> {
            let text = std::fs::read_to_string(self.env_path()).unwrap_or_default();
            let done = &text[..text.rfind('\n').map_or(0, |end| end + 1)];
            done.lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
        }

        /// The working folder of each process the agent started, in order.
        pub fn cwds(&self) -> Vec<PathBuf> {
            let text =
                std::fs::read_to_string(self.dir.path().join("cwd.jsonl")).unwrap_or_default();
            let done = &text[..text.rfind('\n').map_or(0, |end| end + 1)];
            done.lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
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

/// True while a live process carries this agent's script path in its
/// environment; a reaped or zombie process has none.
#[cfg(all(target_os = "linux", feature = "test-fixtures"))]
pub fn agent_running(agent: &fake_agent::Scripted) -> bool {
    let needle = agent.script_path().to_str().unwrap().as_bytes().to_vec();
    std::fs::read_dir("/proc").unwrap().flatten().any(|dir| {
        std::fs::read(dir.path().join("environ"))
            .is_ok_and(|env| env.windows(needle.len()).any(|w| w == needle.as_slice()))
    })
}

/// `path` as one `sh` word, whatever it holds: a temp folder may have a quote.
pub fn sh_quoted(path: impl std::fmt::Display) -> String {
    format!("'{}'", path.to_string().replace('\'', r"'\''"))
}

/// The fake agent behind a script that starts it only once `gate` exists.
#[cfg(all(unix, feature = "test-fixtures"))]
pub fn gated(dir: &std::path::Path, gate: &std::path::Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let file = dir.join("gated");
    let body = format!(
        "#!/bin/sh\nwhile [ ! -e {} ]; do sleep 0.01; done\nexec {} \"$@\"\n",
        sh_quoted(gate.display()),
        sh_quoted(fake_agent::BIN)
    );
    std::fs::write(&file, body).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    file
}

/// A folder to put on an agent's PATH, holding an executable `iii` when
/// `with_iii`, so no test depends on the iii of the machine it runs on.
pub fn path_folder(with_iii: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    if with_iii {
        let name = if cfg!(windows) { "iii.exe" } else { "iii" };
        let iii = dir.path().join(name);
        std::fs::write(&iii, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&iii, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    dir
}
