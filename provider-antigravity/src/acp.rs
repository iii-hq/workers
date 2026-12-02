//! The ACP transport: one prompt turn against a fresh agent process, over
//! newline-delimited JSON-RPC on its stdio.
//!
//! The caller's functions reach the model as tools of a stub MCP server, so it
//! calls them natively. The agent's deny-all hook blocks every tool call; each
//! blocked call to a stub tool becomes a [`TurnEvent::Call`], and once the
//! batch of parallel calls is complete the turn is cancelled, so the model
//! never spends a step reacting to the block. The caller runs the calls and
//! sends their results in the next turn's history.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use llm_router::provider_scaffold::names::encode_tool_name;
use llm_router::types::events::Usage;
use llm_router::types::model::AgentFunction;
use serde::Serialize;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::lock;

pub const KILL_GRACE: Duration = Duration::from_millis(3_000);
pub const STDERR_TAIL_BYTES: usize = 4_096;
/// Parallel calls are announced within milliseconds of each other: this much quiet ends the batch.
pub const CALL_BATCH_QUIET: Duration = Duration::from_millis(300);
const MCP_SERVER_NAME: &str = "iii";
/// The subcommand of this binary that serves the stub MCP server.
pub const MCP_STUB_COMMAND: &str = "mcp-stub";
/// The file in the turn's workspace that lists the stub's tools.
pub const TOOLS_FILE: &str = "iii-tools.json";

/// ACP prompt content, the subset this client sends.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum PromptBlock {
    Text {
        text: String,
    },
    Image {
        #[serde(rename = "mimeType")]
        mime_type: String,
        data: String,
    },
}

/// What the agent did during a turn, in stream order.
#[derive(Debug, Clone, PartialEq)]
pub enum TurnEvent {
    Text(String),
    Thinking(String),
    /// A complete call to one of the caller's functions; the turn ends after the model's calls.
    Call {
        name: String,
        args: Map<String, Value>,
    },
    /// The agent tried one of its own tools, which are blocked.
    ToolAttempt(String),
}

pub struct AcpTurnOptions<'a> {
    pub bin: &'a str,
    pub args: Vec<String>,
    /// Fresh workspace for this turn; the MCP stub's tool list is written here.
    pub cwd: &'a Path,
    pub env: Vec<(&'static str, OsString)>,
    /// `session/set_model` before prompting; `None` keeps the agent's own model.
    pub model_id: Option<String>,
    /// `_meta` of `session/new`: where agy takes extra system instructions.
    pub session_meta: Option<Value>,
    pub prompt: Vec<PromptBlock>,
    pub tools: &'a [AgentFunction],
    /// The name the agent gives tool `name` of the MCP server `iii` (agy: `mcp_iii_<name>`).
    pub mcp_tool_name: fn(&str) -> String,
    /// Fires when the turn is aborted.
    pub cancel: watch::Receiver<bool>,
}

#[derive(Debug)]
pub enum AcpTurnResult {
    Done {
        stop_reason: String,
        usage: Option<Usage>,
        calls: usize,
    },
    Aborted,
    /// `rpc_error`: the agent answered with an error; otherwise it died or never started.
    Failed {
        message: String,
        rpc_error: bool,
        stderr: String,
        spawn_error: Option<io::Error>,
    },
}

#[derive(Debug)]
pub struct AcpTurn {
    pub result: AcpTurnResult,
    /// The session id, once `session/new` returned it.
    pub session_id: Option<String>,
}

/// Why a request got no result.
enum Failure {
    Aborted,
    /// A JSON-RPC error the agent answered with, as opposed to the agent dying.
    Rpc(String),
    Exited(String),
}

