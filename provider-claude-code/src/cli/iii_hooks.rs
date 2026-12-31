//! iii's hooks for Claude Code's tool calls. Claude Code asks the PreToolUse
//! gate (`hooks.rs`) before a tool call runs; the worker asks the harness there
//! (`harness::hook::report`), which asks whoever observes
//! `harness::hook::on-pre-call` for Claude Code's chats.
//!
//! A hook refuses a call, and does nothing else: Claude Code's own rules, mode
//! and cards decide on every call no hook refuses. A hook that wants the call
//! changed refuses it.
//!
//! Claude Code runs a call whose hook gave no answer. So what the harness last
//! said of each chat is kept ([`Known`]), also in a file the hook command
//! reads by itself. While nobody can ask, a call goes on only where the
//! harness said that no hook has to agree; in any other of iii's chats it is
//! refused, also in one the harness has not answered for yet. Such a call first
//! waits for a harness that restarts ([`BACK`]).
//!
//! Where a hook had to agree and none has to any more, the person is asked, on
//! Claude Code's own permission card, whether the call goes on without it, or
//! the whole chat does. Until they say so, the chat stays one that needs it.
//!
//! A call that ended is told to the harness too, once its result is in Claude
//! Code's transcript, while the chat's turn says that a hook hears of it
//! ([`Worker::tell_ended`]). Nothing waits for that.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_sdk::runtime::IIIConnectionState;
use serde_json::{Value, json};

use crate::cli::chat::{CallError, tool_function_id};
use crate::cli::hooks::Abort;
use crate::cli::worker::Worker;

const REPORT_FN: &str = "harness::hook::report";
/// A function every harness has that runs other agents' chats, and registers
/// after [`REPORT_FN`]: while the engine lists it, the harness is there.
const LATER_FN: &str = "harness::ask::open";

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

/// How long a harness that is there gets for the rest of its functions: after
/// a lost connection they come back in any order.
const REST: Duration = Duration::from_millis(250);
/// How long a call waits for a harness that is away, where a hook has to agree
/// or may have to: it restarts in about 16 seconds.
const BACK: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 30_000 });
/// How long it gets to be complete again.
const HOOKS_BACK: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 5_000 });
/// How often it is asked again.
const AGAIN: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 500 });
/// How long the engine may take to say whether it has a function.
const LISTED_MS: u64 = 1_000;
/// How long the harness may take to hear of a call that ended.
const TOLD_MS: u64 = 5_000;
/// How often a waiting gate looks whether the engine is still there.
const CONNECTED_EVERY: Duration = Duration::from_millis(250);

/// The key a gate's event carries when its command can wait for hooks.
pub const WAITS: &str = "iii_waits";
/// The key with the iii session id its session was started with.
pub const CHAT: &str = "iii_chat";

const UNREACHABLE: &str = "iii's hooks could not be asked about this call, and one of them must \
agree to it. Try again in a moment.";
const UNKNOWN: &str = "iii's hooks could not be asked about this call, and it is not known yet \
whether one of them must agree to it. Try again in a moment.";
/// What the card says where the hook that had to agree is gone.
pub const GONE: &str = "A hook of iii had to agree to this chat's calls and isn't there any more.";
const ASKED_NEXT: &str = "Try again: the person is asked whether to go on without it.";

/// Where [`Known`] is kept for the hook command.
pub fn known_file(socket: &Path) -> PathBuf {
    socket.with_extension("hooks.json")
}

/// Of each chat, by its iii session id: whether a hook of iii has to agree to
/// its calls, one that refuses when it fails, as the harness last said. A chat
/// that is missing is one the harness has not answered for.
pub struct Known {
    file: PathBuf,
    chats: Mutex<BTreeMap<String, bool>>,
    /// The file misses the last change: the next call writes it again.
    unwritten: AtomicBool,
}

impl Known {
    /// As an earlier worker left it. Of a file that cannot be read nothing is
    /// known.
    pub fn load(socket: &Path) -> Self {
        let file = known_file(socket);
        let kept = read(&file);
        let unwritten = AtomicBool::new(kept.is_err());
        let chats = Mutex::new(kept.unwrap_or_default());
        Self {
            file,
            chats,
            unwritten,
        }
    }

