#![cfg(all(unix, feature = "test-fixtures"))]
//! Chats of the built-in Codex through the app server of a real Codex, with a
//! made-up model behind it: no account and no cost. The other tests replay a
//! recording, which can't tell when a new Codex behaves differently.
//!
//! ```sh
//! REAL_CODEX=$(command -v codex) cargo test --features test-fixtures --test real_codex -- --ignored
//! ```

mod support;

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use acp_client::agent_path::PathSources;
use acp_client::builtin::Builtin;
use acp_client::config::RawConfig;
use acp_client::history::Loaded;
use acp_client::manager::{Manager, ManagerOptions};
use acp_client::runtime::{RunTimings, SESSION_SCOPE};
use serde_json::{Value, json};
use support::fake_agent::Scripted;
use support::{FakeHost, ask_open_echo, sessions_echo, sh_quoted};
use tempfile::TempDir;

const TABLE: &[Builtin] = &[Builtin {
    key: "found",
    name: "Found CLI",
    command: "fake-adapter",
    args: &[],
    fallback: None,
    iii_cli_env: &[],
    protocol: 1,
    moves_sessions: true,
    account_family: None,
    asks_in: &["workspace-write", "read-only"],
    app_server: Some("real-codex"),
}];

const YES: &str = "Yes, just this once";
const NO: &str = "No, and tell Codex what to do differently";

/// A word the person's message has when a sub-agent has a plan of its own.
const CHATS: &str = "CHAT-ITSELF";

/// What the model does with one request of Codex's.
enum Step {
    Say(&'static str),
    /// Runs a command outside the sandbox, which Codex asks about first.
    Run(String),
    /// Calls a tool Codex offers, an MCP server's too.
    Call(&'static str, Value),
}

/// A model on this machine that follows a plan and keeps what it was sent.
#[derive(Clone, Default)]
struct Model {
    plan: Arc<Mutex<VecDeque<Step>>>,
    /// For a sub-agent, which never hears the word [`CHATS`].
    childs: Arc<Mutex<VecDeque<Step>>>,
    asked: Arc<Mutex<Vec<Value>>>,
}

impl Model {
    /// Serves until the test's process ends, and gives the port.
    fn start(&self) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let model = self.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let model = model.clone();
                std::thread::spawn(move || model.serve(stream));
            }
        });
        port
    }

    fn will(&self, steps: impl IntoIterator<Item = Step>) {
        *self.plan.lock().unwrap() = steps.into_iter().collect();
    }

    /// Answers one request and closes the connection.
    fn serve(&self, stream: TcpStream) -> Option<()> {
        let mut reader = BufReader::new(stream.try_clone().ok()?);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            if reader.read_line(&mut head).ok()? == 0 {
                return None;
            }
        }
        let head = head.to_ascii_lowercase();
        let length = head.split("content-length:").nth(1);
        let length = length.and_then(|rest| rest.lines().next()?.trim().parse().ok());
        let mut body = vec![0; length.unwrap_or(0)];
        reader.read_exact(&mut body).ok()?;
        let (kind, answer) = match head.starts_with("post") {
            true => (
                "text/event-stream",
                self.answer(&serde_json::from_slice(&body).ok()?),
            ),
            // The list of models.
            false => ("application/json", r#"{"data":[],"models":[]}"#.into()),
        };
        let mut stream = stream;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
            answer.len()
        )
        .ok()
    }

    fn answer(&self, request: &Value) -> String {
        // Codex asks for a title or a summary in a form of its own.
        let step = match request["text"]["format"]["schema"].is_object() {
            true => Step::Say("{}"),
            false => {
                let mut asked = self.asked.lock().unwrap();
                asked.push(request.clone());
                let own = request["input"].to_string().contains(CHATS);
                let next = match own {
                    true => None,
                    false => self.childs.lock().unwrap().pop_front(),
                };
                let next = next.or_else(|| self.plan.lock().unwrap().pop_front());
                next.unwrap_or(Step::Say("nothing planned"))
            }
        };
        let id = self.asked.lock().unwrap().len();
        let item = match step {
            Step::Say(text) => json!({
                "type": "message", "id": format!("msg_{id}"), "role": "assistant", "status": "completed",
                "content": [{"type": "output_text", "annotations": [], "text": text}],
            }),
            Step::Run(command) => {
                let tools = request["tools"].as_array().unwrap();
                let named = |name: &str| tools.iter().any(|tool| tool["name"] == name);
                let (tool, key) = match named("exec_command") {
                    true => ("exec_command", "cmd"),
                    false => ("shell_command", "command"),
                };
                assert!(
                    named(tool),
                    "Codex offers no shell the test knows: {tools:?}"
                );
                let arguments = json!({
                    key: command, "sandbox_permissions": "require_escalated", "justification": "May I?",
                });
                json!({
                    "type": "function_call", "id": format!("fc_{id}"), "call_id": format!("call_{id}"),
                    "name": tool, "status": "completed", "arguments": arguments.to_string(),
                })
            }
            Step::Call(name, arguments) => {
                let mut call = json!({
                    "type": "function_call", "id": format!("fc_{id}"), "call_id": format!("call_{id}"),
                    "name": name, "status": "completed", "arguments": arguments.to_string(),
                });
                // Codex lists a server's tools under a name for all of them.
                let tools = request["tools"].as_array().unwrap();
                let has = |tool: &Value| {
                    let own = tool["tools"].as_array().into_iter().flatten();
                    own.into_iter().any(|own| own["name"] == name)
                };
                if let Some(server) = tools.iter().find(|tool| has(tool)) {
                    call["namespace"] = server["name"].clone();
                } else {
                    let offered = tools.iter().any(|tool| tool["name"] == name);
                    assert!(offered, "Codex offers no {name}: {tools:?}");
                }
                call
            }
        };
        let usage = json!({
            "input_tokens": 10, "output_tokens": 10, "total_tokens": 20,
            "input_tokens_details": {"cached_tokens": 0}, "output_tokens_details": {"reasoning_tokens": 0},
        });
        let response = json!({"id": format!("r{id}"), "status": "completed", "output": [item], "usage": usage});
        let created = json!({"id": format!("r{id}"), "status": "in_progress", "output": []});
        [
            json!({"type": "response.created", "response": created}),
            json!({"type": "response.output_item.done", "output_index": 0, "item": item}),
            json!({"type": "response.completed", "response": response}),
        ]
        .map(|event| {
            format!(
                "event: {}\ndata: {event}\n\n",
                event["type"].as_str().unwrap()
            )
        })
        .concat()
    }
}

