//! A scripted ACP agent over stdio for the acp-client tests: std and
//! serde_json only, one thread per `session/prompt`.
//!
//! At each start it reads the JSON script named by `FAKE_ACP_SCRIPT` (none:
//! `{}`), appends its whole environment, as one JSON object line, to
//! `FAKE_ACP_ENV`, and its working folder, as one JSON string line, to
//! `cwd.jsonl` in the same folder, and appends every frame it receives, as one
//! JSON line, to `FAKE_ACP_LOG`. Every key of the script is optional:
//!
//! - `log_args`: log the command line arguments at startup.
//! - `pi`: a map of pi RPC commands to replies (or lists, as for `answers`).
//!   Each reply has optional `data`, `error`, `before` and `after` events.
//! - `stderr`: lines written to stderr at start.
//! - `exit_on_start`: exit with this code right after `stderr`.
//! - `extension` (default true): it writes the file `$III_PI_ASKS.loaded`, as
//!   pi does through the extension it is started with.
//! - `prints`: `{"<arguments>": "<text>"}`: started with those arguments, joined
//!   by a space, it writes the text to stdout and exits; `null` never ends.
//! - `prints_given`: the same in place of `prints` where the environment has
//!   `OPENCODE_CONFIG_CONTENT` or Kilo's rules for the chat.
//! - `prints_gateway`: the same where that one has the gateway's models.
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
//! - `wait_for`: `{"<method>": <path>}`: that request is handled as usual,
//!   on a thread of its own, once a file exists at the path.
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
//!   session when `params` has none, still as `perm-<n>` and waited for (an
//!   entry's `id` key, a number say, is sent as the request id instead); then
//!   the updates `answered`; then `then`: `end` (the default: answers `error` if set, else
//!   `{"stopReason": stop_reason}`, default `end_turn`), `stall` (answers
//!   `{"stopReason":"cancelled"}` once `session/cancel` names its session,
//!   after sending `permission_after_cancel` as a request and waiting for
//!   its answer, when set) or
//!   `exit` (exits with `exit_code`, default 1, without answering);
//!   `exit_after_end` exits with that code right after an `end`, before
//!   any `later`. After the answer, `later`: updates sent with `later_delay_ms` before each,
//!   as an agent whose sub-agents work on after its turn.
//! - `ignore_cancel`: a stalled prompt never answers, and stdin EOF does not
//!   end the agent: it is stuck in its turn until a signal ends it.
//! - `prompt_image` (default true): the `promptCapabilities.image` the
//!   default `initialize` answer advertises.
//! - `additional_directories` (default false): the default `initialize`
//!   answer advertises `sessionCapabilities.additionalDirectories`.
//! - `system_prompt` (default false): the default `initialize` answer
//!   advertises `sessionCapabilities.systemPrompt`.
//! - `delete` (default false): the default `initialize` answer advertises
//!   `sessionCapabilities.delete` (v2: `capabilities.session.delete`), and
//!   `session/delete` is answered `{}`; without it, it is not found.
//! - `protocol`: `2` makes the agent speak ACP v2 when an `initialize`
//!   offers 2 (`protocolVersion` 2 or more); a v1 offer is answered as
//!   without it. On v2 the default `initialize` answer is v2-shaped (`info`,
//!   `capabilities.session`, `authMethods` with `methodId`), `session/new`
//!   names its options `configId` (the effort one `reasoning_effort`) and
//!   lists `availableCommands`, `session/resume` sends `state_update` idle
//!   and answers its `configOptions`, and `session/load`,
//!   `session/set_mode` and `session/set_model` are not found. A v2 prompt
//!   step goes as Codex's: `raw`; `state_update` running; a
//!   `user_message_chunk` per prompt block (one `messageId`); the answer
//!   `{messageId}` (or the step's `error` before running, and nothing
//!   more); with `local: true` the echo and answer come before running, as
//!   for a local slash command; with `reject` (an error) the prompt is
//!   answered with it right after running, or after the final idle with
//!   `reject_after_idle: true`, and never echoed; `echo`; `updates`; each
//!   `permission`
//!   between `state_update` requires_action and running;
//!   then `state_update` idle with `stop_reason` (`end`), with `stopReason`
//!   `error` and the step's `idle_error` as `error` when that is set, with
//!   `cancelled` once `session/cancel` names the session (`stall`), each
//!   key of the step's `idle_keys` added to that idle, or the exit (`exit`);
//!   then `later`. A prompt that comes while a step of its
//!   session runs gets its echo and answer only, as a steered message.
//!   With `steer` (`{before?, after?, error?, hold?}`) the step waits, after
//!   its `updates`, for such a prompt: it sends `before`, then that prompt's
//!   echo and answer (or the `error` as its answer, with no echo; with
//!   `hold: true` that error waits and is the first thing the process's next
//!   `session/prompt` sends, before its `raw`), then `after`, and goes on
//!   with `permission` and the end. A `stall` step with `cancel_exit` exits
//!   with that code at the cancel instead of going idle.
//! - `auth_status` (default false): the v2 `initialize` answer advertises
//!   `capabilities.auth.status`, as Codex's does; script its `auth/status`
//!   answer with `answers`.
//! - `refuse_v2`: an `initialize` that offers 2 is answered with this
//!   JSON-RPC error (`{code, message}`); a v1 offer is answered as usual.
//!   Without `protocol` and `refuse_v2`, a v2 offer gets the v1 answer.
//! - `account`: a path. While that file does not exist `session/new` answers
//!   error `-32000`; `authenticate` and `auth/login` create it and answer
//!   `{}`; `logout` and `auth/logout` remove it and answer `{}`. `answers`
//!   still wins over it.
//! - `auth_methods`: replaces the default `authMethods`.
//! - `link_methods`: appended to `authMethods` only when the client's
//!   `initialize` declares `elicitation.url`.
//! - `logout` (default false): the v1 `initialize` answer advertises
//!   `agentCapabilities.auth.logout`.
//! - `auth_methods_key`: the key the v1 `initialize` answer lists its
//!   methods under, in place of `authMethods`.
//! - `eof_note` (default false): at stdin EOF the agent logs the frame
//!   `{"method": "eof", "params": {"cwd": <its working folder still exists>}}`.
//!
//! A `prompts` entry with `echo: true` first sends one `agent_message_chunk`
//! that tells what the prompt carried: each text block verbatim, in a
//! ```text fence, then each image block's type and size.
//!
//! An `<update>` is the `update` object; it is sent as
//! `session/update {sessionId, update}`, on the session its `session` key
//! names (the key is not sent), else the request's. One with a `jsonrpc` key
//! is a whole frame, sent as it is. A string is written as that line, which
//! is not ACP. One with one of these keys is a shorthand
//! for the updates it stands for (a `path` is read when the update is sent;
//! `mimeType` defaults to the type its extension names):
//!
//! - `image`: `{path, mimeType?}`, an `agent_message_chunk` with that file
//!   as an `image` block.
//! - `resource_blob`: `{path, mimeType?, uri?}`, an `agent_message_chunk`
//!   with that file as an embedded `resource` with a `blob` (its `uri`
//!   defaults to the path's `file://` URI).
//! - `resource_link`: `{uri, name?, mimeType?, size?}`, an
//!   `agent_message_chunk` with a `resource_link` block (its `name` defaults
//!   to the URI's last segment).
//! - `tool_image`: `{toolCallId, path, title?, kind?, mimeType?, rawInput?,
//!   raw_output?}`, a `tool_call` (pending) and then a `tool_call_update`
//!   (completed) whose `content` is that file as an `image` block; with
//!   `raw_output: true` its `rawOutput` carries the same base64 too, as an
//!   Anthropic `image` block.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
    /// The prompt threads waiting for the answer to their request, by its id as JSON text.
    permission_answers: Mutex<HashMap<String, Sender<()>>>,
    /// One per prompt thread: its session and the channel `session/cancel`
    /// signals. Signalled before the thread stalls too, so a cancel that
    /// arrives early is not lost.
    cancels: Mutex<Vec<(Value, Sender<()>)>>,
    /// How many requests of each method this process answered from a list of answers.
    calls: Mutex<HashMap<String, usize>>,
    /// This process agreed to ACP v2.
    v2: AtomicBool,
    /// The sessions a v2 prompt step runs in, by their id as JSON text.
    busy: Mutex<HashSet<String>>,
    /// The v2 prompt messages so far, for their `messageId`.
    messages: AtomicUsize,
    /// The v2 steps waiting for a steered prompt, by their session as JSON text.
    joins: Mutex<HashMap<String, Sender<(Value, Value)>>>,
    /// Steered prompts whose error answer waits for the next prompt: (id, answer).
    held: Mutex<Vec<(Value, Value)>>,
}