/// One prompt turn against a fresh ACP agent process. `Err` only when the
/// stub's tool list cannot be written.
pub async fn run_acp_turn(
    options: AcpTurnOptions<'_>,
    on_event: &mut (dyn FnMut(TurnEvent) + Send),
) -> io::Result<AcpTurn> {
    let names = mcp_names(options.tools);
    let tools = names
        .iter()
        .zip(options.tools)
        .map(|(name, tool)| {
            let declares_summary = tool.parameters.pointer("/properties/toolSummary").is_some();
            let agent_name = (options.mcp_tool_name)(name);
            (agent_name, (tool.name.clone(), declares_summary))
        })
        .collect();
    let mcp_servers = if options.tools.is_empty() {
        vec![]
    } else {
        vec![stub_server(options.cwd, options.tools, &names).await?]
    };
    let without_session = |result| AcpTurn {
        result,
        session_id: None,
    };
    if *options.cancel.borrow() {
        return Ok(without_session(AcpTurnResult::Aborted));
    }
    let agent = match AcpProcess::spawn(options.bin, &options.args, options.cwd, &options.env) {
        Ok(agent) => agent,
        Err(error) => {
            return Ok(without_session(AcpTurnResult::Failed {
                message: error.to_string(),
                rpc_error: false,
                stderr: String::new(),
                spawn_error: Some(error),
            }));
        }
    };
    let mut turn = Turn {
        agent,
        cancel: options.cancel,
        tools,
        seen: HashMap::new(),
        handled: HashSet::new(),
        calls: 0,
        quiet: None,
        settle_by: None,
        cancelled: false,
        session_id: String::new(),
        on_event,
    };
    let session = turn
        .session(
            options.cwd,
            mcp_servers,
            options.session_meta,
            options.model_id,
            options.prompt,
        )
        .await;
    let result = turn.outcome(session);
    turn.quiet = None;
    turn.agent.kill().await;
    Ok(AcpTurn {
        result,
        session_id: Some(turn.session_id).filter(|id| !id.is_empty()),
    })
}

/// Each tool's MCP name: its encoded bus id, with `_2`, `_3`... on a clash, so
/// ids that encode alike (`a::b`, `a__b`) never share one.
fn mcp_names(tools: &[AgentFunction]) -> Vec<String> {
    let mut taken = HashSet::new();
    tools
        .iter()
        .map(|tool| {
            let base = encode_tool_name(&tool.name);
            let mut name = base.clone();
            let mut n = 1;
            while !taken.insert(name.clone()) {
                n += 1;
                name = format!("{base}_{n}");
            }
            name
        })
        .collect()
}

/// `names` are the tools' MCP names, from [`mcp_names`].
async fn stub_server(cwd: &Path, tools: &[AgentFunction], names: &[String]) -> io::Result<Value> {
    let file = cwd.join(TOOLS_FILE);
    let declared: Vec<Value> = tools
        .iter()
        .zip(names)
        .map(|(tool, name)| {
            let schema = if tool.parameters.is_object() {
                tool.parameters.clone()
            } else {
                json!({ "type": "object", "properties": {} })
            };
            json!({
                "name": name,
                "description": tool.description,
                "inputSchema": schema,
            })
        })
        .collect();
    tokio::fs::write(&file, serde_json::to_vec(&declared)?).await?;
    // The stub is this same binary: no second executable to ship.
    let exe = std::env::current_exe()?;
    Ok(json!({
        "name": MCP_SERVER_NAME,
        "command": exe.to_string_lossy(),
        "args": [MCP_STUB_COMMAND, file.to_string_lossy()],
        "env": [],
    }))
}

struct Turn<'a> {
    agent: AcpProcess,
    cancel: watch::Receiver<bool>,
    /// Agent tool name → the caller's function id, and whether its schema declares `toolSummary`.
    tools: HashMap<String, (String, bool)>,
    /// What the events so far said about each tool call, by id.
    seen: HashMap<String, SeenCall>,
    handled: HashSet<String>,
    calls: usize,
    /// When the current batch of calls is complete.
    quiet: Option<Instant>,
    /// When agy must have answered the prompt after `session/cancel`.
    settle_by: Option<Instant>,
    cancelled: bool,
    session_id: String,
    on_event: &'a mut (dyn FnMut(TurnEvent) + Send),
}