    /// Why a call of `chat` is refused while nobody can ask.
    fn refuses(&self, chat: &str) -> Option<&'static str> {
        let chats = self.chats.lock().unwrap_or_else(|p| p.into_inner());
        unasked(&chats, chat)
    }

    /// Keep what the harness said of `chat`. Written before the call goes on,
    /// and only when it changes.
    pub(crate) fn set(&self, chat: &str, must_agree: bool) {
        let mut chats = self.chats.lock().unwrap_or_else(|p| p.into_inner());
        let changed = chats.insert(chat.to_string(), must_agree) != Some(must_agree);
        if changed || self.unwritten.load(Ordering::SeqCst) {
            self.write(&chats);
        }
    }

    /// Drop the chats that `stays` does not name: gone, with every session of
    /// theirs.
    pub fn retain(&self, stays: impl Fn(&str) -> bool) {
        let mut chats = self.chats.lock().unwrap_or_else(|p| p.into_inner());
        let before = chats.len();
        chats.retain(|chat, _| stays(chat));
        if chats.len() != before {
            self.write(&chats);
        }
    }

    fn write(&self, chats: &BTreeMap<String, bool>) {
        let text = serde_json::to_vec(chats).unwrap_or_default();
        let written = crate::cli::rules::write_atomic_private(&self.file, &text);
        if let Err(error) = &written {
            tracing::warn!(%error, "what the harness said of the chats' hooks could not be kept for the hook command");
            // What stands there may let a chat go on that has to ask by now.
            let _ = std::fs::remove_file(&self.file);
        }
        self.unwritten.store(written.is_err(), Ordering::SeqCst);
    }
}

/// Whether `error` says that the harness is not there, or went away meanwhile.
fn away(error: &anyhow::Error) -> bool {
    (error.downcast_ref::<CallError>()).is_some_and(|error| !error.answered)
}

fn unasked(chats: &BTreeMap<String, bool>, chat: &str) -> Option<&'static str> {
    match chats.get(chat) {
        Some(false) => None,
        Some(true) => Some(UNREACHABLE),
        None => Some(UNKNOWN),
    }
}

/// The chats in `file`; none when there is no file.
fn read(file: &Path) -> std::io::Result<BTreeMap<String, bool>> {
    match std::fs::read(file) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(error) => Err(error),
    }
}

/// The hook command's own answer to the PreToolUse `event` of `chat` while the
/// worker gives none. Only the worker's settings have this gate, so a session
/// that does not say its chat is one of iii's too, on the file they all shared
/// before: nothing is known of it.
pub fn offline(file: &Path, chat: Option<&str>, event: &Value) -> Option<Value> {
    if !asks_about(event) {
        return None;
    }
    unasked(&read(file).unwrap_or_default(), chat.unwrap_or_default()).map(refusal)
}

/// Whether hooks are asked about the event's tool. Claude's question to the
/// person is no call to check, as iii's own is none.
fn asks_about(event: &Value) -> bool {
    event["tool_name"]
        .as_str()
        .is_some_and(|tool| tool != "AskUserQuestion")
}

fn refusal(reason: &str) -> Value {
    decided("deny", reason)
}

fn decided(decision: &str, reason: &str) -> Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": decision,
            "permissionDecisionReason": reason,
        },
    })
}

pub fn refuses(answer: &Value) -> bool {
    answer["hookSpecificOutput"]["permissionDecision"] == "deny"
}

/// What iii's hooks come to for a call.
#[derive(Debug, PartialEq)]
enum Said {
    GoesOn,
    Refused(String),
    /// None refuses it, and one that had to agree is gone: the person decides.
    Gone,
}

/// A call at the gate, where a hook has to agree.
#[derive(Debug, Clone)]
pub struct Gated {
    tool: String,
    input: Value,
    agent: Option<String>,
    /// The hooks let it go on; else the one that had to agree was gone.
    agreed: bool,
}

/// What the hooks said of a call Claude Code asks permission for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Heard {
    /// They let it go on, or none has to agree.
    Yes,
    /// Not known: this worker was not there, or Claude Code changed the call.
    Unsure,
    /// The hook that has to agree was gone.
    Missing,
}

/// The card's choice to go on without the hook for the rest of the chat.
pub fn without_it() -> Value {
    json!({
        "id": "without_hook", "label": "Go on without the hook", "kind": "allow_always",
        "scope": "session",
        "rule": {
            "text": "without the hook",
            "plain": "This chat's later calls too, until a hook has to agree again",
        },
    })
}

