//! What a person would else only wait for: a request nobody answers, and a
//! message behind a long command.

use super::open::Open;
use crate::cli::sess::Turn;
use crate::cli::util::now_ms;
use crate::cli::worker::Worker;
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// How long Claude may say nothing while no tool runs. Its text comes in
/// pieces, so an answer on its way is heard long before.
pub(super) const SILENT: Duration = Duration::from_secs(10 * 60);

/// How long a command may go on once a message waits for it, as in T3 Code.
pub(super) const GRACE: Duration = Duration::from_secs(3);
/// Claude Code does not move one it does not list yet: 2.1.358 took four
/// seconds from the call. After this many times it is asked less often.
const TRIES: usize = 10;
const PAUSE: Duration = Duration::from_secs(1);
const LIMIT: Duration = Duration::from_secs(10);

/// The tools whose calls Claude Code can go on without.
pub(super) const MOVABLE: [&str; 4] = ["Bash", "PowerShell", "Agent", "Task"];

/// What Claude is told of a call that made room for a person's message.
pub(super) const SKIPPED: &str = "This call did not run because the user sent a message while it waited, so make it again if it still applies.";

impl Worker {
    /// Ends `turn` when nothing comes of it any more.
    pub(crate) async fn end_silent(self: &Arc<Self>, id: &str, open: &Open, turn: &Turn) {
        let long = SILENT.as_millis() as u64;
        let heard = self.with(id, |s| s.last_activity).unwrap_or(0);
        let silent = now_ms().saturating_sub(heard.max(turn.started_at)) >= long
            && open.silent_for() >= SILENT
            && open.calls().is_empty()
            && open.at_work()
            && !turn.stopping
            && self.running_subagents(id) == 0;
        if !silent {
            return;
        }
        tracing::warn!(session = %id, turn = %turn.id, "Claude said nothing for a long time: the turn ends");
        self.stop_link(id);
        let minutes = SILENT.as_secs() / 60;
        let why = format!(
            "Claude sent nothing for {minutes} minutes. The API, or a gateway in front of it, does not answer."
        );
        let report = json!({ "reason": why, "result_error": why });
        self.end_turn_of(id, Some(&turn.id), "failed", report, false)
            .await;
    }

    /// Says once in a turn that the provider refuses and Claude Code goes on
    /// trying.
    pub(super) async fn tell_again(self: &Arc<Self>, id: &str, attempt: u64, of: u64) {
        let of = match of {
            0 => String::new(),
            of => format!(" of {of}"),
        };
        let line = format!(
            "Claude's API does not take the request right now. Claude Code goes on trying (attempt {attempt}{of})."
        );
        self.notice(id, &line).await;
    }

    /// Moves the command Claude waits for to the background once a message sent
    /// into the turn has waited for it for a moment: Claude reads it then, and
    /// the command goes on.
    pub(crate) fn make_room(self: &Arc<Self>, id: &str, open: &Arc<Open>) {
        if open.making_room.swap(true, Ordering::SeqCst) {
            return;
        }
        let (me, id, open) = (self.clone(), id.to_string(), open.clone());
        tokio::spawn(async move {
            let mut waits: Option<(String, Instant)> = None;
            let mut asked = 0;
            while open.unread() && !open.ending() {
                let (call, ready) = open.blocker().unzip();
                if call.as_ref() != waits.as_ref().map(|(call, _)| call) {
                    waits = call.map(|call| (call, Instant::now()));
                    asked = 0;
                }
                if let Some((call, since)) = &waits
                    && (ready == Some(true) || since.elapsed() >= GRACE)
                {
                    let fields = Map::from_iter([("tool_use_id".to_string(), json!(call))]);
                    let answer = open.link.ask("background_tasks", fields, LIMIT).await;
                    if answer.is_ok_and(|answer| answer["backgrounded"] == true) {
                        tracing::info!(session = %id, "a command goes on in the background, for the message behind it");
                    }
                    asked += 1;
                }
                // One that waits for a yes can't be moved until it has it.
                let pause = if asked < TRIES { PAUSE } else { LIMIT };
                tokio::time::sleep(pause).await;
            }
            open.making_room.store(false, Ordering::SeqCst);
            // One sent just now found the flag still up.
            if open.unread() && !open.ending() {
                me.make_room(&id, &open);
            }
        });
    }

    /// The stream's gate can turn away a waiting call. Questions and plans
    /// still go to their cards, and every decision of the gate stands.
    pub(crate) fn steer_gate(
        &self,
        id: &str,
        event: &Value,
        arrived: Instant,
        answer: Option<&Value>,
    ) -> Option<Value> {
        if event["hook_event_name"] != "PreToolUse"
            || !event["agent_id"].is_null()
            || !event["parent_tool_use_id"].is_null()
            || answer.is_some_and(|a| a["hookSpecificOutput"]["permissionDecision"] == "deny")
        {
            return None;
        }
        let tool = event["tool_name"].as_str()?;
        let call = event["tool_use_id"].as_str()?;
        let open = self.links.get(id)?;
        if call.is_empty()
            || matches!(tool, "AskUserQuestion" | "EnterPlanMode" | "ExitPlanMode")
            || !open.skip(call, tool, arrived, answer.is_some())
        {
            return None;
        }
        Some(json!({ "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": SKIPPED,
        } }))
    }
}

/// Claude Code 2.1.358 puts its own words before the hook's reason. Require
/// both the hook's mark and the exact reason, also when replaying the file.
pub(crate) fn skipped(entry: &Value, block: &Value) -> bool {
    let decision = &entry["permissionDecision"];
    let lead = decision["hookFraming"]["lead"].as_str();
    let content = block["content"].as_str();
    entry["entrypoint"] == "sdk-cli"
        && entry["toolDenialKind"] == "permission-rule"
        && entry["toolDenialByPerson"] != true
        && decision["source"] == "hook"
        && decision["reasonCode"] == "hook:PreToolUse"
        && decision["decision"] == "reject"
        && block["is_error"] == true
        && lead
            .zip(content)
            .is_some_and(|(lead, content)| content.strip_prefix(lead) == Some(SKIPPED))
}