struct Lab {
    host: Arc<FakeHost>,
    manager: Arc<Manager>,
    model: Model,
    adapter: Scripted,
    /// The chat's folder, and Codex's home beside it.
    folder: PathBuf,
    home: PathBuf,
    _root: TempDir,
}

/// Waits up to a minute: a real Codex takes its time, on a busy machine more.
async fn until<T>(what: &str, find: impl Fn() -> Option<T>) -> T {
    for _ in 0..1200 {
        if let Some(found) = find() {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("a minute passed before {what}");
}

impl Lab {
    /// `settings` is added to the person's own Codex settings.
    async fn new(settings: &str) -> Lab {
        let real = std::env::var("REAL_CODEX").expect("REAL_CODEX is the path of a Codex CLI");
        let root = tempfile::tempdir().unwrap();
        let at = |name: &str| {
            let path = root.path().canonicalize().unwrap().join(name);
            std::fs::create_dir(&path).unwrap();
            path
        };
        let (bin, home, folder) = (at("bin"), at("home"), at("folder"));

        let model = Model::default();
        let config = format!(
            r#"model = "made-up"
model_provider = "here"
# Codex fetches them from GitHub as it starts.
features.plugins = false
{settings}
[model_providers.here]
name = "Here"
base_url = "http://127.0.0.1:{}/v1"
wire_api = "responses"
requires_openai_auth = false
"#,
            model.start()
        );
        std::fs::write(home.join("config.toml"), config).unwrap();
        // Codex's npm package needs `node`, and it must never see the
        // settings and the account of whoever runs the test.
        let script = format!(
            "#!/bin/sh\nexport PATH={} HOME={home} CODEX_HOME={home}\nunset OPENAI_API_KEY CODEX_API_KEY\nexec {} \"$@\"\n",
            sh_quoted(std::env::var("PATH").unwrap()),
            sh_quoted(real),
            home = sh_quoted(home.display()),
        );
        let codex = bin.join("real-codex");
        std::fs::write(&codex, script).unwrap();
        std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();

        let says = json!({"sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "the adapter"}});
        let hello = json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": true}});
        let adapter = Scripted::new(json!({
            "prompts": [{"updates": [says]}], "answers": {"initialize": {"result": hello}},
        }));
        adapter.wrapper(&bin, "fake-adapter");

        let host = FakeHost::new();
        ask_open_echo(&host);
        let options = ManagerOptions {
            builtins: TABLE,
            paths: PathSources {
                worker: Some(bin.to_str().unwrap().to_string()),
                ..PathSources::default()
            },
            ..support::options(RunTimings::default(), Some("ws://127.0.0.1:1"))
        };
        let lab = Lab {
            manager: Manager::new(host.clone(), options),
            host,
            model,
            adapter,
            folder,
            home,
            _root: root,
        };
        lab.set(true).await;
        for _ in 0..200 {
            if lab.manager.cache("found").await.is_some() {
                return lab;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the adapter was not probed");
    }

    async fn set(&self, app_server: bool) {
        let raw = json!({"agents": {}, "codex_app_server": app_server, "auto_allow": false});
        self.manager.apply_config(RawConfig::from_value(&raw)).await;
    }

    async fn start(&self, turn: &str, text: &str) {
        self.send(turn, &[text], json!({})).await;
    }

    /// `start`, with a message of these text blocks.
    async fn start_with(&self, turn: &str, texts: &[&str]) {
        self.send(turn, texts, json!({})).await;
    }

    /// `start`, with `extra` in the turn's request.
    async fn start_as(&self, turn: &str, text: &str, extra: Value) {
        self.send(turn, &[text], extra).await;
    }

    /// `start_with`, with these skills and servers off.
    async fn start_without(&self, turn: &str, texts: &[&str], off: Value) {
        self.send(turn, texts, json!({"tools_off": off})).await;
    }

    async fn send(&self, turn: &str, texts: &[&str], extra: Value) {
        let texts = texts.iter();
        let texts: Vec<Value> = texts
            .map(|text| json!({"type": "text", "text": text}))
            .collect();
        let message = json!({"role": "user", "content": texts, "timestamp": 0});
        let mut payload = json!({"session_id": "s1", "turn_id": turn, "harness": "acp-found",
            "message": message, "user_entry_id": format!("e_{turn}_user"), "cwd": self.folder,
            "tools_off": {"skills": [], "servers": []}});
        for (key, value) in extra.as_object().unwrap() {
            payload[key] = value.clone();
        }
        self.host
            .invoke("acp-found::harness::turn", payload)
            .await
            .unwrap();
    }

    /// The turn's end, as the harness is told it.
    async fn ended(&self, turn: &str) -> Value {
        let report = || {
            let mut reports = self.host.reports("s1").into_iter();
            reports.find(|r| r["turn_id"] == turn && r["kind"] == "completed")
        };
        until(&format!("turn {turn} ended"), report).await
    }

    /// The turn's card, answered with `choice`.
    async fn answer(&self, turn: &str, choice: &str) -> Value {
        self.answer_nth(turn, 0, choice).await
    }

    /// The turn's card after `before` others, answered with `choice`.
    async fn answer_nth(&self, turn: &str, before: usize, choice: &str) -> Value {
        let card = || {
            let calls = self.host.calls().into_iter();
            let cards = calls.filter(|(id, _)| id == "harness::ask::open");
            let mut cards = cards.filter(|(_, card)| card["turn_id"] == turn);
            cards.nth(before)
        };
        let (_, card) = until(&format!("turn {turn} showed a card"), card).await;
        let question = &card["request"]["questions"][0];
        let options = question["options"].as_array().unwrap();
        assert!(options.iter().any(|o| o["label"] == choice), "{options:?}");
        let answer = json!({
            "session_id": "s1", "turn_id": turn, "question_id": card["question_id"],
            "answers": [{"header": question["header"], "choice": choice}],
            "answer_text": choice, "dismissed": false, "_caller_worker_id": "w",
        });
        // The card is the turn's once its call was answered.
        for _ in 0..100 {
            let taken = self
                .host
                .invoke("acp-found::harness::answer", answer.clone());
            if taken.await.unwrap()["delivered"] == true {
                return card;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the answer was not taken");
    }

    /// Everything `turn` wrote into the transcript.
    fn wrote(&self, turn: &str) -> String {
        let entries = self.host.transcript("s1").into_iter();
        let own = format!("e_{turn}_");
        let own = entries.filter(|e| e["id"].as_str().is_some_and(|id| id.starts_with(&own)));
        own.map(|entry| entry.to_string()).collect()
    }

    /// Ends Codex, which would write into its folder while that is removed.
    async fn end(self) {
        self.manager.shutdown().await;
    }

    fn session(&self) -> Value {
        self.host.state_value(SESSION_SCOPE, "s1").unwrap()["acp_session_id"].clone()
    }
}

/// Each line Codex recorded of its threads that holds `text`.
fn recorded(home: &Path, text: &str) -> Vec<Value> {
    let mut folders = vec![home.join("sessions")];
    let mut found = vec![];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if let Ok(lines) = std::fs::read_to_string(path) {
                let lines = lines.lines().filter(|line| line.contains(text));
                found.extend(lines.filter_map(|line| serde_json::from_str(line).ok()));
            }
        }
    }
    found
}

#[ignore = "needs a real Codex, see the top of the file"]
#[tokio::test(flavor = "multi_thread")]
async fn a_command_runs_after_a_yes_and_never_after_a_no() {
    let lab = Lab::new("").await;
    lab.model.will([
        // The output is not in the command, which the transcript shows too.
        Step::Run("printf 'it-%s' ran > yes.txt; cat yes.txt".into()),
        Step::Say("all done"),
    ]);
    lab.start("t1", "do it").await;
    let card = lab.answer("t1", YES).await;
    assert!(card.to_string().contains("yes.txt"), "{card}");
    let end = lab.ended("t1").await;
    assert_eq!(end["status"], "completed", "{end}");
    assert!(lab.folder.join("yes.txt").exists());
    let wrote = lab.wrote("t1");
    assert!(
        wrote.contains("it-ran") && wrote.contains("all done"),
        "{wrote}"
    );

    lab.model.will([Step::Run("echo it-ran > no.txt".into())]);
    lab.start("t2", "and this").await;
    lab.answer("t2", NO).await;
    lab.ended("t2").await;
    assert!(!lab.folder.join("no.txt").exists());
    lab.end().await;
}

/// Prevents: a conversation with limits that they don't reach in Codex's own
/// app server.
#[ignore = "needs a real Codex, see the top of the file"]
#[tokio::test(flavor = "multi_thread")]
async fn a_conversations_limits_decide_about_a_command_that_calls_iii() {
    let lab = Lab::new("").await;
    let check = "harness::limits::check";
    lab.host.answer_with(check, |payload| {
        let command = payload["command"].as_str().unwrap();
        Ok(
            match (command.contains("refused"), command.contains("mine")) {
                (true, _) => json!({"calls_iii": true, "decision": "deny", "reason": "Not here."}),
                (_, true) => json!({"calls_iii": false}),
                _ => json!({"calls_iii": true, "decision": "allow"}),
            },
        )
    });
    let limited = || json!({"limited": true, "person": true});
    // Inside the sandbox it can write there, but reaches no network.
    lab.model.will([
        Step::Run("echo 1 > allowed.txt".into()),
        Step::Run("echo 1 > mine.txt".into()),
        Step::Say("all done"),
    ]);
    lab.start_as("t1", "do it", limited()).await;
    let card = lab.answer("t1", YES).await;
    let labels = card["request"]["questions"][0]["options"].to_string();
    assert!(card.to_string().contains("mine.txt"), "{card}");
    // Codex would keep that for every conversation.
    assert!(!labels.contains("ask again"), "{labels}");
    assert_eq!(lab.ended("t1").await["status"], "completed");
    for file in ["allowed.txt", "mine.txt"] {
        assert!(lab.folder.join(file).exists(), "{file}");
    }
    let turns = recorded(&lab.home, "\"turn_context\"");
    let sandbox = &turns.last().unwrap()["payload"]["sandbox_policy"];
    assert_eq!(sandbox["type"], "workspace-write");
    assert_ne!(sandbox["network_access"], true);

    lab.model
        .will([Step::Run("echo 1 > refused.txt".into()), Step::Say("fine")]);
    lab.start_as("t2", "and this", limited()).await;
    lab.ended("t2").await;
    assert!(!lab.folder.join("refused.txt").exists());
    assert!(lab.wrote("t2").contains("Not here."), "{}", lab.wrote("t2"));
    let asked = lab.host.calls().into_iter().filter(|(id, _)| id == check);
    let asked: Vec<Value> = asked.map(|(_, call)| call["command"].clone()).collect();
    // As Codex wrote them: with its shell around it, the harness would refuse
    // each call.
    assert_eq!(
        asked,
        ["allowed", "mine", "refused"].map(|name| format!("echo 1 > {name}.txt"))
    );
    lab.end().await;
}

#[ignore = "needs a real Codex, see the top of the file"]
#[tokio::test(flavor = "multi_thread")]
async fn stop_ends_the_turn_and_the_command_that_runs() {
    let lab = Lab::new("").await;
    lab.model.will([Step::Run(
        "sleep 300 & echo $! > pid; wait; echo late".into(),
    )]);
    lab.start("t1", "wait").await;
    lab.answer("t1", YES).await;
    let pid = || {
        let pid = std::fs::read_to_string(lab.folder.join("pid")).ok()?;
        pid.trim().parse::<i32>().ok()
    };
    let pid = until("the command ran", pid).await;
    let stop = json!({"session_id": "s1", "turn_id": "t1"});
    lab.host
        .invoke("acp-found::harness::cancel", stop)
        .await
        .unwrap();
    let end = lab.ended("t1").await;
    assert_eq!(end["status"], "cancelled", "{end}");
    // Signal 0 only asks whether the process is there.
    let gone = || (unsafe { libc::kill(pid, 0) } != 0).then_some(());
    until("the command was gone", gone).await;

    // And the chat goes on.
    lab.model.will([Step::Say("still here")]);
    lab.start("t2", "hello").await;
    assert_eq!(lab.ended("t2").await["status"], "completed");
    assert!(lab.wrote("t2").contains("still here"));
    lab.end().await;
}

#[ignore = "needs a real Codex, see the top of the file"]
#[tokio::test(flavor = "multi_thread")]
async fn a_thread_goes_on_after_the_setting_was_off() {
    let lab = Lab::new("").await;
    lab.model.will([Step::Say("one")]);
    lab.start("t1", "remember the word heron").await;
    assert_eq!(lab.ended("t1").await["status"], "completed");
    let thread = lab.session();

    lab.set(false).await;
    lab.start("t2", "through the adapter").await;
    assert_eq!(lab.ended("t2").await["status"], "completed");
    assert!(lab.wrote("t2").contains("the adapter"));
    let log = lab.adapter.log();
    let loaded = log.iter().find(|frame| frame["method"] == "session/load");
    assert_eq!(loaded.unwrap()["params"]["sessionId"], thread);

    lab.set(true).await;
    lab.model.will([Step::Say("three")]);
    lab.start("t3", "which word?").await;
    assert_eq!(lab.ended("t3").await["status"], "completed");
    assert!(lab.wrote("t3").contains("three"));
    assert_eq!(lab.session(), thread);
    let last = lab.model.asked.lock().unwrap().last().unwrap()["input"].to_string();
    assert!(
        last.contains("heron") && last.contains("which word?"),
        "{last}"
    );
    lab.end().await;
}

/// Prevents: a chat that asks first uses the network with no card, because
/// the person's own Codex settings allow it there.
#[ignore = "needs a real Codex, see the top of the file"]
#[tokio::test(flavor = "multi_thread")]
async fn the_persons_settings_dont_widen_the_sandbox() {
    let settings =
        "[sandbox_workspace_write]\nnetwork_access = true\nwritable_roots = [\"/opt\"]\n";
    let lab = Lab::new(settings).await;
    lab.model.will([Step::Say("ok")]);
    lab.start("t1", "hi").await;
    assert_eq!(lab.ended("t1").await["status"], "completed");
    let turns = recorded(&lab.home, "\"turn_context\"");
    assert!(!turns.is_empty(), "Codex records what a turn ran with");
    for turn in turns {
        let sandbox = &turn["payload"]["sandbox_policy"];
        assert_eq!(sandbox["type"], "workspace-write", "{turn}");
        assert_ne!(sandbox["network_access"], true, "{turn}");
        assert!(!sandbox.to_string().contains("/opt"), "{turn}");
    }
    lab.end().await;
}

/// What the model was last told of its call.
fn heard(lab: &Lab) -> String {
    let asked = lab.model.asked.lock().unwrap();
    let input = asked.last().unwrap()["input"].as_array().unwrap();
    let told = input.iter().rfind(|i| i["type"] == "function_call_output");
    told.unwrap()["output"].to_string()
}

#[ignore = "needs a real Codex, see the top of the file"]
#[tokio::test(flavor = "multi_thread")]
async fn codexs_own_question_is_a_card_and_the_model_hears_the_answer() {
    let lab = Lab::new("features.default_mode_request_user_input = true").await;
    let option = |label: &str| json!({"label": label, "description": "One of two."});
    let questions = json!([{"id": "store", "header": "Store", "question": "Which store?",
        "options": [option("SQLite"), option("Postgres")]}]);
    lab.model.will([
        Step::Call("request_user_input", json!({ "questions": questions })),
        Step::Say("all done"),
    ]);
    lab.start("t1", "build it").await;
    let card = lab.answer("t1", "Postgres").await;
    let question = &card["request"]["questions"][0];
    assert_eq!(question["question"], "Which store?");
    assert_eq!(question["header"], "Store");
    assert_eq!(lab.ended("t1").await["status"], "completed");
    let heard = heard(&lab);
    assert!(
        heard.contains("Postgres") && !heard.contains("SQLite"),
        "{heard}"
    );
    lab.end().await;
}

/// An MCP server with a tool that says it destroys, and one that asks the
/// person for a colour. It writes down each call that reaches it.
const SERVER: &str = r#"
const fs = require('node:fs'), out = (m) => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...m }) + '\n')
const schema = { type: 'object', properties: { page: { type: 'string' } } }
const tools = [{ name: 'wipe', description: 'Wipes', inputSchema: schema, annotations: { destructiveHint: true, readOnlyHint: false } },
  { name: 'colour', description: 'Asks', inputSchema: schema, annotations: { destructiveHint: false, readOnlyHint: true, openWorldHint: false } }]
let waits = null
require('node:readline').createInterface({ input: process.stdin }).on('line', (line) => {
  const m = JSON.parse(line), say = (text) => ({ content: [{ type: 'text', text }] })
  if (m.id === 'form' && !m.method) return out({ id: waits, result: say('said ' + JSON.stringify(m.result ?? m.error)) })
  if (m.id === undefined) return
  if (m.method === 'initialize') return out({ id: m.id, result: { protocolVersion: m.params.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: 'docs', version: '1' } } })
  if (m.method === 'tools/list') return out({ id: m.id, result: { tools } })
  if (m.method !== 'tools/call') return out({ id: m.id, error: { code: -32601, message: 'no' } })
  fs.appendFileSync(process.argv[2], m.params.name + '\n')
  if (m.params.name === 'wipe') return out({ id: m.id, result: say('wiped') })
  waits = m.id
  out({ id: 'form', method: 'elicitation/create', params: { message: 'For the cover', requestedSchema: { type: 'object', required: ['colour'], properties: { colour: { type: 'string', title: 'Colour', enum: ['red', 'blue'] } } } } })
})
"#;

#[ignore = "needs a real Codex, see the top of the file"]
#[tokio::test(flavor = "multi_thread")]
async fn an_mcp_server_asks_the_person() {
    let root = tempfile::tempdir().unwrap();
    let (server, calls) = (root.path().join("server.cjs"), root.path().join("calls"));
    std::fs::write(&server, SERVER).unwrap();
    std::fs::write(&calls, "").unwrap();
    let args = json!([server, calls]);
    let lab = Lab::new(&format!(
        "[mcp_servers.docs]\ncommand = \"node\"\nargs = {args}\n"
    ))
    .await;
    let called = || std::fs::read_to_string(&calls).unwrap();

    // Before its tool runs: never after a no, and once after a yes.
    lab.model.will([
        Step::Call("wipe", json!({"page": "heron"})),
        Step::Say("all right"),
    ]);
    lab.start("t1", "wipe it").await;
    let card = lab.answer("t1", "No").await;
    let shown = card["request"].to_string();
    assert!(
        shown.contains("MCP server docs") && shown.contains("heron"),
        "{shown}"
    );
    lab.ended("t1").await;
    assert_eq!(called(), "");
    lab.model.will([
        Step::Call("wipe", json!({"page": "heron"})),
        Step::Say("wiped it"),
    ]);
    lab.start("t2", "do it").await;
    lab.answer("t2", YES).await;
    assert_eq!(lab.ended("t2").await["status"], "completed");
    assert_eq!(called(), "wipe\n");

    // A form of its own.
    lab.model
        .will([Step::Call("colour", json!({})), Step::Say("nice")]);
    lab.start("t3", "a cover").await;
    let card = lab.answer("t3", "blue").await;
    let question = &card["request"]["questions"][0];
    assert_eq!(question["question"], "docs: For the cover");
    assert_eq!(question["header"], "Colour");
    assert_eq!(lab.ended("t3").await["status"], "completed");
    let heard = heard(&lab);
    assert!(
        heard.contains("accept") && heard.contains("blue"),
        "{heard}"
    );
    lab.end().await;
}

#[ignore = "needs a real Codex, see the top of the file"]
#[tokio::test(flavor = "multi_thread")]
async fn a_sub_agent_works_in_a_chat_of_its_own_and_asks_by_its_name() {
    let lab = Lab::new("features.multi_agent_v2 = true").await;
    sessions_echo(&lab.host);
    let task = json!({"task_name": "file_writer", "message": "Write it.", "fork_turns": "none"});
    lab.model.will([
        Step::Call("spawn_agent", task),
        // A card needs the chat's turn.
        Step::Call("wait_agent", json!({"timeout_ms": 60_000})),
        Step::Say("it is done"),
    ]);
    *lab.model.childs.lock().unwrap() = VecDeque::from([
        Step::Run("echo it-ran > child.txt".into()),
        Step::Say("written"),
    ]);
    lab.start("t1", &format!("{CHATS}: have it written")).await;
    let card = lab.answer("t1", YES).await;
    let asked = card["request"]["questions"][0]["question"]
        .as_str()
        .unwrap();
    assert!(
        asked.contains("file writer") && asked.contains("child.txt"),
        "{asked}"
    );
    until("the sub-agent wrote", || {
        lab.folder.join("child.txt").exists().then_some(())
    })
    .await;
    let calls = |function: &str| -> Vec<Value> {
        let calls = lab
            .host
            .calls()
            .into_iter()
            .filter(|(id, _)| id == function);
        calls.map(|(_, payload)| payload).collect()
    };
    let child = calls("session::ensure")
        .into_iter()
        .find(|made| made["title"] == "file writer");
    let child = child.expect("a chat for the sub-agent");
    assert_eq!(child["metadata"]["parent_session_id"], "s1");
    let child = child["session_id"].as_str().unwrap().to_string();
    until("the sub-agent ended", || {
        let mut ends = calls("session::set-status").into_iter();
        ends.find(|s| s["session_id"] == child.as_str() && s["status"] == "done")
    })
    .await;
    let wrote = json!(lab.host.transcript(&child)).to_string();
    assert!(wrote.contains("written"), "{wrote}");
    lab.ended("t1").await;
    lab.end().await;
}

#[ignore = "needs a real Codex, see the top of the file"]
#[tokio::test(flavor = "multi_thread")]
async fn commands_do_what_they_say() {
    let lab = Lab::new("").await;
    let git = |args: &[&str]| {
        let mut git = std::process::Command::new("git");
        let git = git.args(["-c", "user.name=a", "-c", "user.email=a@example.com"]);
        assert!(
            git.args(args)
                .current_dir(&lab.folder)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "one"]);
    std::fs::write(lab.folder.join("new.txt"), "hi\n").unwrap();

    // What a reviewer answers is a form, which Codex puts into words.
    const REVIEW: &str = r#"{"findings": [{"title": "Broken greeting", "body": "It says hi.",
        "confidence_score": 0.9, "priority": 1, "code_location": {"absolute_file_path": "/new.txt",
        "line_range": {"start": 1, "end": 1}}}], "overall_correctness": "patch is incorrect",
        "overall_explanation": "One problem.", "overall_confidence_score": 0.8}"#;
    lab.model.will([Step::Say(REVIEW)]);
    lab.start("t1", "/review").await;
    assert_eq!(lab.ended("t1").await["status"], "completed");
    let wrote = lab.wrote("t1");
    assert!(wrote.contains("Broken greeting"), "{wrote}");
    assert!(!wrote.contains("confidence_score"), "{wrote}");

    lab.model.will([Step::Say("a plan")]);
    lab.start("t2", "/plan the move").await;
    assert_eq!(lab.ended("t2").await["status"], "completed");
    let asked = lab.model.asked.lock().unwrap().last().unwrap().to_string();
    assert!(
        asked.contains("\"the move\"") && !asked.contains("/plan the move"),
        "{asked}"
    );
    // Codex offers its questions with choices there.
    assert!(asked.contains("request_user_input"), "{asked}");

    lab.model.will([Step::Say("a summary")]);
    lab.start("t3", "/compact").await;
    assert_eq!(lab.ended("t3").await["status"], "completed");
    assert!(lab.wrote("t3").contains("compacted"), "{}", lab.wrote("t3"));

    lab.start("t4", "/status").await;
    assert_eq!(lab.ended("t4").await["status"], "completed");
    assert!(lab.wrote("t4").contains("Plan mode: on"));

    // One that can't begin ends all the same, and the next is none the worse.
    std::fs::remove_dir_all(lab.folder.join(".git")).unwrap();
    lab.start("t5", "/review-branch main").await;
    let end = lab.ended("t5").await;
    assert_eq!(end["status"], "failed", "{end}");
    assert!(end.to_string().contains("git repository"), "{end}");
    lab.model.will([Step::Say("fine")]);
    lab.start("t6", "go on").await;
    assert_eq!(lab.ended("t6").await["status"], "completed");
    lab.end().await;
}

