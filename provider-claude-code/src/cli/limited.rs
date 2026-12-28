//! A conversation with limits (chat-harnesses Part 9, H53, H55): its iii
//! functions are the harness's to allow, ask about or refuse, by lists the
//! person's client sent with it. The harness keeps the lists and marks each
//! turn with `limited: true`; the conversation stays limited from its first
//! such turn on (`Sess::limited`, saved).
//!
//! - Claude Code runs it in the mode `default`, whatever mode or skip flag
//!   `harness.claude_args`, a settings file or the turn asks for: a command
//!   or a file change its own rules don't allow is a card.
//! - Every shell command goes to `harness::limits::check` before it runs,
//!   from the PreToolUse gate every call passes (`hooks.rs`). One that calls
//!   iii is allowed, asked about or refused as the harness says; any other
//!   stays with Claude Code's rules. A hook's allow does not lift a deny or
//!   an ask rule of the person's.
//! - With no answer (the worker or the harness away, or too slow), Claude
//!   Code asks about the command. An event the gate can't read is refused,
//!   and so is every call of a gate that cannot run at all, in a Claude Code
//!   that can do so ([`BLOCKS_SINCE`]).
//! - Its shell has this worker's engine as `III_URL`: without it the iii
//!   command line follows a `worker-compose.yaml` of the folder.
//! - A message no person wrote (a notification, another agent's) is a
//!   message, never a command of Claude Code's (`!ls`), as in a sub-agent
//!   (`delegated.rs`), nor an answer to a card, which it waits behind.
//! - The card of a command that calls iii has none of Claude Code's own
//!   "always" choices, since the gate would ask all the same; it has the
//!   harness's "Always allow this here" where the harness gives one.
//! - Claude Code that began before the limits restarts for them, and gets no
//!   message while it is too busy to (`turns.rs`).
//!
//! It does not hold a command that hides what it calls (a script, a
//! variable) and that the person's own Claude Code rules allow, nor what
//! their MCP servers do.

use serde_json::{Value, json};

use crate::cli::worker::Worker;

/// Claude Code has `onFailure` on a hook since this version: what a hook
/// that fails, or takes too long, does to the call. Before it, such a call
/// goes to Claude Code's own rules.
const BLOCKS_SINCE: [u32; 3] = [2, 1, 295];
/// The tools that run a shell command.
const SHELLS: [&str; 2] = ["Bash", "Monitor"];
const CHECK_FN: &str = "harness::limits::check";
const ALWAYS_FN: &str = "harness::limits::always";
/// How long the harness has for its answer: well inside the time the gate
/// waits for the worker's (`hooks.rs`).
const ANSWER_MS: u64 = 2_000;
const NO_ANSWER: &str = "iii could not say whether this conversation may run it.";
const UNREAD: &str =
    "iii could not read what this call would do, so this conversation does not run it.";

/// Why a limited turn does not start with the worker's hooks off.
pub const NO_GATE: &str = "its permission hooks are off, so nothing would hold this conversation to its limits. Restart the provider-claude-code worker, then send the message again.";
/// Why it does not start without an engine's address for its shell.
pub const NO_ENGINE: &str = "it is not told which iii engine it works for (harness.iii_cli is off, or the worker's engine address cannot be passed on), so nothing would hold this conversation to its limits.";
/// Why it does not start in a Claude Code of an unknown version.
pub const NO_VERSION: &str = "its version could not be read (`claude --version`), so nothing says that it would hold this conversation to its limits.";
/// Why it does not go into a Claude Code that began before the limits.
pub const BEGAN_BEFORE: &str = "it is still busy with work from before this conversation had limits. Wait for that to finish, or stop it, then send the message again.";

/// Whether the Claude Code `version` can refuse a call its gate failed on;
/// `None` for what is no version.
pub fn blocks(version: &str) -> Option<bool> {
    let numbers = version.split(['.', '-', '+']).map(|n| n.parse().ok());
    let numbers: Vec<u32> = numbers.take(3).collect::<Option<_>>()?;
    (numbers.len() == 3).then(|| numbers.as_slice() >= BLOCKS_SINCE.as_slice())
}

