//! iii's hooks for Claude Code's tool calls. Claude Code asks the PreToolUse
//! gate (`hooks.rs`) before a tool call runs; the worker asks the harness there
//! (`harness::hook::report`), which asks whoever observes
//! `harness::hook::on-pre-call` for Claude Code's chats.
//!
//! A hook refuses a call, and does nothing else: Claude Code's own rules, mode
//! and cards decide on every call no hook refuses. A hook that wants the call
//! changed refuses it.
//!
//! Claude Code runs a call whose hook gave no answer. So a chat with a hook
//! that refuses when it fails is kept ([`Closed`]), also in a file the hook
//! command reads by itself, and its calls are refused while nobody can ask.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::runtime::IIIConnectionState;
use serde_json::{Value, json};

use crate::cli::chat::tool_function_id;
use crate::cli::hooks::Abort;
use crate::cli::worker::Worker;

const REPORT_FN: &str = "harness::hook::report";

/// Seconds Claude Code gives a gate that waits for hooks.
pub const WAITING_GATE_TIMEOUT_S: u64 = 60;
/// How long the hook command waits for the worker once it asks the hooks.
/// Over the harness's own limit (50 s), inside Claude Code's.
pub const HOOKS_ANSWER: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 56 });
/// How long the worker waits for the harness: that leaves the time to ask what
/// the limits of the conversation say (`limited.rs`).
const REPORT_TIMEOUT: Duration = Duration::from_secs(52);
/// How much sooner the harness has to answer: a hook that is still thinking
/// then has failed, and the harness says what that means.
const ANSWER_MARGIN: Duration = Duration::from_millis(400);
/// [`REPORT_TIMEOUT`] of a session started before the gate could wait, whose
/// settings are read once: its hook has five seconds in all, and the hook
/// command stops waiting after three.
const SHORT_REPORT_TIMEOUT: Duration = Duration::from_millis(2_200);

/// How often a waiting gate looks whether the engine is still there.
const CONNECTED_EVERY: Duration = Duration::from_millis(250);

/// The key a gate's event carries when its command can wait for hooks.
pub const WAITS: &str = "iii_waits";

const UNREACHABLE: &str = "iii's hooks could not be asked about this call, and one of them must \
agree to it. Try again in a moment.";

/// Where the chats of [`Closed`] are kept for the hook command.
pub fn closed_file(socket: &Path) -> PathBuf {
    socket.with_extension("hooks.json")
}

/// The Claude sessions with an iii hook that refuses when it fails, as the
/// harness last said.
pub struct Closed {
    file: PathBuf,
    sessions: Mutex<BTreeSet<String>>,
    /// The file misses the last change: the next call writes it again.
    unwritten: AtomicBool,
}

impl Closed {
    /// As an earlier worker left it. A file that cannot be read says nothing
    /// here: [`Closed::mend`] follows.
    pub fn load(socket: &Path) -> Self {
        let file = closed_file(socket);
        let kept = read(&file);
        let unwritten = AtomicBool::new(kept.is_err());
        let sessions = Mutex::new(kept.ok().flatten().unwrap_or_default());
        Self {
            file,
            sessions,
            unwritten,
        }
    }

    /// After a file that could not be read: any of the worker's Claude
    /// `sessions` may have such a hook, so all count as having one until the
    /// harness has answered for them.
    pub fn mend(&self, sessions: impl IntoIterator<Item = String>) {
        if !self.unwritten.load(Ordering::SeqCst) {
            return;
        }
        let mut closed = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        closed.extend(sessions);
        self.write(&closed);
    }

    pub fn contains(&self, claude: &str) -> bool {
        let sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        sessions.contains(claude)
    }

    /// Keep what the harness said of `claude`. Written before the call goes
    /// on, and only when it changes.
    fn set(&self, claude: &str, closed: bool) {
        let mut sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        let changed = if closed {
            sessions.insert(claude.to_string())
        } else {
            sessions.remove(claude)
        };
        if !changed && !self.unwritten.load(Ordering::SeqCst) {
            return;
        }
        self.write(&sessions);
    }

    fn write(&self, sessions: &BTreeSet<String>) {
        let text = serde_json::to_vec(sessions).unwrap_or_default();
        let written = crate::cli::rules::write_atomic_private(&self.file, &text);
        if let Err(error) = &written {
            tracing::warn!(%error, "the chats whose hooks must answer could not be kept for the hook command");
        }
        self.unwritten.store(written.is_err(), Ordering::SeqCst);
    }
}

/// The sessions in `file`; `None` when there is no file.
fn read(file: &Path) -> std::io::Result<Option<BTreeSet<String>>> {
    match std::fs::read(file) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// The hook command's own answer to the PreToolUse `event` while the worker
/// gives none: a refusal in a chat whose hooks must answer, or when the file
/// that says so cannot be read.
pub fn offline(file: &Path, event: &Value) -> Option<Value> {
    let claude = event["session_id"].as_str().unwrap_or_default();
    let refused = match read(file) {
        Ok(None) => false,
        Ok(Some(sessions)) => sessions.contains(claude),
        Err(_) => true,
    };
    (refused && asks_about(event)).then(|| refusal(UNREACHABLE))
}

/// Whether hooks are asked about the event's tool. Claude's question to the
/// person is no call to check, as iii's own is none.
fn asks_about(event: &Value) -> bool {
    event["tool_name"]
        .as_str()
        .is_some_and(|tool| tool != "AskUserQuestion")
}

fn refusal(reason: &str) -> Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        },
    })
}