impl Turn<'_> {
    async fn session(
        &mut self,
        cwd: &Path,
        mcp_servers: Vec<Value>,
        meta: Option<Value>,
        model_id: Option<String>,
        prompt: Vec<PromptBlock>,
    ) -> Result<Value, Failure> {
        self.request(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false },
                "clientInfo": { "name": "iii-provider-antigravity", "version": "0.1.0" },
            }),
        )
        .await?;
        let mut params = json!({ "cwd": cwd.to_string_lossy(), "mcpServers": mcp_servers });
        if let Some(meta) = meta {
            params["_meta"] = meta;
        }
        let session = self.request("session/new", params).await?;
        self.session_id = session
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if self.session_id.is_empty() {
            return Err(Failure::Rpc("session/new returned no sessionId".into()));
        }
        let session_id = self.session_id.clone();
        if let Some(model_id) = model_id {
            self.request(
                "session/set_model",
                json!({ "sessionId": session_id, "modelId": model_id }),
            )
            .await?;
        }
        self.request(
            "session/prompt",
            json!({ "sessionId": session_id, "prompt": prompt }),
        )
        .await
    }

    fn outcome(&self, session: Result<Value, Failure>) -> AcpTurnResult {
        let aborted = *self.cancel.borrow();
        let (message, rpc_error) = match session {
            Ok(_) if aborted => return AcpTurnResult::Aborted,
            Ok(result) => {
                return AcpTurnResult::Done {
                    stop_reason: js_string_or(result.get("stopReason"), "end_turn"),
                    usage: acp_usage(result.get("usage")),
                    calls: self.calls,
                };
            }
            Err(Failure::Aborted) => return AcpTurnResult::Aborted,
            Err(_) if aborted => return AcpTurnResult::Aborted,
            // The calls are complete and already streamed; the failure belongs to the step after them.
            Err(_) if self.calls > 0 => {
                return AcpTurnResult::Done {
                    stop_reason: "cancelled".into(),
                    usage: None,
                    calls: self.calls,
                };
            }
            Err(Failure::Rpc(message)) => (message, true),
            Err(Failure::Exited(message)) => (message, false),
        };
        AcpTurnResult::Failed {
            message,
            rpc_error,
            stderr: self.agent.stderr(),
            spawn_error: None,
        }
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, Failure> {
        let id = self.agent.next_id;
        self.agent.next_id += 1;
        self.agent
            .write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let (quiet, settle_by) = (self.quiet, self.settle_by);
            let step = tokio::select! {
                _ = fired(&mut self.cancel) => Step::Aborted,
                _ = tokio::time::sleep_until(quiet.unwrap_or_else(Instant::now)), if quiet.is_some() => Step::Quiet,
                _ = tokio::time::sleep_until(settle_by.unwrap_or_else(Instant::now)), if settle_by.is_some() => Step::Unsettled,
                line = self.agent.next_line() => Step::Line(line),
            };
            match step {
                Step::Aborted => return Err(Failure::Aborted),
                Step::Quiet => self.cancel_session(),
                Step::Unsettled => {
                    return Err(Failure::Exited(
                        "agy did not settle after session/cancel".into(),
                    ));
                }
                Step::Line(Some(line)) => {
                    if let Some(reply) = self.handle(&line, id) {
                        return reply;
                    }
                }
                Step::Line(None) => {
                    let detail = tokio::select! {
                        _ = fired(&mut self.cancel) => return Err(Failure::Aborted),
                        // agy may close stdout and live on: the cancel's deadline still holds.
                        _ = tokio::time::sleep_until(settle_by.unwrap_or_else(Instant::now)), if settle_by.is_some() => {
                            return Err(Failure::Exited("agy did not settle after session/cancel".into()));
                        }
                        detail = self.agent.exit_detail() => detail,
                    };
                    return Err(Failure::Exited(detail));
                }
            }
        }
    }

    /// Handles one line from the agent; `Some` when it answers request `waiting`.
    fn handle(&mut self, line: &str, waiting: u64) -> Option<Result<Value, Failure>> {
        // agy may log non-JSON lines
        let Ok(Value::Object(message)) = serde_json::from_str::<Value>(line) else {
            return None;
        };
        if let Some(method) = message.get("method").and_then(Value::as_str) {
            let params = message.get("params").unwrap_or(&Value::Null);
            match message.get("id") {
                None => self.on_notification(method, params),
                Some(id) => {
                    let reply = match self.on_request(method, params) {
                        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                        Err(error) => json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32601, "message": error },
                        }),
                    };
                    self.agent.write(&reply);
                }
            }
            return None;
        }
        if message.get("id").and_then(Value::as_u64) != Some(waiting) {
            return None;
        }
        if let Some(Value::Object(error)) = message.get("error") {
            return Some(Err(Failure::Rpc(rpc_error_text(error))));
        }
        Some(Ok(message.get("result").cloned().unwrap_or(Value::Null)))
    }

    fn on_notification(&mut self, method: &str, params: &Value) {
        if method != "session/update" {
            return;
        }
        let Some(update) = params.get("update").and_then(Value::as_object) else {
            return;
        };
        let kind = update.get("sessionUpdate").and_then(Value::as_str);
        match kind {
            Some("tool_call" | "tool_call_update") => self.tool_call(update),
            Some("agent_message_chunk" | "agent_thought_chunk") => {
                let Some(text) = update
                    .get("content")
                    .and_then(|content| content.get("text"))
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                else {
                    return;
                };
                // After its calls the model only reacts to the block: that step is not part of this turn.
                if self.calls > 0 {
                    return self.cancel_session();
                }
                (self.on_event)(if kind == Some("agent_message_chunk") {
                    TurnEvent::Text(text.to_string())
                } else {
                    TurnEvent::Thinking(text.to_string())
                });
            }
            _ => {}
        }
    }

    fn on_request(&mut self, method: &str, params: &Value) -> Result<Value, String> {
        if method != "session/request_permission" {
            return Err(format!("{method} is not supported by this client"));
        }
        // A second layer behind the hook: nothing the agent asks to run is allowed.
        if let Some(call) = params.get("toolCall").and_then(Value::as_object) {
            self.tool_call(call);
        }
        let reject = params
            .get("options")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .find(|choice| {
                choice
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .starts_with("reject")
            });
        Ok(match reject {
            Some(choice) => {
                let mut outcome = json!({ "outcome": "selected" });
                if let Some(option_id) = choice.get("optionId") {
                    outcome["optionId"] = option_id.clone();
                }
                json!({ "outcome": outcome })
            }
            None => json!({ "outcome": { "outcome": "cancelled" } }),
        })
    }

    /// A tool call the agent announced, updated or asked permission for.
    fn tool_call(&mut self, call: &Map<String, Value>) {
        let id = js_string(call.get("toolCallId"));
        if id.is_empty() {
            return;
        }
        // An ACP update may leave out the fields that did not change: merge what each event says.
        let seen = self.seen.entry(id.clone()).or_default();
        for (field, key) in [(&mut seen.name, "name"), (&mut seen.title, "title")] {
            let value = js_string(call.get(key));
            if !value.is_empty() {
                *field = value;
            }
        }
        if let Some(args) = call.get("rawInput").and_then(Value::as_object) {
            seen.args = Some(args.clone());
        }
        // `name` is agy's extension; plain ACP only has the human `title`.
        let name = if seen.name.is_empty() {
            &seen.title
        } else {
            &seen.name
        };
        if name.is_empty() {
            return; // the event that names the call decides what it is
        }
        let Some((target, declares_summary)) = self.tools.get(name).cloned() else {
            if self.handled.insert(id) {
                (self.on_event)(TurnEvent::ToolAttempt(name.clone()));
            }
            return;
        };
        let mut emitted = false;
        if let Some(args) = &seen.args
            && self.handled.insert(id)
        {
            let mut args = args.clone();
            if !declares_summary {
                args.remove("toolSummary"); // agy adds a UI summary to every call
            }
            self.calls += 1;
            emitted = true;
            (self.on_event)(TurnEvent::Call { name: target, args });
        }
        // A new call, or one still waiting for its input, keeps the batch open; news of a sent call does not.
        if self.calls > 0 && (emitted || seen.args.is_none()) {
            self.quiet = Some(Instant::now() + CALL_BATCH_QUIET);
        }
    }

    fn cancel_session(&mut self) {
        self.quiet = None;
        if self.cancelled || self.session_id.is_empty() {
            return;
        }
        self.cancelled = true;
        self.settle_by = Some(Instant::now() + KILL_GRACE);
        let notification = json!({
            "jsonrpc": "2.0",
            "method": "session/cancel",
            "params": { "sessionId": self.session_id },
        });
        self.agent.write(&notification);
    }
}

