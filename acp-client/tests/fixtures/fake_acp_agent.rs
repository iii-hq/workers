//! A scripted ACP agent over stdio for the acp-client tests: std and
//! serde_json only, one thread per `session/prompt`.
//!
//! At each start it reads the JSON script named by `FAKE_ACP_SCRIPT` (none:
//! `{}`), appends its whole environment, as one JSON object line, to
//! `FAKE_ACP_ENV`, and its working folder, as one JSON string line, to
//! `cwd.jsonl` in the same folder, and appends every frame it receives, as one
//! JSON line, to `FAKE_ACP_LOG`. Every key of the script is optional:
//!
//! - `stderr`: lines written to stderr at start.
//! - `exit_on_start`: exit with this code right after `stderr`.
//! - `answers`: `{"<method>": {"result": ..} | {"error": ..} | {"hang": true}
//!   | {"exit": <code>}}` replaces the default answer of that request; `hang`
//!   never answers, `exit` exits with that code without answering. A list of
//!   them serves one per request of that method in this process, and the last
//!   repeats.
//! - `ask_before`: `{"<method>": <permission>}`: before it answers that
//!   request, the agent sends `<permission>` as a prompt's `permission` is sent
//!   and waits for its answer, on a thread of its own. It does not apply to
//!   `session/prompt` unless `answers` scripts that method: an unscripted
//!   prompt uses `prompts[i].permission`.
//! - `before` / `after`: `{"<method>": [<update>]}` sent before / after the
//!   answer of that request (replay on `session/load`; `usage_update` after
//!   `session/new`). `session/prompt` has its own `updates` instead.
//! - `prompts`: `prompts[i]` serves the i-th `session/prompt` of this process,
//!   and the last entry repeats. The count starts at 0 in every process,
//!   because the script is read at each start: a test that stops and starts
//!   the agent scripts the next process with `Scripted::rewrite`. Each entry:
//!   `raw` frames sent as they are, first; `delay_ms` before each of its
//!   `updates`; then `permission`
//!   (`{toolCall, options}`), sent as request `perm-<n>` and waited for, or a
//!   list of them, sent one after another with `delay_ms` before each but the
//!   first; an entry with a `method` key (`{method, params}`) is sent with
//!   that method and its `params` instead, `sessionId` set to the prompt's
//!   session when `params` has none, still as `perm-<n>` and waited for; then
//!   `then`: `end` (the default: answers `error` if set, else
//!   `{"stopReason": stop_reason}`, default `end_turn`), `stall` (answers
//!   `{"stopReason":"cancelled"}` once `session/cancel` names its session,
//!   after sending `permission_after_cancel` as a request and waiting for
//!   its answer, when set) or
//!   `exit` (exits with `exit_code`, default 1, without answering). After
//!   the answer, `later`: updates sent with `later_delay_ms` before each,
//!   as an agent whose sub-agents work on after its turn.
//! - `ignore_cancel`: a stalled prompt never answers, and stdin EOF does not
//!   end the agent: it is stuck in its turn until a signal ends it.
//!
//! An `<update>` is the `update` object; it is sent as
//! `session/update {sessionId, update}`, on the session its `session` key
//! names (the key is not sent), else the request's. One with a `jsonrpc` key
//! is a whole frame, sent as it is.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

struct Agent {
    script: Value,
    log: Option<String>,
    sessions: AtomicUsize,
    prompts: AtomicUsize,
    permissions: AtomicUsize,
    /// The prompt threads waiting for the answer to their `perm-<n>`.
    permission_answers: Mutex<HashMap<String, Sender<()>>>,
    /// One per prompt thread: its session and the channel `session/cancel`
    /// signals. Signalled before the thread stalls too, so a cancel that
    /// arrives early is not lost.
    cancels: Mutex<Vec<(Value, Sender<()>)>>,
    /// How many requests of each method this process answered from a list of answers.
    calls: Mutex<HashMap<String, usize>>,
}

fn main() {
    let script = match std::env::var("FAKE_ACP_SCRIPT") {
        Ok(path) => {
            let text = std::fs::read_to_string(&path).expect("FAKE_ACP_SCRIPT is readable");
            serde_json::from_str(&text).expect("FAKE_ACP_SCRIPT is JSON")
        }
        Err(_) => json!({}),
    };
    if let Ok(path) = std::env::var("FAKE_ACP_ENV") {
        let env: serde_json::Map<String, Value> = std::env::vars()
            .map(|(k, v)| (k, Value::String(v)))
            .collect();
        append(&path, &Value::Object(env));
        // Beside the environment, not in it: that line is the environment alone.
        append(
            Path::new(&path)
                .with_file_name("cwd.jsonl")
                .to_str()
                .unwrap(),
            &json!(std::env::current_dir().expect("a working folder")),
        );
    }
    for line in script["stderr"].as_array().into_iter().flatten() {
        eprintln!("{}", line.as_str().unwrap_or_default());
    }
    if let Some(code) = script["exit_on_start"].as_i64() {
        std::process::exit(code as i32);
    }
    let agent = Arc::new(Agent {
        script,
        log: std::env::var("FAKE_ACP_LOG").ok(),
        sessions: AtomicUsize::new(0),
        prompts: AtomicUsize::new(0),
        permissions: AtomicUsize::new(0),
        permission_answers: Mutex::new(HashMap::new()),
        cancels: Mutex::new(Vec::new()),
        calls: Mutex::new(HashMap::new()),
    });
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(frame) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        agent.log(&frame);
        agent.receive(frame);
    }
    if agent.script["ignore_cancel"] == json!(true) {
        loop {
            std::thread::park();
        }
    }
}

