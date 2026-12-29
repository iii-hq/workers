//! The answer to prompt says pi took it. Only agent_settled followed by an
//! idle get_state ends the turn. A command an extension handled itself and
//! a manual compact may have no agent events at all.

use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::Instant;

use super::bridge::{Bridge, Pending, error};
use super::events::Events;

#[derive(Default)]
pub(super) struct Turn {
    events: Events,
    pub stopped: bool,
    settled: bool,
    compacting: bool,
    compacted: bool,
}

fn command(prompt: &Value, steer: bool) -> Value {
    let blocks = prompt.as_array().into_iter().flatten();
    let message = blocks.clone().filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n\n");
    let images: Vec<_> = blocks.filter(|b| b["type"] == "image").collect();
    if !steer && images.is_empty()
        && let Some(args) = message.strip_prefix("/compact")
        && (args.is_empty() || args.starts_with(char::is_whitespace)) {
        let mut call = json!({"type":"compact"});
        if !args.trim().is_empty() { call["customInstructions"] = json!(args.trim()); }
        return call;
    }
    let mut call = json!({"type":"prompt", "message":message});
    if !images.is_empty() { call["images"] = json!(images); }
    if steer { call["streamingBehavior"] = json!("steer"); }
    call
}

impl Bridge {
    pub(super) fn prompt(&mut self, id: Value, prompt: &Value) {
        let first = self.turn.is_none();
        let call = command(prompt, !first);
        let compact = call["type"] == "compact";
        self.turn.get_or_insert_with(Turn::default);
        // A state requested before this message can't say whether pi took it.
        self.invalidate();
        self.request(call, Pending::Prompt {id,first,compact});
    }

    pub(super) async fn accepted(&mut self, id:Value, first:bool, compact:bool, event:&Value) {
        if event["success"] != true {
            let why = event["error"].as_str().unwrap_or("pi refused the message.");
            self.fail(id,why).await;
            if first {
                self.turn = None;
                self.withdraw().await;
            } else {
                self.schedule();
            }
            return;
        }
        self.answer(id,json!({})).await;
        self.update(json!({"sessionUpdate":"state_update", "state":"running"})).await;
        let Some(turn) = &mut self.turn else { return };
        if compact && !turn.compacted {
            turn.compacted = true;
            self.compaction(&Value::Null).await;
        }
        if (compact || event["data"]["disposition"] == "handled") && first
            && let Some(turn) = &mut self.turn {
            turn.settled = true;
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
                self.compaction(&event).await;
                self.schedule();
            }
            _ => {
                for update in turn.events.read(&event, self.models.window) {
                    self.update(update).await;
                }
            }
        }
    }

    async fn compaction(&mut self, event: &Value) {
        let status = if event["aborted"] == true || event["errorMessage"].is_string() {
            "failed"
        } else { "completed" };
        let id = self.number().to_string();
        self.update(json!({"sessionUpdate":"compaction_update", "compactionId":id,
            "status":status, "error":event["errorMessage"]})).await;
    }

    pub(super) fn invalidate(&mut self) {
        self.check_at = None;
        self.pending.retain(|_, p| !matches!(p, Pending::Idle));
    }

    pub(super) fn schedule(&mut self) {
        let Some(turn) = &self.turn else { return };
        let waiting = self.pending.values().any(|p| matches!(p,Pending::Prompt{..} | Pending::Idle));
        if turn.settled && !turn.compacting && !waiting && self.abort_at.is_none() {
            self.check_at = Some(Instant::now() + Duration::from_millis(50));
        }
    }

    pub(super) fn check(&mut self) {
        self.check_at = None;
        self.request(json!({"type":"get_state"}), Pending::Idle);
    }

    pub(super) async fn idle(&mut self, ok:bool, state:&Value) {
        if !ok || state["isStreaming"] != false || state["isCompacting"] == true
            || state["pendingMessageCount"].as_u64().unwrap_or_default() > 0 {
            self.schedule();
            return;
        }
        let Some(turn) = self.turn.take() else { return };
        self.withdraw().await;
        if let Some(usage) = turn.events.finish() {
            self.update(usage).await;
        }
        let mut end = json!({"sessionUpdate":"state_update", "state":"idle", "stopReason":"end_turn"});
        if turn.stopped || turn.events.aborted {
            end["stopReason"] = json!("cancelled");
        } else if let Some(why) = turn.events.failure {
            end["stopReason"] = json!("error");
            end["error"] = error(&why);
        }
        self.update(end).await;
    }

    async fn dialog(&mut self, event:&Value) {
        let id = &event["id"];
        match event["method"].as_str() {
            Some("notify") => self.update(json!({"sessionUpdate":"notice",
                "severity":event["notifyType"], "title":event["message"]})).await,
            Some("select") if self.turn.as_ref().is_some_and(|t| !t.stopped)
                && id.is_string() && event["title"].is_string()
                && event["options"] == json!(["Allow","Deny"]) => {
                let number = self.number();
                self.questions.insert(number,id.clone());
                let call = json!({"toolCallId":id, "kind":"other", "title":event["title"]});
                let params = json!({"sessionId":self.session, "subject":{"type":"tool_call","toolCall":call},
                    "options":[{"optionId":"allow","name":"Allow","kind":"allow_once"},
                        {"optionId":"deny","name":"Deny","kind":"reject_once"}]});
                self.acp.send(json!({"jsonrpc":"2.0","id":number,"method":"session/request_permission",
                    "params":params})).await;
            }
            Some("select" | "confirm" | "input" | "editor") => {
                self.send(json!({"type":"extension_ui_response","id":id,"cancelled":true}));
            }
            _ => {}
        }
    }

    pub(super) fn choice(&mut self, number:&Value, outcome:&Value) {
        let Some(id) = number.as_u64().and_then(|n| self.questions.remove(&n)) else { return };
        let yes = outcome["outcome"] == "selected" && outcome["optionId"] == "allow"
            && self.turn.as_ref().is_some_and(|t| !t.stopped);
        let value = if yes { "Allow" } else { "Deny" };
        self.send(json!({"type":"extension_ui_response","id":id,"value":value}));
    }

    async fn withdraw(&mut self) {
        for (number,id) in std::mem::take(&mut self.questions) {
            self.send(json!({"type":"extension_ui_response","id":id,"cancelled":true}));
            self.acp.send(json!({"jsonrpc":"2.0","method":"$/cancel_request",
                "params":{"requestId":number}})).await;
        }
    }
}