pub fn refuses(answer: &Value) -> bool {
    answer["hookSpecificOutput"]["permissionDecision"] == "deny"
}

/// Why iii's hooks refuse the call, from the harness's answer.
fn refused(answer: &Value) -> Option<String> {
    (answer["decision"] == "deny").then(|| {
        let reason = answer["reason"].as_str().filter(|r| !r.trim().is_empty());
        reason.unwrap_or("Refused by a hook of iii.").to_string()
    })
}

/// What a hook can do in a Claude Code chat, for the harness's list. Nothing
/// while Claude Code's hooks do not reach this worker (`on`).
pub fn reach(on: bool) -> Value {
    if on {
        json!({ "pre_call": { "can": ["deny"] } })
    } else {
        json!({})
    }
}

impl Worker {
    /// The gate's whole answer for the PreToolUse `event` of the conversation
    /// `id`: the worker's own (a Stop, a removed rule), then iii's hooks. A
    /// refusal of either stands; a call that has to be asked for is still
    /// shown to the hooks, for the person may allow it.
    pub async fn gate_with_hooks(
        self: &Arc<Self>,
        id: &str,
        event: &Value,
        abort: Abort,
    ) -> Option<Value> {
        let own = self.gate(id, event);
        if !asks_about(event) || own.as_ref().is_some_and(refuses) {
            return own;
        }
        let refused = tokio::select! {
            refused = self.ask_iii_hooks(id, event, &abort) => refused,
            // Claude Code took the call back.
            () = abort.wait() => return None,
        };
        // Once more: the hooks took their time, and a Stop may have come. It
        // ends the turn; after a hook's refusal Claude goes on.
        let own = self.gate(id, event);
        match refused {
            Some(reason) if !own.as_ref().is_some_and(refuses) => Some(refusal(&reason)),
            _ => own,
        }
    }

    /// The gate's answer for an event of no conversation this worker knows:
    /// nobody can ask the hooks for it.
    pub fn gate_unknown(&self, event: &Value) -> Option<Value> {
        let claude = event["session_id"].as_str().unwrap_or_default();
        (self.closed.contains(claude) && asks_about(event)).then(|| refusal(UNREACHABLE))
    }

    /// Why the call is refused, if a hook refuses it or one that must agree
    /// cannot be asked.
    async fn ask_iii_hooks(
        self: &Arc<Self>,
        id: &str,
        event: &Value,
        abort: &Abort,
    ) -> Option<String> {
        let claude = event["session_id"].as_str().unwrap_or_default();
        let tool = event["tool_name"].as_str().unwrap_or_default();
        let call_id = event["tool_use_id"]
            .as_str()
            .or_else(|| event[crate::cli::hooks::REQUEST_ID].as_str());
        let mut request = json!({
            "session_id": id,
            "moment": "call_starting",
            "call": {
                "id": call_id.unwrap_or_default(),
                "function_id": tool_function_id(tool),
                "arguments": event["tool_input"],
            },
        });
        if let Some(agent) = event["agent_id"].as_str() {
            request["subagent"] = json!({ "id": agent });
            if let Some(name) = event["agent_type"].as_str() {
                request["subagent"]["name"] = json!(name);
            }
        }
        let timeout = if event[WAITS] == true {
            abort.wait_longer();
            REPORT_TIMEOUT
        } else {
            SHORT_REPORT_TIMEOUT
        };
        request["wait_ms"] = json!((timeout - ANSWER_MARGIN).as_millis() as u64);
        let asked = self.call(REPORT_FN, request, timeout.as_millis() as u64);
        // The engine first: the SDK keeps a call it was given for later, and
        // the hooks would be asked about one long decided.
        let answer = tokio::select! {
            biased;
            () = self.engine_away() => Err(anyhow::anyhow!("the engine is away")),
            answer = asked => answer,
        };
        match answer {
            Ok(answer) => {
                self.closed.set(claude, answer["must_answer"] == true);
                refused(&answer)
            }
            Err(error) if self.closed.contains(claude) => {
                tracing::warn!(session = %id, %tool, %error, "a call is refused: iii's hooks could not be asked");
                Some(UNREACHABLE.into())
            }
            // A harness older than this worker answers so every time.
            Err(error) => {
                tracing::debug!(session = %id, %tool, %error, "iii's hooks could not be asked; none of them must answer");
                None
            }
        }
    }

    /// Resolves while the engine is not connected. The SDK keeps a call until
    /// its timeout then, and every chat's tool calls would wait for it.
    async fn engine_away(&self) {
        #[cfg(test)]
        if self
            .calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some()
        {
            return std::future::pending().await;
        }
        while self.iii.get_connection_state() == IIIConnectionState::Connected {
            tokio::time::sleep(CONNECTED_EVERY).await;
        }
    }
}

#[cfg(test)]
#[path = "iii_hooks/tests.rs"]
mod tests;