mod opencode_server;

/// Writes down the environment and the working folder it was started with.
fn record_start() {
    if let Ok(path) = std::env::var("FAKE_ACP_ENV") {
        let env: serde_json::Map<String, Value> = std::env::vars()
            .filter(|(k, _)| k != "OPENCODE_PASSWORD")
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
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("serve") {
        record_start();
        return opencode_server::serve();
    }
    let script = match std::env::var("FAKE_ACP_SCRIPT") {
        Ok(path) => {
            let text = std::fs::read_to_string(&path).expect("FAKE_ACP_SCRIPT is readable");
            serde_json::from_str(&text).expect("FAKE_ACP_SCRIPT is JSON")
        }
        Err(_) => json!({}),
    };
    record_start();
    for line in script["stderr"].as_array().into_iter().flatten() {
        eprintln!("{}", line.as_str().unwrap_or_default());
    }
    if let Some(code) = script["exit_on_start"].as_i64() {
        std::process::exit(code as i32);
    }
    if let Ok(asks) = std::env::var("III_PI_ASKS")
        && script["extension"] != json!(false)
    {
        std::fs::write(format!("{asks}.loaded"), "").expect("the extension's folder is there");
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let given = std::env::var("OPENCODE_CONFIG_CONTENT").ok().or_else(|| {
        std::env::var("KILO_CONFIG_CONTENT")
            .ok()
            .filter(|text| text.contains("\"task *\"") || text.contains("iii-gateway"))
    });
    let gateway = given.as_ref().is_some_and(|g| g.contains("iii-gateway"));
    let prints = script.get("prints_gateway").filter(|_| gateway);
    let prints = prints.or_else(|| script.get("prints_given").filter(|_| given.is_some()));
    match prints.unwrap_or(&script["prints"]).get(args.join(" ")) {
        Some(Value::String(text)) => {
            println!("{text}");
            return;
        }
        Some(_) => loop {
            std::thread::park();
        },
        None => {}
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
        v2: AtomicBool::new(false),
        busy: Mutex::new(HashSet::new()),
        messages: AtomicUsize::new(0),
        joins: Mutex::new(HashMap::new()),
        held: Mutex::new(Vec::new()),
    });
    if agent.script["pi"].is_object() || agent.script["log_args"] == true {
        agent.log(&json!({"args":args}));
    }
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(frame) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        agent.log(&frame);
        if agent.script["pi"].is_object() {
            agent.pi(frame);
        } else {
            agent.receive(frame);
        }
    }
    if agent.script["eof_note"] == json!(true) {
        let cwd = std::env::current_dir().is_ok_and(|d| d.exists());
        agent.log(&json!({"method": "eof", "params": {"cwd": cwd}}));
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
        for entry in updates.as_array().into_iter().flatten() {
            std::thread::sleep(delay);
            // Expanded now, not up front: a shorthand's file is read when
            // its update is sent.
            for (i, update) in expand(entry).into_iter().enumerate() {
                if i > 0 {
                    std::thread::sleep(delay);
                }
                self.send_update(session, update);
            }
        }
    }

    fn send_update(&self, session: &Value, mut update: Value) {
        if let Some(line) = update.as_str() {
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "{line}").and_then(|()| out.flush());
            return;
        }
        if update.get("jsonrpc").is_some() {
            self.send(update);
            return;
        }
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

    fn receive(self: &Arc<Self>, frame: Value) {
        let method = frame["method"].as_str();
        let params = frame.get("params").cloned().unwrap_or(Value::Null);
        match (method, frame.get("id")) {
            (None, Some(id)) => {
                let waiting = self
                    .permission_answers
                    .lock()
                    .unwrap()
                    .remove(&id.to_string());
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
                // A v2 prompt while its session's step runs joins that turn.
                if self.v2.load(Ordering::SeqCst)
                    && self
                        .busy
                        .lock()
                        .unwrap()
                        .contains(&params["sessionId"].to_string())
                {
                    let join = self
                        .joins
                        .lock()
                        .unwrap()
                        .remove(&params["sessionId"].to_string());
                    match join {
                        Some(join) => {
                            let _ = join.send((id.clone(), params));
                        }
                        None => self.inserted(id, &params),
                    }
                    return;
                }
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
            (Some(method), Some(id)) if self.script["wait_for"].get(method).is_some() => {
                let (agent, id, method) = (self.clone(), id.clone(), method.to_string());
                std::thread::spawn(move || {
                    let gate = agent.script["wait_for"][method.as_str()].as_str();
                    while !Path::new(gate.unwrap_or_default()).exists() {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    agent.request(&id, &method, &params);
                });
            }
            (Some(method), Some(id)) => self.request(id, method, &params),
            // Other notifications are only logged.
            _ => {}
        }
    }

    fn scripted(&self, table: &str, method: &str) -> Option<&Value> {
        match self.script[table].get(method) {
            Some(Value::Array(list)) => {
                let mut calls = self.calls.lock().unwrap();
                let n = calls.entry(method.to_string()).or_default();
                let entry = list.get(*n).or(list.last());
                *n += 1;
                entry
            }
            other => other,
        }
    }

    fn pi(&self, frame: Value) {
        let method = frame["type"].as_str().unwrap();
        let reply = self.scripted("pi", method).unwrap_or(&Value::Null);
        let emit = |key: &str| {
            for event in reply[key].as_array().into_iter().flatten() {
                self.send(event.clone());
            }
        };
        emit("before");
        if method != "extension_ui_response" && reply["hang"] != true {
            self.send(json!({"id":frame["id"],"type":"response","command":method,
                "success":reply["error"].is_null(),"data":reply["data"],"error":reply["error"]}));
        }
        emit("after");
    }

    fn request(&self, id: &Value, method: &str, params: &Value) {
        self.updates(
            &params["sessionId"],
            &self.script["before"][method],
            Duration::ZERO,
        );
        let scripted = self.scripted("answers", method);
        let answer = match scripted {
            Some(scripted) if scripted["hang"] == json!(true) => return,
            Some(scripted) if scripted.get("exit").is_some() => {
                std::process::exit(scripted["exit"].as_i64().unwrap_or(1) as i32)
            }
            Some(scripted) => scripted.clone(),
            None => self.default_answer(method, params),
        };
        let answer = self.begun(method, answer);
        // A v2 resume ends with the session's current state.
        if method == "session/resume"
            && self.v2.load(Ordering::SeqCst)
            && answer.get("error").is_none()
        {
            self.state(&params["sessionId"], json!({"state": "idle"}));
        }
        self.answer(id, &answer);
        let session = match &answer["result"]["sessionId"] {
            Value::Null => &params["sessionId"],
            new => new,
        };
        self.updates(session, &self.script["after"][method], Duration::ZERO);
    }

    /// fx lists the selected provider's models and starts in the mode it was given.
    fn begun(&self, method: &str, mut answer: Value) -> Value {
        let opens = matches!(method, "session/new" | "session/load" | "session/resume");
        if opens
            && let Ok(provider) = std::env::var("FX_PROVIDER")
            && let Some(options) = self.script["fx_gateway"].get(provider.as_str())
        {
            answer["result"]["configOptions"] = options.clone();
        }
        let options = answer.pointer_mut("/result/configOptions");
        if let (true, Ok(mode)) = (opens, std::env::var("FX_PERMISSION_MODE")) {
            let options = options.and_then(Value::as_array_mut).into_iter().flatten();
            for option in options.filter(|option| option["id"] == "mode") {
                option["currentValue"] = json!(mode);
            }
        }
        answer
    }

    fn default_answer(&self, method: &str, params: &Value) -> Value {
        let offers_v2 = method == "initialize" && params["protocolVersion"].as_u64() >= Some(2);
        if offers_v2 && let Some(error) = self.script.get("refuse_v2") {
            return json!({"error": error});
        }
        if offers_v2 && self.script["protocol"] == json!(2) {
            self.v2.store(true, Ordering::SeqCst);
            return json!({"result": self.initialize_v2(params)});
        }
        let v2 = self.v2.load(Ordering::SeqCst);
        if let Some(account) = self.script["account"].as_str() {
            // `{CODEX_HOME}`: the folder the agent was started on, else the
            // script's `own_home` (its own sign-in's).
            let home = std::env::var("CODEX_HOME").ok();
            let home = home.or_else(|| self.script["own_home"].as_str().map(str::to_string));
            let account = account.replace("{CODEX_HOME}", &home.unwrap_or_default());
            let account = account.as_str();
            match method {
                "authenticate" | "auth/login" => {
                    std::fs::write(account, "").expect("the account file is writable");
                    return json!({"result": {}});
                }
                "logout" | "auth/logout" => {
                    let _ = std::fs::remove_file(account);
                    return json!({"result": {}});
                }
                "session/new" if !Path::new(account).exists() => {
                    return json!({"error": {"code": -32000, "message": "Authentication required"}});
                }
                _ => {}
            }
        }
        let result = match method {
            "initialize" => {
                let mut answer = json!({
                "protocolVersion": 1,
                "agentInfo": {"name": "fake-acp-agent", "title": "Fake Agent", "version": "0.0.1"},
                "agentCapabilities": {
                    "loadSession": true,
                    "promptCapabilities": {"image": self.script["prompt_image"] != json!(false)},
                    "sessionCapabilities": self.session_capabilities(),
                },
                "authMethods": self.auth_methods(params, "id"),
                });
                if self.script["logout"] == json!(true) {
                    answer["agentCapabilities"]["auth"] = json!({"logout": {}});
                }
                if let Some(key) = self.script["auth_methods_key"].as_str() {
                    answer[key] = answer
                        .as_object_mut()
                        .unwrap()
                        .remove("authMethods")
                        .unwrap();
                }
                answer
            }
            "session/new" => {
                let n = self.sessions.fetch_add(1, Ordering::SeqCst) + 1;
                let mut answer =
                    json!({"sessionId": format!("fake-{n}"), "configOptions": config_options(v2)});
                if v2 {
                    answer["availableCommands"] = json!([{
                        "name": "review", "description": "Review the changes",
                        "input": {"hint": "[branch]", "type": "text"}, "type": "command",
                    }]);
                }
                answer
            }
            "session/resume" if v2 => json!({"configOptions": config_options(true)}),
            // v2 folds load into resume, and modes and models into options.
            "session/load" | "session/set_model" | "session/set_mode" if v2 => {
                let message = format!("Method not found: {method}");
                return json!({"error": {"code": -32601, "message": message}});
            }
            "session/load"
            | "session/resume"
            | "session/close"
            | "session/set_config_option"
            | "session/set_model"
            | "session/set_mode" => json!({}),
            "session/delete" if self.script["delete"] == json!(true) => json!({}),
            _ => {
                let message = format!("Method not found: {method}");
                return json!({"error": {"code": -32601, "message": message}});
            }
        };
        json!({"result": result})
    }

    /// The v2 `initialize` answer: the v1 one, renamed and with object markers.
    fn initialize_v2(&self, params: &Value) -> Value {
        let mut session = json!({"prompt": {}});
        if self.script["prompt_image"] != json!(false) {
            session["prompt"]["image"] = json!({});
        }
        if self.script["additional_directories"] == json!(true) {
            session["additionalDirectories"] = json!({});
        }
        if self.script["system_prompt"] == json!(true) {
            session["systemPrompt"] = json!({});
        }
        if self.script["delete"] == json!(true) {
            session["delete"] = json!({});
        }
        let mut auth = json!({});
        if self.script["auth_status"] == json!(true) {
            auth["status"] = json!({});
        }
        json!({
            "protocolVersion": 2,
            "info": {"name": "fake-acp-agent", "title": "Fake Agent", "version": "0.0.1"},
            "capabilities": {"session": session, "auth": auth},
            "authMethods": self.auth_methods(params, "methodId"),
        })
    }

    /// `auth_methods` or the default one (its id under `id_key`), and
    /// `link_methods` when the `initialize` `params` say links can be shown.
    fn auth_methods(&self, params: &Value, id_key: &str) -> Value {
        let mut methods = self.script.get("auth_methods").cloned().unwrap_or_else(|| {
            json!([{id_key: "login", "name": "Log in", "description": "Run `fake login` in the terminal"}])
        });
        let caps = params
            .get("clientCapabilities")
            .or(params.get("capabilities"));
        let links = caps.is_some_and(|c| c["elicitation"].get("url").is_some());
        if let (true, Some(extra), Some(all)) = (
            links,
            self.script["link_methods"].as_array(),
            methods.as_array_mut(),
        ) {
            all.extend(extra.iter().cloned());
        }
        methods
    }

    fn session_capabilities(&self) -> Value {
        let mut caps = json!({"resume": {}, "close": {}, "list": {}});
        if self.script["additional_directories"] == json!(true) {
            caps["additionalDirectories"] = json!({});
        }
        if self.script["system_prompt"] == json!(true) {
            caps["systemPrompt"] = json!({});
        }
        if self.script["delete"] == json!(true) {
            caps["delete"] = json!({});
        }
        caps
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
        let (v2, busy) = (self.v2.load(Ordering::SeqCst), session.to_string());
        if v2 {
            self.busy.lock().unwrap().insert(busy.clone());
        }
        // Registered before the answer, so a steer the answer allows finds it.
        let steered = step.get("steer").filter(|_| v2).map(|_| {
            let (join, joined) = mpsc::channel();
            self.joins.lock().unwrap().insert(busy.clone(), join);
            joined
        });
        let held = std::mem::take(&mut *self.held.lock().unwrap());
        for (steer_id, answer) in held {
            self.answer(&steer_id, &answer);
        }
        for frame in step["raw"].as_array().into_iter().flatten() {
            self.send(frame.clone());
        }
        if v2 {
            // Not taken in: the answer is the error, and no turn runs.
            if let Some(error) = step.get("error") {
                self.busy.lock().unwrap().remove(&busy);
                self.answer(id, &json!({"error": error}));
                return;
            }
            // Codex's order: a model turn runs before the message is taken
            // in; a local command is taken in at once and runs after.
            if step["local"] == json!(true) {
                self.inserted(id, params);
                self.state(session, json!({"state": "running"}));
            } else {
                self.state(session, json!({"state": "running"}));
                // A turn that ends without taking the message in rejects it.
                match step.get("reject") {
                    Some(_) if step["reject_after_idle"] == json!(true) => {}
                    Some(error) => self.answer(id, &json!({"error": error})),
                    None => self.inserted(id, params),
                }
            }
        }
        if step["echo"] == json!(true) {
            let text = echo(&params["prompt"]);
            let update = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}});
            self.updates(session, &json!([update]), Duration::ZERO);
        }
        self.updates(session, &step["updates"], delay);
        if let Some(Ok((steer_id, steer_params))) = steered.map(|joined| joined.recv()) {
            let steer = &step["steer"];
            self.updates(session, &steer["before"], delay);
            match steer.get("error") {
                Some(error) if steer["hold"] == json!(true) => {
                    let answer = json!({"error": error});
                    self.held.lock().unwrap().push((steer_id, answer));
                }
                Some(error) => self.answer(&steer_id, &json!({"error": error})),
                None => self.inserted(&steer_id, &steer_params),
            }
            self.updates(session, &steer["after"], delay);
        }
        // On v2 the turn waits on the person while a request is open.
        let ask = |permission: &Value| {
            if v2 {
                self.state(session, json!({"state": "requires_action"}));
            }
            self.ask(session, permission);
            if v2 {
                self.state(session, json!({"state": "running"}));
            }
        };
        match step.get("permission") {
            Some(Value::Array(asks)) => {
                for (i, permission) in asks.iter().enumerate() {
                    if i > 0 {
                        std::thread::sleep(delay);
                    }
                    ask(permission);
                }
            }
            Some(permission) => ask(permission),
            None => {}
        }
        self.updates(session, &step["answered"], delay);
        // v1 ends the turn with the prompt's answer, v2 with an idle state.
        let end = |stop_reason: &str, error: Option<&Value>| {
            if !v2 {
                return match error {
                    Some(error) => self.answer(id, &json!({"error": error})),
                    None => self.answer(id, &json!({"result": {"stopReason": stop_reason}})),
                };
            }
            self.busy.lock().unwrap().remove(&busy);
            let mut idle = json!({"state": "idle", "stopReason": stop_reason});
            if let Some(error) = error {
                idle["error"] = error.clone();
            }
            for (key, value) in step["idle_keys"].as_object().into_iter().flatten() {
                idle[key] = value.clone();
            }
            self.state(session, idle);
            if step["reject_after_idle"] == json!(true) {
                self.answer(id, &json!({"error": step["reject"]}));
            }
        };
        match step["then"].as_str().unwrap_or("end") {
            "stall" => {
                if self.script["ignore_cancel"] == json!(true) {
                    loop {
                        std::thread::park();
                    }
                }
                if cancelled.recv().is_ok() {
                    if let Some(code) = step["cancel_exit"].as_i64() {
                        std::process::exit(code as i32);
                    }
                    if let Some(permission) = step.get("permission_after_cancel") {
                        self.ask(session, permission);
                    }
                    end("cancelled", None);
                }
            }
            "exit" => std::process::exit(step["exit_code"].as_i64().unwrap_or(1) as i32),
            _ => {
                let error = step.get(if v2 { "idle_error" } else { "error" });
                let stop_reason = match error {
                    Some(_) if v2 => "error",
                    _ => step["stop_reason"].as_str().unwrap_or("end_turn"),
                };
                end(stop_reason, error);
                if let Some(code) = step["exit_after_end"].as_i64() {
                    std::process::exit(code as i32);
                }
            }
        }
        let later = Duration::from_millis(step["later_delay_ms"].as_u64().unwrap_or(0));
        self.updates(session, &step["later"], later);
    }

    /// A v2 prompt taken in: each of its blocks echoed as one user message,
    /// then the answer with that message's id.
    fn inserted(&self, id: &Value, params: &Value) {
        let n = self.messages.fetch_add(1, Ordering::SeqCst) + 1;
        let message_id = format!("msg-{n}");
        for block in params["prompt"].as_array().into_iter().flatten() {
            let chunk = json!({"sessionUpdate": "user_message_chunk", "messageId": message_id, "content": block});
            self.send_update(&params["sessionId"], chunk);
        }
        self.answer(id, &json!({"result": {"messageId": message_id}}));
    }

    /// A v2 `state_update` of `session`, with no background work.
    fn state(&self, session: &Value, mut state: Value) {
        state["sessionUpdate"] = json!("state_update");
        state["background"] = json!([]);
        self.send_update(session, state);
    }

    /// Sends `permission` (or its `method` and `params`) as request
    /// `perm-<n>` (or its `id`) and waits for its answer.
    fn ask(&self, session: &Value, permission: &Value) {
        let n = self.permissions.fetch_add(1, Ordering::SeqCst) + 1;
        let request_id = permission
            .get("id")
            .cloned()
            .unwrap_or(json!(format!("perm-{n}")));
        let (answered, answer) = mpsc::channel();
        // Registered before the request leaves, so a fast answer finds it.
        self.permission_answers
            .lock()
            .unwrap()
            .insert(request_id.to_string(), answered);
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

/// The options `session/new` answers; v2 names their id `configId`, and
/// names the effort option as Codex does.
fn config_options(v2: bool) -> Value {
    let mut options = json!([
        select(
            "model",
            "Model",
            "fake-smart",
            &[("fake-fast", "Fast"), ("fake-smart", "Smart")]
        ),
        select(
            "thought_level",
            "Thinking",
            "medium",
            &[("low", "Low"), ("medium", "Medium"), ("high", "High")]
        ),
        select(
            "mode",
            "Mode",
            "default",
            &[("default", "Default"), ("auto", "Auto")]
        ),
    ]);
    if v2 {
        options[1]["id"] = json!("reasoning_effort");
        for option in options.as_array_mut().into_iter().flatten() {
            option["configId"] = option
                .as_object_mut()
                .and_then(|o| o.remove("id"))
                .unwrap_or_default();
        }
    }
    options
}

fn select(id: &str, name: &str, current: &str, options: &[(&str, &str)]) -> Value {
    let options: Vec<Value> = options
        .iter()
        .map(|(value, name)| json!({"value": value, "name": name}))
        .collect();
    json!({"id": id, "name": name, "category": id, "type": "select", "currentValue": current, "options": options})
}

/// The updates one scripted `<update>` stands for: itself, or what its
/// shorthand key names.
fn expand(update: &Value) -> Vec<Value> {
    let chunk =
        |content: Value| json!({"sessionUpdate": "agent_message_chunk", "content": content});
    let with_session = |mut out: Value| {
        if let Some(session) = update.get("session") {
            out["session"] = session.clone();
        }
        out
    };
    if let Some(image) = update.get("image") {
        let (data, mime) = file(image);
        return vec![with_session(chunk(
            json!({"type": "image", "mimeType": mime, "data": data}),
        ))];
    }
    if let Some(blob) = update.get("resource_blob") {
        let (data, mime) = file(blob);
        let path = blob["path"].as_str().unwrap_or_default();
        let uri = blob["uri"]
            .as_str()
            .map_or_else(|| file_uri(path), str::to_string);
        let resource = json!({"uri": uri, "mimeType": mime, "blob": data});
        return vec![with_session(chunk(
            json!({"type": "resource", "resource": resource}),
        ))];
    }
    if let Some(link) = update.get("resource_link") {
        let uri = link["uri"].as_str().unwrap_or_default();
        let name = link["name"]
            .as_str()
            .unwrap_or_else(|| uri.rsplit('/').next().unwrap_or(uri));
        let mut content = json!({"type": "resource_link", "uri": uri, "name": name});
        for key in ["mimeType", "size", "title", "description"] {
            if let Some(value) = link.get(key) {
                content[key] = value.clone();
            }
        }
        return vec![with_session(chunk(content))];
    }
    if let Some(tool) = update.get("tool_image") {
        let (data, mime) = file(tool);
        let id = tool["toolCallId"].clone();
        let mut call = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": id,
            "title": tool.get("title").cloned().unwrap_or(json!("Read image")),
            "kind": tool.get("kind").cloned().unwrap_or(json!("read")),
            "status": "pending",
        });
        if let Some(input) = tool.get("rawInput") {
            call["rawInput"] = input.clone();
        }
        let mut done = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": id,
            "status": "completed",
            "content": [{"type": "content", "content": {"type": "image", "mimeType": mime, "data": data}}],
        });
        if tool["raw_output"] == json!(true) {
            done["rawOutput"] = json!([{"type": "image", "source": {"type": "base64", "media_type": mime, "data": data}}]);
        }
        return vec![with_session(call), with_session(done)];
    }
    vec![update.clone()]
}

