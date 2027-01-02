//! The answer to prompt says pi took it. Only agent_settled followed by an
//! idle get_state ends the turn. A command an extension handled itself and
//! a manual compact may have no agent events at all.

use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::Instant;

use super::bridge::{Bridge, Pending};
use super::events::{Events, error};

#[derive(Default)]
pub(super) struct Turn {
    events: Events,
    stopped: bool,
    settled: bool,
    compacting: bool,
    compacted: bool,
    checks: u8,
    held: Vec<(Value, Value)>,
}

fn command(prompt: &Value, steer: bool) -> Value {
    let blocks = prompt.as_array().into_iter().flatten();
    let message = blocks
        .clone()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let images: Vec<_> = blocks.filter(|b| b["type"] == "image").collect();
    if !steer
        && images.is_empty()
        && let Some(args) = message.trim_start().strip_prefix("/compact")
        && (args.is_empty() || args.starts_with(char::is_whitespace))
    {
        let mut call = json!({"type": "compact"});
        if !args.trim().is_empty() {
            call["customInstructions"] = json!(args.trim());
        }
        return call;
    }
    let mut call = json!({"type": "prompt", "message": message});
    if !images.is_empty() {
        call["images"] = json!(images);
    }
    if steer {
        call["streamingBehavior"] = json!("steer");
    }
    call
}

impl Bridge {
    pub(super) async fn stop(&mut self) {
        let Some(turn) = &mut self.turn else { return };
        if turn.stopped {
            return;
        }
        turn.stopped = true;
        let held = std::mem::take(&mut turn.held);
        self.invalidate();
        self.abort_at = Some(Instant::now() + Duration::from_secs(2));
        self.request(json!({"type": "clear_queue"}), Pending::Clear);
        if let Some(notice) = unread(held.iter().map(|(_, call)| &call["message"])) {
            self.update(notice).await;
        }
    }

    pub(super) async fn cleared(&mut self, data: &Value) {
        self.abort();
        let messages = ["steering", "followUp"]
            .into_iter()
            .filter_map(|key| data[key].as_array())
            .flatten();
        if let Some(notice) = unread(messages) {
            self.update(notice).await;
        }
    }

    pub(super) fn abort(&mut self) {
        if self.abort_at.take().is_some() {
            self.request(json!({"type": "abort"}), Pending::Abort);
            self.schedule();
        }
    }

    pub(super) fn prompt(&mut self, id: Value, prompt: &Value) {
        let first = self.turn.is_none();
        let call = command(prompt, !first);
        let compact = call["type"] == "compact";
        let turn = self.turn.get_or_insert_with(Turn::default);
        if turn.compacting {
            if turn.held.len() >= super::pipe::MAX_LINES {
                self.closed = Some(super::pipe::FULL);
                return;
            }
            turn.held.push((id, call));
            return;
        }
        // A state requested before this message can't say whether pi took it.
        self.invalidate();
        if first
            && call["images"].is_null()
            && let Some(message) = call["message"].as_str()
            && let Some((request, reply)) =
                super::commands::local(message, self.version.as_deref().unwrap_or_default())
        {
            return self.request(request, Pending::Local(id, reply));
        }
        self.request(call, Pending::Prompt { id, first, compact });
    }

    pub(super) async fn accepted(&mut self, id: Value, first: bool, compact: bool, event: &Value) {
        if event["success"] != true {
            let why = event["error"].as_str().unwrap_or("pi refused the message.");
            self.fail(id, why).await;
            if first {
                self.turn = None;
                self.withdraw().await;
            } else {
                self.schedule();
            }
            return;
        }
        self.answer(id, json!({})).await;
        self.update(json!({"sessionUpdate": "state_update", "state": "running"}))
            .await;
        let Some(turn) = &mut self.turn else { return };
        if (compact || event["data"]["disposition"] == "handled") && first {
            turn.settled = true;
        }
        if compact && !turn.compacted {
            turn.compacted = true;
            self.compaction(&Value::Null).await;
        }
        if compact
            && let Some(summary) = event["data"]["summary"].as_str().filter(|s| !s.is_empty())
        {
            self.update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":summary}})).await;
        }
        self.schedule();
    }