enum Step {
    Aborted,
    Quiet,
    /// agy did not answer the prompt in time after `session/cancel`.
    Unsettled,
    Line(Option<String>),
}

#[derive(Default)]
struct SeenCall {
    name: String,
    title: String,
    args: Option<Map<String, Value>>,
}

/// The agent process and its stdio. It runs in its own session with no
/// controlling terminal, so a lost login fails fast instead of waiting on a
/// TTY; signals go to its whole group, which also reaches the MCP stub it
/// launched.
struct AcpProcess {
    child: Child,
    pid: Option<u32>,
    /// Lines for stdin, written in order by a task so a large prompt never blocks reading stdout.
    stdin: Option<mpsc::UnboundedSender<String>>,
    stdout: BufReader<ChildStdout>,
    /// The partial line read so far; kept across cancelled reads.
    line: Vec<u8>,
    stderr: Arc<Mutex<String>>,
    stderr_task: Option<JoinHandle<()>>,
    next_id: u64,
}

impl AcpProcess {
    fn spawn(
        bin: &str,
        args: &[String],
        cwd: &Path,
        env: &[(&'static str, OsString)],
    ) -> io::Result<Self> {
        let mut command = Command::new(bin);
        command
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .envs(env.iter().map(|(key, value)| (*key, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        detach(&mut command);
        let mut child = command.spawn()?;
        let missing = || io::Error::other("agent stdio not captured");
        let mut stdin = child.stdin.take().ok_or_else(missing)?;
        let stdout = child.stdout.take().ok_or_else(missing)?;
        let mut stderr = child.stderr.take().ok_or_else(missing)?;

        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(line) = rx.recv().await {
                // EPIPE when the agent dies; its exit is reported from stdout
                if stdin.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
            }
        });
        let tail = Arc::new(Mutex::new(String::new()));
        let stderr_task = tokio::spawn({
            let tail = tail.clone();
            async move {
                let mut chunk = [0u8; 4096];
                while let Ok(read @ 1..) = stderr.read(&mut chunk).await {
                    let mut tail = lock(&tail);
                    tail.push_str(&String::from_utf8_lossy(&chunk[..read]));
                    keep_tail(&mut tail, STDERR_TAIL_BYTES);
                }
            }
        });
        Ok(Self {
            pid: child.id(),
            child,
            stdin: Some(tx),
            stdout: BufReader::new(stdout),
            line: Vec::new(),
            stderr: tail,
            stderr_task: Some(stderr_task),
            next_id: 1,
        })
    }

    fn write(&self, message: &Value) {
        if let Some(stdin) = &self.stdin {
            let _ = stdin.send(format!("{message}\n"));
        }
    }

    /// The next stdout line; `None` once stdout is closed. Cancel-safe.
    async fn next_line(&mut self) -> Option<String> {
        match self.stdout.read_until(b'\n', &mut self.line).await {
            Ok(0) | Err(_) if self.line.is_empty() => None,
            _ => {
                let line = String::from_utf8_lossy(&self.line).into_owned();
                self.line.clear();
                Some(line)
            }
        }
    }

    fn stderr(&self) -> String {
        lock(&self.stderr).clone()
    }

    /// Waits for the agent to exit and says how it did.
    async fn exit_detail(&mut self) -> String {
        let status = self.child.wait().await;
        // Taken only once finished: a cancelled wait leaves the task for kill() to stop.
        if let Some(task) = self.stderr_task.as_mut() {
            let _ = task.await;
        }
        self.stderr_task = None;
        let reason = match status {
            Ok(status) => format!("agent exited with {}", exit_label(status)),
            Err(error) => error.to_string(),
        };
        let stderr = self.stderr();
        match stderr.trim() {
            "" => reason,
            detail => format!("{reason}: {detail}"),
        }
    }

    /// Closes stdin, then SIGTERM to the group, SIGKILL after the grace period.
    /// Like Node's `close`, done once agy and every holder of its stderr (a
    /// child of agy that outlives it) are gone; a member of the group still
    /// left then (one that closed its stdio and ignores SIGTERM) gets SIGKILL,
    /// so nothing writes to the session's files after the turn cleans them up.
    async fn kill(&mut self) {
        self.stdin = None;
        // Even once agy has exited: a child of agy in its group may live on.
        signal_group(self.pid, libc::SIGTERM);
        let (child, stderr_task) = (&mut self.child, &mut self.stderr_task);
        let closed = async {
            let _ = child.wait().await;
            if let Some(task) = stderr_task.as_mut() {
                let _ = task.await;
            }
        };
        if tokio::time::timeout(KILL_GRACE, closed).await.is_err() {
            signal_group(self.pid, libc::SIGKILL);
            let _ = self.child.wait().await;
        }
        // Finished, or held open by a process outside the group: stop reading.
        if let Some(task) = self.stderr_task.take() {
            task.abort();
        }
        // The group id is not reused while it has a member, so this reaches only agy's group.
        if group_exists(self.pid) {
            signal_group(self.pid, libc::SIGKILL);
        }
    }
}

/// Runs the child in its own session (setsid): no controlling terminal, and
/// its pid is the group id [`signal_group`] signals.
pub(crate) fn detach(command: &mut Command) {
    // SAFETY: setsid is async-signal-safe and touches no parent state.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// Signals the process group led by `pid`; a group already gone is fine.
pub(crate) fn signal_group(pid: Option<u32>, signal: libc::c_int) {
    if let Some(pid) = pid.and_then(|pid| libc::pid_t::try_from(pid).ok()) {
        // SAFETY: kill only sends a signal; a negative pid addresses the group.
        unsafe {
            libc::kill(-pid, signal);
        }
    }
}

/// Whether the process group led by `pid` still has a member.
fn group_exists(pid: Option<u32>) -> bool {
    pid.and_then(|pid| libc::pid_t::try_from(pid).ok())
        // SAFETY: signal 0 sends nothing; it only checks that the group has a member.
        .is_some_and(|pid| unsafe { libc::kill(-pid, 0) } == 0)
}

/// How a process ended, as Node's `close` event reports it: the signal name, else the code.
pub(crate) fn exit_label(status: ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    if let Some(signal) = status.signal() {
        return match signal {
            libc::SIGHUP => "SIGHUP".into(),
            libc::SIGINT => "SIGINT".into(),
            libc::SIGQUIT => "SIGQUIT".into(),
            libc::SIGILL => "SIGILL".into(),
            libc::SIGTRAP => "SIGTRAP".into(),
            libc::SIGABRT => "SIGABRT".into(),
            libc::SIGBUS => "SIGBUS".into(),
            libc::SIGFPE => "SIGFPE".into(),
            libc::SIGKILL => "SIGKILL".into(),
            libc::SIGUSR1 => "SIGUSR1".into(),
            libc::SIGSEGV => "SIGSEGV".into(),
            libc::SIGUSR2 => "SIGUSR2".into(),
            libc::SIGPIPE => "SIGPIPE".into(),
            libc::SIGALRM => "SIGALRM".into(),
            libc::SIGTERM => "SIGTERM".into(),
            libc::SIGXCPU => "SIGXCPU".into(),
            libc::SIGXFSZ => "SIGXFSZ".into(),
            libc::SIGVTALRM => "SIGVTALRM".into(),
            libc::SIGPROF => "SIGPROF".into(),
            libc::SIGSYS => "SIGSYS".into(),
            other => format!("signal {other}"),
        };
    }
    status
        .code()
        .map_or_else(|| "null".into(), |code| code.to_string())
}

/// Resolves once `rx` holds `true`; never when its sender is gone unfired.
pub(crate) async fn fired(rx: &mut watch::Receiver<bool>) {
    if rx.wait_for(|fired| *fired).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// Keeps the last `max` bytes of `text`, cut on a character boundary.
pub(crate) fn keep_tail(text: &mut String, max: usize) {
    if text.len() <= max {
        return;
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text.drain(..start);
}

/// ACP prompt usage → router usage; only numeric fields count.
pub fn acp_usage(value: Option<&Value>) -> Option<Usage> {
    let usage = value?.as_object()?;
    let pick = |key: &str| usage.get(key).and_then(Value::as_u64);
    Some(Usage {
        input: pick("inputTokens"),
        output: pick("outputTokens"),
        cache_read: pick("cachedReadTokens"),
        reasoning: pick("thoughtTokens"),
        ..Usage::default()
    })
}

/// A JSON-RPC error object as the turn's failure text.
pub fn rpc_error_text(error: &Map<String, Value>) -> String {
    let message = js_string_or(error.get("message"), "agent error");
    match error.get("data") {
        Some(data) => format!("{message} {data}"),
        None => message,
    }
}

/// JavaScript's `String(value ?? '')` for a JSON value.
fn js_string(value: Option<&Value>) -> String {
    js_string_or(value, "")
}

fn js_string_or(value: Option<&Value>, default: &str) -> String {
    match value {
        None | Some(Value::Null) => default.to_string(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_tool_name_turns_bus_ids_into_valid_tool_names() {
        assert_eq!(
            encode_tool_name("engine::functions::list"),
            "engine__functions__list"
        );
        assert_eq!(encode_tool_name("agent_call"), "agent_call");
    }

    #[tokio::test]
    async fn the_stub_server_entry_runs_this_binary_on_the_turns_tool_file() {
        let cwd = std::env::temp_dir().join(format!(
            "provider-antigravity-stub-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&cwd).unwrap();
        let tools = [AgentFunction {
            name: "engine::workers::list".into(),
            description: "List workers.".into(),
            parameters: Value::Null,
            label: None,
            execution_mode: None,
        }];
        let entry = stub_server(&cwd, &tools, &mcp_names(&tools)).await.unwrap();
        let file = cwd.join(TOOLS_FILE);
        assert_eq!(
            entry,
            json!({
                "name": "iii",
                "command": std::env::current_exe().unwrap().to_string_lossy(),
                "args": [MCP_STUB_COMMAND, file.to_string_lossy()],
                "env": [],
            })
        );
        let declared: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(
            declared,
            json!([{
                "name": "engine__workers__list",
                "description": "List workers.",
                "inputSchema": { "type": "object", "properties": {} },
            }])
        );
        std::fs::remove_dir_all(&cwd).unwrap();
    }

    #[test]
    fn exit_label_names_the_signal_like_node() {
        use std::os::unix::process::ExitStatusExt;
        let label = |raw| exit_label(ExitStatus::from_raw(raw));
        assert_eq!(label(libc::SIGBUS), "SIGBUS");
        assert_eq!(label(libc::SIGTERM), "SIGTERM");
        assert_eq!(label(3 << 8), "3");
    }

    /// Whether group `pgid` has a member that is not a zombie: a zombie of
    /// agy's group waits on its reaper (init, a subreaper), not on kill().
    fn group_has_live_member(pgid: libc::pid_t) -> bool {
        // SAFETY: signal 0 sends nothing; it only checks that the group has a member.
        if unsafe { libc::kill(-pgid, 0) } != 0 {
            return false;
        }
        let Ok(entries) = std::fs::read_dir("/proc") else {
            return true; // no procfs: a zombie counts as alive
        };
        entries.flatten().any(|entry| {
            let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
                return false;
            };
            // after the `(comm)` field: state, ppid, pgrp
            let fields: Vec<&str> = stat
                .rsplit_once(')')
                .map_or("", |(_, rest)| rest)
                .split_whitespace()
                .take(3)
                .collect();
            fields.len() == 3 && fields[0] != "Z" && fields[2] == pgid.to_string()
        })
    }

    /// Runs `script` as agy, reads its first line, kills it and says whether its group outlived that.
    async fn group_outlives_kill(script: &str, read_to_eof: bool) -> bool {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut agent = AcpProcess::spawn(
            "/bin/sh",
            &["-c".into(), script.into()],
            &std::env::temp_dir(),
            &[("PATH", path)],
        )
        .unwrap();
        assert_eq!(agent.next_line().await.as_deref(), Some("ready\n"));
        if read_to_eof {
            assert_eq!(agent.next_line().await, None);
            agent.exit_detail().await;
        }
        let pid = libc::pid_t::try_from(agent.pid.unwrap()).unwrap();
        agent.kill().await;
        let deadline = Instant::now() + Duration::from_secs(2);
        while group_has_live_member(pid) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        group_has_live_member(pid)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn kill_also_stops_a_child_of_agy_that_ignores_sigterm_and_holds_its_stderr() {
        // The leader dies on SIGTERM; its child ignores it and keeps stdout and stderr open.
        let script = "(trap '' TERM; echo ready; exec sleep 30) & wait";
        assert!(
            !group_outlives_kill(script, false).await,
            "a member of agy's group outlived kill"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn kill_also_stops_a_child_of_agy_that_ignores_sigterm_and_closed_its_stdio() {
        let child = "(trap '' TERM; echo ready; exec sleep 30 </dev/null >/dev/null 2>&1) &";
        // agy still running when the turn ends, then agy already gone (its exit seen on stdout).
        for (script, exited) in [(format!("{child} wait"), false), (child.to_string(), true)] {
            assert!(
                !group_outlives_kill(&script, exited).await,
                "a member of agy's group outlived kill ({script})"
            );
        }
    }
}