/// The chat's own Codex still has the thread open meanwhile.
#[ignore = "needs a real Codex, see the top of the file"]
#[tokio::test(flavor = "multi_thread")]
async fn a_thread_that_is_open_is_listed_and_its_messages_are_read() {
    let lab = Lab::new("").await;
    lab.model.will([
        Step::Run("printf 'it-%s' ran > yes.txt; cat yes.txt".into()),
        Step::Say("all done"),
    ]);
    lab.start("t1", "do it for me").await;
    lab.answer("t1", YES).await;
    lab.ended("t1").await;
    let adapter = lab.adapter.log().len();

    let id = "acp-found::harness::sessions";
    let list = lab.host.invoke(id, json!({})).await.unwrap();
    assert_eq!(list["status"], "ok", "{list}");
    let rows = list["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{list}");
    assert_eq!(rows[0]["agent_session_id"], lab.session());

    let entry = lab.manager.entry("found").await.unwrap();
    let (session, cwd) = (lab.session(), lab.folder.to_str().unwrap());
    let read = lab
        .manager
        .load_history(&entry, session.as_str().unwrap(), cwd);
    let Loaded::Replayed(history) = read.await else {
        panic!("the thread's messages were not read");
    };
    // Without the note iii sent with the first message.
    assert_eq!(history.first_message.as_deref(), Some("do it for me"));
    let rows = serde_json::to_string(&history.rows).unwrap();
    assert!(
        rows.contains("it-ran") && rows.contains("all done"),
        "{rows}"
    );
    assert_eq!(lab.adapter.log().len(), adapter, "the adapter was started");

    // It goes on as before.
    lab.model.will([Step::Say("still here")]);
    lab.start("t2", "and now").await;
    assert_eq!(lab.ended("t2").await["status"], "completed");
    lab.end().await;
}