/// The settings of a limited conversation: the harness's own
/// (`hooks::settings`), never without permission questions, with a gate that
/// knows of the limits. `blocks`: [`blocks`] of the Claude Code that reads
/// them.
pub fn restrict(settings: &mut Value, blocks: bool) {
    crate::cli::delegated::restrict(settings);
    // The person's settings may turn hooks off; these come before theirs.
    settings["disableAllHooks"] = json!(false);
    let entries = settings["hooks"]["PreToolUse"].as_array_mut();
    let hooks = entries
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["hooks"].as_array_mut())
        .flatten();
    for hook in hooks {
        let Some(command) = hook["command"].as_str().filter(|c| c.ends_with(" --gate")) else {
            continue;
        };
        hook["command"] = json!(format!("{command} --limited"));
        if blocks {
            hook["onFailure"] = json!("block");
        }
    }
}

/// Whether no person wrote the message in `payload` (a turn's, or one sent
/// into a turn) of a conversation with limits. The harness says who did in
/// those alone.
pub fn by_no_person(payload: &Value, limited: bool) -> bool {
    (limited || payload["limited"] == true) && payload["person"] != true
}

/// The shell command a tool call runs, if it runs one; `Some(None)` when it
/// does not say which.
fn command_of(event: &Value) -> Option<Option<&str>> {
    let tool = event["tool_name"].as_str()?;
    let command = event["tool_input"]["command"].as_str();
    SHELLS.contains(&tool).then_some(command)
}

fn gate_output(decision: &str, reason: Option<&str>) -> Value {
    let mut output = json!({ "hookEventName": "PreToolUse", "permissionDecision": decision });
    if let Some(reason) = reason {
        output["permissionDecisionReason"] = json!(reason);
    }
    json!({ "hookSpecificOutput": output })
}

/// The gate's answer for a call of a limited conversation nobody could be
/// asked about: Claude Code asks about a shell command, and its own rules
/// judge the rest.
pub fn unanswered(event: &Value) -> Option<Value> {
    command_of(event).map(|_| gate_output("ask", Some(NO_ANSWER)))
}

/// The gate's answer for an event it can't read; None for one it can.
pub fn unread(event: &str) -> Option<Value> {
    let event: Option<Value> = serde_json::from_str(event).ok();
    let reads = event.is_some_and(|event| event["tool_name"].is_string());
    (!reads).then(refused)
}

/// The gate's answer when it can't tell what the call is.
pub fn refused() -> Value {
    gate_output("deny", Some(UNREAD))
}

/// The gate's answer to Claude Code from the harness's `said`; None where
/// Claude Code's own rules judge.
fn answer(said: &Value) -> Option<Value> {
    if said["calls_iii"] == false {
        return None;
    }
    let known = said["decision"]
        .as_str()
        .filter(|it| ["allow", "deny"].contains(it));
    let decision = known.unwrap_or("ask");
    Some(gate_output(decision, said["reason"].as_str()))
}

impl Worker {
    /// The turn's `limited` and `instructions`, for this conversation from
    /// now on. Answers whether anything changed (save the state).
    pub(crate) fn take_limits(&self, id: &str, payload: &Value) -> bool {
        let instructions = payload["instructions"].as_str();
        self.with(id, |s| {
            let before = (s.limited, s.instructions.clone());
            s.limited |= payload["limited"] == true;
            if let Some(text) = instructions {
                s.instructions = Some(text.to_string());
            }
            before != (s.limited, s.instructions.clone())
        }) == Some(true)
    }