impl Agent {
    fn log(&self, frame: &Value) {
        if let Some(path) = &self.log {
            append(path, frame);
        }
    }

    fn send(&self, frame: Value) {
        let mut out = std::io::stdout().lock();
        // The client is gone when this fails; there is nobody to tell.
        let _ = writeln!(out, "{frame}").and_then(|()| out.flush());
    }

    fn answer(&self, id: &Value, answer: &Value) {
        let mut frame = json!({"jsonrpc": "2.0", "id": id});
        match answer.get("error") {
            Some(error) => frame["error"] = error.clone(),
            None => frame["result"] = answer.get("result").cloned().unwrap_or(json!({})),
        }
        self.send(frame);
    }

    fn updates(&self, session: &Value, updates: &Value, delay: Duration) {
        for update in updates.as_array().into_iter().flatten() {
            std::thread::sleep(delay);
            if update.get("jsonrpc").is_some() {
                self.send(update.clone());
                continue;
            }
            let mut update = update.clone();
            let session = match update.as_object_mut().and_then(|u| u.remove("session")) {
                Some(other) => other,
                None => session.clone(),
            };
            self.send(json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {"sessionId": session, "update": update},
            }));
        }
    }

    fn receive(self: &Arc<Self>, frame: Value) {
        let method = frame["method"].as_str();
        let params = frame.get("params").cloned().unwrap_or(Value::Null);
        match (method, frame.get("id")) {
            (None, Some(id)) => {
                let waiting = id
                    .as_str()
                    .and_then(|id| self.permission_answers.lock().unwrap().remove(id));
                if let Some(waiting) = waiting {
                    let _ = waiting.send(());
                }
            }
            (Some("session/cancel"), None) => {
                let session = &params["sessionId"];
                // A closed channel is a prompt that already ended.
                self.cancels
                    .lock()
                    .unwrap()
                    .retain(|(s, cancel)| s != session || cancel.send(()).is_ok());
            }
            (Some("session/prompt"), Some(id))
                if self.script["answers"].get("session/prompt").is_none() =>
            {
                let (cancel, cancelled) = mpsc::channel();
                let session = params["sessionId"].clone();
                self.cancels.lock().unwrap().push((session, cancel));
                let (agent, id) = (self.clone(), id.clone());
                std::thread::spawn(move || agent.prompt(&id, &params, &cancelled));
            }
            (Some(method), Some(id)) if self.script["ask_before"].get(method).is_some() => {
                let (agent, id, method) = (self.clone(), id.clone(), method.to_string());
                // Its own thread: the answer `ask` waits for arrives on this one.
                std::thread::spawn(move || {
                    agent.ask(
                        &params["sessionId"],
                        &agent.script["ask_before"][method.as_str()],
                    );
                    agent.request(&id, &method, &params);
                });
            }
            (Some(method), Some(id)) => self.request(id, method, &params),
            // Other notifications are only logged.
            _ => {}
        }
    }

    fn request(&self, id: &Value, method: &str, params: &Value) {
        self.updates(
            &params["sessionId"],
            &self.script["before"][method],
            Duration::ZERO,
        );
        let scripted = match self.script["answers"].get(method) {
            Some(Value::Array(list)) => {
                let mut calls = self.calls.lock().unwrap();
                let n = calls.entry(method.to_string()).or_default();
                let entry = list.get(*n).or(list.last());
                *n += 1;
                entry
            }
            other => other,
        };
        let answer = match scripted {
            Some(scripted) if scripted["hang"] == json!(true) => return,
            Some(scripted) if scripted.get("exit").is_some() => {
                std::process::exit(scripted["exit"].as_i64().unwrap_or(1) as i32)
            }
            Some(scripted) => scripted.clone(),
            None => self.default_answer(method),
        };
        self.answer(id, &answer);
        let session = match &answer["result"]["sessionId"] {
            Value::Null => &params["sessionId"],
            new => new,
        };
        self.updates(session, &self.script["after"][method], Duration::ZERO);
    }

    fn default_answer(&self, method: &str) -> Value {
        let result = match method {
            "initialize" => json!({
                "protocolVersion": 1,
                "agentInfo": {"name": "fake-acp-agent", "title": "Fake Agent", "version": "0.0.1"},
                "agentCapabilities": {
                    "loadSession": true,
                    "promptCapabilities": {"image": true},
                    "sessionCapabilities": {"resume": {}, "close": {}, "list": {}},
                },
                "authMethods": [
                    {"id": "login", "name": "Log in", "description": "Run `fake login` in the terminal"},
                ],
            }),
            "session/new" => {
                let n = self.sessions.fetch_add(1, Ordering::SeqCst) + 1;
                json!({
                    "sessionId": format!("fake-{n}"),
                    "configOptions": [
                        select("model", "Model", "fake-smart", &[("fake-fast", "Fast"), ("fake-smart", "Smart")]),
                        select("thought_level", "Thinking", "medium", &[("low", "Low"), ("medium", "Medium"), ("high", "High")]),
                        select("mode", "Mode", "default", &[("default", "Default"), ("auto", "Auto")]),
                    ],
                })
            }
            "session/load"
            | "session/resume"
            | "session/close"
            | "session/set_config_option"
            | "session/set_model"
            | "session/set_mode" => json!({}),
            _ => {
                let message = format!("Method not found: {method}");
                return json!({"error": {"code": -32601, "message": message}});
            }
        };
        json!({"result": result})
    }

    fn prompt(&self, id: &Value, params: &Value, cancelled: &Receiver<()>) {
        let i = self.prompts.fetch_add(1, Ordering::SeqCst);
        let prompts = self.script["prompts"].as_array();
        let step = prompts
            .and_then(|all| all.get(i).or(all.last()))
            .cloned()
            .unwrap_or(json!({}));
        let session = &params["sessionId"];
        let delay = Duration::from_millis(step["delay_ms"].as_u64().unwrap_or(0));
        for frame in step["raw"].as_array().into_iter().flatten() {
            self.send(frame.clone());
        }
        self.updates(session, &step["updates"], delay);
        match step.get("permission") {
            Some(Value::Array(asks)) => {
                for (i, permission) in asks.iter().enumerate() {
                    if i > 0 {
                        std::thread::sleep(delay);
                    }
                    self.ask(session, permission);
                }
            }
            Some(permission) => self.ask(session, permission),
            None => {}
        }
        match step["then"].as_str().unwrap_or("end") {
            "stall" => {
                if self.script["ignore_cancel"] == json!(true) {
                    loop {
                        std::thread::park();
                    }
                }
                if cancelled.recv().is_ok() {
                    if let Some(permission) = step.get("permission_after_cancel") {
                        self.ask(session, permission);
                    }
                    self.answer(id, &json!({"result": {"stopReason": "cancelled"}}));
                }
            }
            "exit" => std::process::exit(step["exit_code"].as_i64().unwrap_or(1) as i32),
            _ => match step.get("error") {
                Some(error) => self.answer(id, &json!({"error": error})),
                None => {
                    let stop_reason = step["stop_reason"].as_str().unwrap_or("end_turn");
                    self.answer(id, &json!({"result": {"stopReason": stop_reason}}));
                }
            },
        }
        let later = Duration::from_millis(step["later_delay_ms"].as_u64().unwrap_or(0));
        self.updates(session, &step["later"], later);
    }

    /// Sends `permission` (or its `method` and `params`) as request
    /// `perm-<n>` and waits for its answer.
    fn ask(&self, session: &Value, permission: &Value) {
        let n = self.permissions.fetch_add(1, Ordering::SeqCst) + 1;
        let request_id = format!("perm-{n}");
        let (answered, answer) = mpsc::channel();
        // Registered before the request leaves, so a fast answer finds it.
        self.permission_answers
            .lock()
            .unwrap()
            .insert(request_id.clone(), answered);
        let (method, params) = match permission.get("method") {
            Some(method) => {
                let mut params = permission["params"].clone();
                if params.get("sessionId").is_none() {
                    params["sessionId"] = session.clone();
                }
                (method.clone(), params)
            }
            None => (
                json!("session/request_permission"),
                json!({"sessionId": session, "toolCall": permission["toolCall"], "options": permission["options"]}),
            ),
        };
        self.send(json!({"jsonrpc": "2.0", "id": request_id, "method": method, "params": params}));
        let _ = answer.recv();
    }
}

fn append(path: &str, line: &Value) {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap_or_else(|e| panic!("{path} is writable: {e}"));
    // One write per line: the test polls this file and must never see half a frame.
    file.write_all(format!("{line}\n").as_bytes())
        .unwrap_or_else(|e| panic!("{path} is writable: {e}"));
}

fn select(id: &str, name: &str, current: &str, options: &[(&str, &str)]) -> Value {
    let options: Vec<Value> = options
        .iter()
        .map(|(value, name)| json!({"value": value, "name": name}))
        .collect();
    json!({"id": id, "name": name, "category": id, "type": "select", "currentValue": current, "options": options})
}