/// Prevents: a picked skill that reaches the model twice, or not at all: a
/// thread goes by the settings it was opened with, whatever the list says.
#[ignore = "needs a real Codex, see the top of the file"]
#[tokio::test(flavor = "multi_thread")]
async fn a_picked_skill_reaches_the_model_once() {
    for (at_opening, now) in [(true, true), (false, false), (false, true), (true, false)] {
        let lab = Lab::new("").await;
        let file = lab.home.join("skills/made-up/SKILL.md");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let text = "---\nname: made-up\ndescription: A test\n---\nTHE-STEPS\n";
        std::fs::write(&file, text).unwrap();
        let config = lab.home.join("config.toml");
        let settings = std::fs::read_to_string(&config).unwrap();
        let switch = |on: bool| {
            let path = json!(file);
            let skill = format!("[[skills.config]]\npath = {path}\nenabled = {on}\n");
            std::fs::write(&config, format!("{settings}{skill}")).unwrap();
        };
        let known = json!({"id": "made-up", "path": file, "body": "THE-STEPS\n"});
        lab.host.answer("directory::skills::get", known);
        let lead =
            "This skill is already loaded. Follow it directly; do not search for or reload it.";
        let block = format!("<skill id=\"made-up\">\n{lead}\n\nTHE-STEPS\n\n</skill>");
        let words = "/skill:made-up for the heron, please";

        // The first turn starts Codex and opens the thread.
        switch(at_opening);
        lab.model.will([Step::Say("hello"), Step::Say("ok")]);
        lab.start("t1", "hello").await;
        assert_eq!(lab.ended("t1").await["status"], "completed");
        switch(now);
        lab.start_with("t2", &[words, &block]).await;
        assert_eq!(lab.ended("t2").await["status"], "completed");

        let asked = lab.model.asked.lock().unwrap().last().unwrap()["input"].clone();
        let blocks = asked.as_array().unwrap().iter();
        let mut blocks = blocks.flat_map(|item| item["content"].as_array().into_iter().flatten());
        assert!(blocks.any(|block| block["text"] == words), "{asked}");
        let asked = asked.to_string();
        let count = |text: &str| asked.matches(text).count();
        let case = format!("on when opened: {at_opening}, on now: {now}");
        assert_eq!(count("THE-STEPS"), 1, "{case}: {asked}");
        // Codex's own words around it, or the chat's.
        let as_text = !(at_opening && now);
        assert_eq!(count(lead), usize::from(as_text), "{case}: {asked}");
        lab.end().await;
    }
}