/// Why iii's hooks refuse the call, from the harness's answer.
fn refused(answer: &Value) -> Option<String> {
    (answer["decision"] == "deny").then(|| {
        let reason = answer["reason"].as_str().filter(|r| !r.trim().is_empty());
        reason.unwrap_or("Refused by a hook of iii.").to_string()
    })
}

/// What a hook can do in a Claude Code chat, for the harness's list. It refuses
/// nothing while Claude Code's hooks do not reach this worker (`on`).
pub fn reach(on: bool) -> Value {
    if on {
        json!({ "pre_call": { "can": ["deny"] }, "post_call": { "can": [] } })
    } else {
        // Read from the transcript, with none of Claude Code's own hooks.
        json!({ "post_call": { "can": [] } })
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
        let waits = event[WAITS] == true;
        if waits {
            abort.wait_longer();
        }
        let said = tokio::select! {
            said = self.ask_iii_hooks(id, event, waits, waits) => said,
            // Claude Code took the call back.
            () = abort.wait() => return None,
        };
        // Once more: the hooks took their time, and a Stop may have come. It
        // ends the turn; after a hook's refusal Claude goes on.
        let own = self.gate(id, event);
        self.note_gated(id, event, &said);
        match said {
            Said::Gone if !own.as_ref().is_some_and(refuses) => Some(decided("ask", GONE)),
            Said::Refused(reason) if !own.as_ref().is_some_and(refuses) => {
                if let Some(call) = event["tool_use_id"].as_str() {
                    self.with(id, |s| s.refused.insert(call.to_string()));
                }
                Some(refusal(&reason))
            }
            _ => own,
        }
    }

    /// Keeps whether a hook hears of the chat's calls that end, as the turn
    /// `payload` says (`reports`). Whether that changed.
    pub(crate) fn take_reports(&self, id: &str, payload: &Value) -> bool {
        let named = payload["reports"].as_array();
        let hears = named.is_some_and(|moments| moments.contains(&json!("call_ended")));
        self.with(id, |s| {
            std::mem::replace(&mut s.hears_ended, hears) != hears
        }) == Some(true)
    }

    /// Keeps what the call `call` of the conversation `id`, a chat or its
    /// sub-agent, was made with, for whoever hears of its end.
    pub(crate) fn note_input(&self, id: &str, call: &str, input: &Value) {
        self.with(&self.asks_in(id), |s| {
            if s.hears_ended {
                s.inputs.insert(call.to_string(), input.clone());
            }
        });
    }

    /// Tells iii's hooks that the call `call` of the conversation `id` ended
    /// with `content`, as the Chat shows it. Not of one a hook refused, which
    /// never ran, nor of Claude's question to the person. One that ran while
    /// the worker started again comes without its arguments.
    pub(crate) fn tell_ended(
        self: &Arc<Self>,
        id: &str,
        call: &str,
        function_id: &str,
        content: &Value,
        is_error: bool,
    ) {
        let chat = self.asks_in(id);
        let heard = self.with(&chat, |s| {
            let input = s.inputs.remove(&call.to_string());
            (s.hears_ended && !s.refused.contains(&call.to_string()))
                .then(|| input.unwrap_or_else(|| json!({})))
        });
        let Some(arguments) = heard.flatten() else {
            return;
        };
        if function_id == tool_function_id("AskUserQuestion") {
            return;
        }
        let mut request = json!({
            "session_id": chat,
            "moment": "call_ended",
            "call": { "id": call, "function_id": function_id, "arguments": arguments },
            "result": { "content": content, "is_error": is_error },
        });
        if let Some(agent) = self.with(id, |s| s.agent_id.clone()).flatten() {
            request["subagent"] = json!({ "id": agent });
        }
        let me = self.clone();
        tokio::spawn(async move {
            if let Err(error) = me.call(REPORT_FN, request, TOLD_MS).await {
                tracing::warn!(session = %chat, %error, "iii's hooks did not hear of a call that ended");
            }
        });
    }

    /// The conversation a gate's `event` is of: the one it says itself
    /// ([`CHAT`]), if this worker follows it. Its session may have another id by
    /// now (`/clear`, `/resume` in the terminal), which could be another
    /// conversation's, or be taken for a copy on its way in the same folder.
    pub fn conversation_of_gate(self: &Arc<Self>, event: &Value) -> Option<String> {
        let chat = event[CHAT].as_str()?;
        let (main, copy) = self.with(chat, |s| (s.parent.is_none(), s.copy_pending))?;
        if main && copy {
            // Its first event names the copy's session.
            let claude = event["session_id"].as_str().unwrap_or_default();
            self.conversation_of_claude(claude, event["cwd"].as_str());
        }
        main.then(|| chat.to_string())
    }

    /// The gate's answer for an event of no conversation this worker knows:
    /// nobody can ask the hooks for it. As the hook command's own
    /// ([`offline`]), also for a session that does not say its chat.
    pub fn gate_unknown(&self, event: &Value) -> Option<Value> {
        if !asks_about(event) {
            return None;
        }
        let chat = event[CHAT].as_str().unwrap_or_default();
        self.known.refuses(chat).map(refusal)
    }

    /// Keeps what the hooks `said` of the call in `event`, where one has to
    /// agree: Claude Code may ask permission for it later, when the hook is
    /// back, or another call was judged since.
    fn note_gated(&self, id: &str, event: &Value, said: &Said) {
        let call = event["tool_use_id"].as_str();
        let call = call.or_else(|| event[crate::cli::hooks::REQUEST_ID].as_str());
        let agreed = match said {
            Said::Gone => false,
            Said::GoesOn if self.known.refuses(id) == Some(UNREACHABLE) => true,
            Said::GoesOn | Said::Refused(_) => return,
        };
        let gated = Gated {
            tool: event["tool_name"].as_str().unwrap_or_default().into(),
            input: event["tool_input"].clone(),
            agent: event["agent_id"].as_str().map(str::to_string),
            agreed,
        };
        let call = call.unwrap_or_default().to_string();
        self.with(id, |s| s.gated.insert(call, gated));
    }

    /// What the hooks said of the call the PermissionRequest `event` is about.
    /// It doesn't name its call: of equal ones the worst counts, and a call
    /// Claude Code changed since is measured by its tool's others.
    pub(crate) fn heard(&self, id: &str, event: &Value) -> Heard {
        let chat = self.asks_in(id);
        if self.known.refuses(&chat) != Some(UNREACHABLE) {
            return Heard::Yes;
        }
        let heard = self.with(&chat, |s| {
            let calls = s.gated.newest(usize::MAX).into_iter();
            let of_tool = calls.map(|(_, gated)| gated).filter(|gated| {
                event["tool_name"] == gated.tool.as_str()
                    && event["agent_id"].as_str() == gated.agent.as_deref()
            });
            let (equal, others): (Vec<_>, Vec<_>) =
                of_tool.partition(|gated| gated.input == event["tool_input"]);
            let missing = |calls: &[&Gated]| calls.iter().any(|gated| !gated.agreed);
            if equal.is_empty() {
                match missing(&others) {
                    true => Heard::Missing,
                    false => Heard::Unsure,
                }
            } else if missing(&equal) {
                Heard::Missing
            } else {
                Heard::Yes
            }
        });
        heard.unwrap_or(Heard::Unsure)
    }

    /// The person, or a rule of theirs, lets the call in `event` go on, of
    /// which the hooks had not said so (`heard`): they are asked again, and one
    /// that is back decides after all. `stays`: the rest of the chat goes on
    /// without it too. Why the call is refused, if it is.
    pub(crate) async fn hooks_after_yes(
        self: &Arc<Self>,
        id: &str,
        event: &Value,
        heard: Heard,
        stays: bool,
    ) -> Option<String> {
        if heard == Heard::Yes {
            return None;
        }
        let chat = self.asks_in(id);
        match self.ask_iii_hooks(&chat, event, true, false).await {
            Said::Refused(reason) => Some(reason),
            // The card did not say that the hook is gone.
            Said::Gone if heard == Heard::Unsure => Some(format!("{GONE} {ASKED_NEXT}")),
            Said::Gone => {
                if stays {
                    self.known.set(&chat, false);
                }
                None
            }
            Said::GoesOn => None,
        }
    }

    /// What the hooks say of the call in `event`. It is refused, too, when
    /// nobody can be asked and the harness has not said that none has to agree.
    /// `long`: its hook command can wait for hooks that think. `waits`: also
    /// for a harness, or a hook, that may just be starting again.
    async fn ask_iii_hooks(
        self: &Arc<Self>,
        id: &str,
        event: &Value,
        long: bool,
        waits: bool,
    ) -> Said {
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
        let timeout = if long {
            REPORT_TIMEOUT
        } else {
            SHORT_REPORT_TIMEOUT
        };
        // The engine first: the SDK keeps a call it was given for later, and
        // the hooks would be asked about one long decided.
        let now = Instant::now();
        let last = self.known.refuses(id);
        // Where no hook has to agree, nobody waits for a harness that restarts.
        let waits = waits && last.is_some();
        let back_by = if waits { now + BACK } else { now };
        let agreed = last == Some(UNREACHABLE);
        let report = self.report(request, now + timeout, back_by, waits && agreed);
        let answer = tokio::select! {
            biased;
            () = self.engine_away() => Err(anyhow::anyhow!("the engine is away")),
            answer = tokio::time::timeout(timeout, report) => {
                answer.unwrap_or_else(|_| Err(anyhow::anyhow!("no answer in time")))
            }
        };
        match answer {
            Ok(Some(answer)) => {
                let must_agree = answer["must_answer"] == true;
                let gone = agreed && !must_agree;
                if !gone {
                    self.known.set(id, must_agree);
                }
                match refused(&answer) {
                    Some(reason) => Said::Refused(reason),
                    None if gone => Said::Gone,
                    None => Said::GoesOn,
                }
            }
            // It knows no hooks for other agents' chats, also none that had to
            // agree before. Not kept: the next one may.
            Ok(None) if agreed => Said::Gone,
            Ok(None) => Said::GoesOn,
            Err(error) => {
                let why = self.known.refuses(id);
                tracing::warn!(session = %id, %tool, %error, refused = why.is_some(), "iii's hooks could not be asked about a call");
                why.map_or(Said::GoesOn, |why| Said::Refused(why.to_string()))
            }
        }
    }

    /// What the harness says of the call in `request`; `None` from a harness
    /// that runs and is older than the question. The engine says "not found"
    /// of a harness that is stopped, or still starting, just as well.
    /// While it is away it is asked again until `back_by`. Where a hook had to
    /// agree (`agreed`) and it names none now, a moment longer: it may just be
    /// back, and the hook not yet.
    async fn report(
        &self,
        request: Value,
        until: Instant,
        back_by: Instant,
        agreed: bool,
    ) -> anyhow::Result<Option<Value>> {
        let mut hooks_by = None;
        loop {
            let said = self.report_once(&request, until).await;
            let again = match &said {
                Err(error) if away(error) => Instant::now() + AGAIN < back_by,
                Ok(Some(answer))
                    if agreed && answer["must_answer"] != true && answer["decision"] != "deny" =>
                {
                    let by = *hooks_by.get_or_insert_with(|| Instant::now() + HOOKS_BACK);
                    Instant::now() + AGAIN < by
                }
                _ => false,
            };
            if !again {
                return said;
            }
            tokio::time::sleep(AGAIN).await;
        }
    }

    async fn report_once(&self, request: &Value, until: Instant) -> anyhow::Result<Option<Value>> {
        // Each time with what is left: the harness has to answer before the
        // worker stops waiting, or its answer is lost.
        let ask = || {
            let left = until.saturating_duration_since(Instant::now());
            let mut request = request.clone();
            request["wait_ms"] = json!(left.saturating_sub(ANSWER_MARGIN).as_millis() as u64);
            self.call(REPORT_FN, request, left.as_millis() as u64)
        };
        let error = match ask().await {
            Ok(answer) => return Ok(Some(answer)),
            Err(error) => error,
        };
        if !error
            .downcast_ref::<CallError>()
            .is_some_and(CallError::not_found)
        {
            return Err(error);
        }
        if self.harness_listed().await.is_err() {
            return Err(error);
        }
        tokio::time::sleep(REST).await;
        match ask().await {
            Ok(answer) => Ok(Some(answer)),
            Err(error)
                if error
                    .downcast_ref::<CallError>()
                    .is_some_and(CallError::not_found) =>
            {
                // Gone in between? Then it says nothing of its age.
                match self.harness_listed().await {
                    Ok(_) => Ok(None),
                    Err(_) => Err(error),
                }
            }
            Err(error) => Err(error),
        }
    }

    /// Whether the engine has this namespace's harness now; another one's says
    /// nothing of it.
    async fn harness_listed(&self) -> anyhow::Result<Value> {
        let namespace = self.iii.namespace().unwrap_or_else(|| "default".into());
        let listed = json!({ "function_id": LATER_FN, "namespace": namespace });
        self.call("engine::functions::info", listed, LISTED_MS)
            .await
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