    pub(super) async fn event(&mut self, event: Value) {
        let kind = event["type"].as_str().unwrap_or_default();
        if kind == "extension_ui_request" {
            self.dialog(&event).await;
            return;
        }
        let Some(turn) = &mut self.turn else { return };
        match kind {
            "agent_start" => {
                turn.settled = false;
                turn.checks = 0;
                self.invalidate();
            }
            "agent_settled" => {
                turn.events.aborted |= event["aborted"] == true;
                turn.settled = true;
                self.schedule();
            }
            "compaction_start" => {
                turn.compacting = true;
                self.invalidate();
            }
            "compaction_end" => {
                turn.compacting = false;
                turn.compacted = true;
                let held = std::mem::take(&mut turn.held);
                self.compaction(&event).await;
                for (id, call) in held {
                    self.request(
                        call,
                        Pending::Prompt {
                            id,
                            first: false,
                            compact: false,
                        },
                    );
                }
                self.schedule();
            }
            _ => {
                let updates = turn.events.read(&event, self.models.window);
                if turn.events.overflow {
                    self.closed =
                        Some("pi left too many tools unfinished. The connection was closed.");
                    return;
                }
                for update in updates {
                    self.update(update).await;
                }
            }
        }
    }

    async fn compaction(&mut self, event: &Value) {
        let status = if event["aborted"] == true || event["errorMessage"].is_string() {
            "failed"
        } else {
            "completed"
        };
        let id = self.number().to_string();
        self.update(
            json!({"sessionUpdate": "compaction_update", "compactionId": id,
            "status": status, "error": event["errorMessage"]}),
        )
        .await;
    }

    fn invalidate(&mut self) {
        self.check_at = None;
        self.pending.retain(|_, p| !matches!(p, Pending::Idle));
    }

    fn schedule(&mut self) {
        let Some(turn) = &self.turn else { return };
        let waiting = self.pending.values().any(|p| match p {
            Pending::Idle => true,
            Pending::Prompt { .. } | Pending::Local(..) => !turn.stopped,
            _ => false,
        });
        if turn.settled && !turn.compacting && !waiting && self.abort_at.is_none() {
            self.check_at = Some(Instant::now() + Duration::from_millis(50));
        }
    }

    /// A lost reply must neither stall the chat nor let the next turn
    /// start on a process that might still be working.
    pub(super) fn check(&mut self) -> bool {
        self.invalidate();
        let Some(turn) = &mut self.turn else {
            return true;
        };
        if turn.checks == 3 {
            return false;
        }
        turn.checks += 1;
        self.request(json!({"type": "get_state"}), Pending::Idle);
        self.check_at = Some(Instant::now() + Duration::from_secs(2));
        true
    }

    pub(super) async fn idle(&mut self, ok: bool, state: &Value) {
        self.check_at = None;
        if !ok
            || !state["isStreaming"].is_boolean()
            || !state["isCompacting"].is_boolean()
            || !state["pendingMessageCount"].is_u64()
        {
            self.schedule();
            return;
        }
        if state["isStreaming"] == true
            || state["isCompacting"] == true
            || state["pendingMessageCount"].as_u64().unwrap_or_default() > 0
        {
            if let Some(turn) = &mut self.turn {
                turn.checks = 0;
            }
            self.check_at = Some(Instant::now() + Duration::from_millis(250));
            return;
        }
        let Some(turn) = self.turn.take() else { return };
        self.withdraw().await;
        if state["model"].is_object()
            && state["thinkingLevel"].is_string()
            && self.models.changed(state)
        {
            self.models.state(state);
            self.update(json!({"sessionUpdate": "config_option_update", "configOptions": self.models.options()})).await;
        }
        if let Some(usage) = turn.events.finish() {
            self.update(usage).await;
        }
        let mut end =
            json!({"sessionUpdate": "state_update", "state": "idle", "stopReason": "end_turn"});
        if turn.stopped || turn.events.aborted {
            end["stopReason"] = json!("cancelled");
        } else if let Some(why) = turn.events.failure {
            end["stopReason"] = json!("error");
            end["error"] = error(&why);
        }
        self.update(end).await;
    }

    pub(super) fn taking_questions(&self) -> bool {
        self.turn.as_ref().is_some_and(|t| !t.stopped)
    }
}

fn unread<'a>(messages: impl Iterator<Item = &'a Value>) -> Option<Value> {
    let mut texts = messages.filter_map(Value::as_str).peekable();
    texts.peek()?;
    let mut title = String::from("Stop cleared messages pi had not read");
    for text in texts {
        if title.chars().count() >= crate::elicitation::MAX_WHY_CHARS {
            break;
        }
        title.push_str(" — ");
        title.push_str(&crate::permission::single_line(
            text,
            crate::elicitation::MAX_WHY_CHARS,
        ));
    }
    Some(json!({"sessionUpdate":"notice","severity":"warning","title":title}))
}