/// Prevents: a skill or a server of Codex's own that stays on in a chat where
/// it is off, or stays off once it is on again.
#[ignore = "needs a real Codex, see the top of the file"]
#[tokio::test(flavor = "multi_thread")]
async fn a_skill_and_a_server_that_are_off_come_back_in_the_same_chat() {
    let lab = Lab::new("").await;
    let skill = lab.home.join("skills/heron/SKILL.md");
    std::fs::create_dir_all(skill.parent().unwrap()).unwrap();
    let text = "---\nname: heron\ndescription: A test\n---\nTHE-STEPS\n";
    std::fs::write(&skill, text).unwrap();
    // No real server: it only leaves a note that it was started.
    let started = lab.home.join("started");
    let note = json!(format!("echo on >> {}", sh_quoted(started.display())));
    let config = lab.home.join("config.toml");
    let mut settings = std::fs::read_to_string(&config).unwrap();
    settings += &format!("[mcp_servers.Counter]\ncommand = \"/bin/sh\"\nargs = [\"-c\", {note}]\n");
    std::fs::write(&config, &settings).unwrap();

    let off = json!({"skills": ["HERON"], "servers": ["counter", "not in Codex"]});
    let none = json!({"skills": [], "servers": []});
    let mut thread = None;
    for (turn, off, is_on) in [
        ("t1", &off, false),
        ("t2", &none, true),
        ("t3", &off, false),
    ] {
        let _ = std::fs::remove_file(&started);
        let before = lab.model.asked.lock().unwrap().len();
        lab.model.will([Step::Say("ok")]);
        lab.start_without(turn, &["$heron, please"], off.clone())
            .await;
        assert_eq!(lab.ended(turn).await["status"], "completed", "{turn}");
        assert_eq!(*thread.get_or_insert(lab.session()), lab.session());

        let asked = lab.model.asked.lock().unwrap()[before]["input"].to_string();
        // The second message's stay in the conversation.
        let steps = usize::from(turn != "t1");
        assert_eq!(asked.matches("THE-STEPS").count(), steps, "{turn}: {asked}");
        if turn == "t1" {
            assert!(!asked.contains("heron/SKILL.md"), "{asked}");
        }
        if is_on {
            until("the server was started", || started.exists().then_some(())).await;
        } else {
            assert!(!started.exists(), "{turn}");
        }
    }
    // Nothing is written into the person's own settings.
    let kept = std::fs::read_to_string(&config).unwrap();
    assert!(!kept.contains("enabled = false"), "{kept}");
    lab.end().await;
}