    /// Why the message of a turn, or of one sent into a turn, is not typed in
    /// a conversation with limits: no person wrote it, and Claude Code would
    /// read a command. Not one it runs already (typed in its terminal).
    pub(crate) fn limited_refusal(&self, id: &str, payload: &Value) -> Option<String> {
        let entry = payload["user_entry_id"].as_str().unwrap_or_default();
        let (limited, runs) = self
            .with(id, |s| {
                let mut markers = s.external.iter();
                let runs = markers.any(|key| crate::cli::turns::marker_entry_id(key) == entry);
                (s.limited, runs)
            })
            .unwrap_or_default();
        if runs || !by_no_person(payload, limited) {
            return None;
        }
        let words = crate::cli::delegated::message_words(&payload["message"]);
        crate::cli::delegated::refusal_of(&words, "A message no person wrote")
    }

    /// Why nothing would hold a Claude Code that starts now to limits, if so.
    pub(crate) async fn limits_unheld(&self) -> Option<&'static str> {
        if !self.hooks_on.load(std::sync::atomic::Ordering::SeqCst) {
            return Some(NO_GATE);
        }
        if self.config.engine_url.is_none() {
            return Some(NO_ENGINE);
        }
        self.read_version().await;
        let version = self.version_known();
        version
            .and_then(|version| blocks(&version))
            .is_none()
            .then_some(NO_VERSION)
    }

    /// What the harness says of `command` in the conversation `id`; an ask
    /// when it does not say.
    async fn limits_say(&self, id: &str, command: Option<&str>) -> Value {
        let Some(command) = command else {
            return json!({ "calls_iii": true, "decision": "ask", "reason": NO_ANSWER });
        };
        let payload = json!({ "session_id": id, "command": command });
        match self.call(CHECK_FN, payload, ANSWER_MS).await {
            Ok(said) => said,
            Err(error) => {
                tracing::warn!(session = %id, %error, "the harness did not say what the conversation's limits allow; Claude Code asks");
                json!({ "calls_iii": true, "decision": "ask", "reason": NO_ANSWER })
            }
        }
    }

    /// The gate's answer for the call in `event`, once the removed rules gave
    /// `own` ([`Worker::gate`]): the stricter of that and what the limits of
    /// the conversation `id` say of its command.
    pub(crate) async fn limits_gate(
        &self,
        id: &str,
        event: &Value,
        own: Option<Value>,
    ) -> Option<Value> {
        if own.as_ref().is_some_and(|own| own["continue"] == false) {
            return own;
        }
        let Some(command) = command_of(event) else {
            return own;
        };
        let Some(owner) = self.limited_owner(id) else {
            // Claude Code says it has limits: the worker lost that.
            let lost = event[crate::cli::hooks::LIMITED] == true;
            return own.or_else(|| unanswered(event).filter(|_| lost));
        };
        let limits = answer(&self.limits_say(&owner, command).await);
        let denies = limits
            .as_ref()
            .is_some_and(|answer| answer["hookSpecificOutput"]["permissionDecision"] == "deny");
        if denies { limits } else { own.or(limits) }
    }

    /// The conversation whose limits hold `id` (a sub-agent's are its
    /// parent's), if it has any.
    fn limited_owner(&self, id: &str) -> Option<String> {
        let owner = self.rules_owner(id)?;
        (self.with(&owner, |s| s.limited) == Some(true)).then_some(owner)
    }

    /// What the harness says of the command a card is about to ask for, when
    /// it is one of iii's; None for any other call.
    pub(crate) async fn limits_of_card(&self, id: &str, event: &Value) -> Option<Value> {
        let command = command_of(event)?;
        let owner = self.limited_owner(id)?;
        let said = self.limits_say(&owner, command).await;
        (said["calls_iii"] != false).then_some(said)
    }

    /// The person chose the harness's "always" on the card of a command that
    /// it said `said` of.
    pub(crate) async fn allow_here(&self, id: &str, said: &Value) {
        let Some(id) = self.limited_owner(id) else {
            return;
        };
        let payload = json!({
            "session_id": id, "function_id": said["function_id"], "namespace": said["namespace"],
        });
        if let Err(error) = self.call(ALWAYS_FN, payload, 10_000).await {
            tracing::warn!(session = %id, %error, "the harness did not keep what the person always allows here; it asks again next time");
        }
    }
}

#[cfg(test)]
#[path = "limited/tests.rs"]
mod tests;