/// The file `spec.path` as base64, and `spec.mimeType` or the type its
/// extension names.
fn file(spec: &Value) -> (String, String) {
    let path = spec["path"].as_str().expect("a shorthand names a path");
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path} is readable: {e}"));
    let mime = spec["mimeType"].as_str().map_or_else(
        || {
            let ext = path.rsplit('.').next().unwrap_or_default();
            match ext.to_ascii_lowercase().as_str() {
                "png" => "image/png",
                "jpg" | "jpeg" => "image/jpeg",
                "gif" => "image/gif",
                "webp" => "image/webp",
                "heic" => "image/heic",
                "svg" => "image/svg+xml",
                "json" => "application/json",
                "txt" => "text/plain",
                _ => "application/octet-stream",
            }
            .to_string()
        },
        str::to_string,
    );
    (base64(&bytes), mime)
}

/// Standard base64, padded.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// What a prompt carried, as the echo reply says it.
fn echo(prompt: &Value) -> String {
    let blocks = prompt.as_array().map_or(&[][..], Vec::as_slice);
    let texts: Vec<&str> = blocks
        .iter()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect();
    let images: Vec<&Value> = blocks.iter().filter(|b| b["type"] == "image").collect();
    let mut out = format!(
        "The prompt had {} blocks: {} text, {} image.\n",
        blocks.len(),
        texts.len(),
        images.len()
    );
    for (i, text) in texts.iter().enumerate() {
        out.push_str(&format!("\nText block {}:\n```text\n{text}\n```\n", i + 1));
    }
    if images.is_empty() {
        out.push_str("\nNo image block came.\n");
    }
    for (i, image) in images.iter().enumerate() {
        let data = image["data"].as_str().unwrap_or_default();
        let padding = data.bytes().rev().take_while(|b| *b == b'=').count();
        let bytes = (data.len() / 4 * 3).saturating_sub(padding);
        let mime = image["mimeType"].as_str().unwrap_or_default();
        out.push_str(&format!("\nImage block {}: {mime}, {bytes} bytes\n", i + 1));
    }
    out
}

/// `path`'s `file://` URI: `file:///tmp/x.png`, on Windows `file:///C:/x.png`.
fn file_uri(path: &str) -> String {
    let path = path.replace('\\', "/");
    match path.starts_with('/') {
        true => format!("file://{path}"),
        false => format!("file:///{path}"),
    }
}
