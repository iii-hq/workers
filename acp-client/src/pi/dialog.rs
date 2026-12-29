//! Pi waits for extension dialogs on the same connection as the turn.

use serde_json::{Value, json};

use super::bridge::Bridge;

const MAX_QUESTIONS: usize = 16;

impl Bridge {
    pub(super) async fn dialog(&mut self, event: &Value) {
        let id = &event["id"];
        if self.questions.values().any(|open| open == id) {
            // Closing withdraws every open question, including this one.
            self.closed = Some("pi repeated an open question. The connection was closed.");
            return;
        }
        match event["method"].as_str() {
            Some("notify") => {
                self.update(json!({"sessionUpdate": "notice",
                "severity": event["notifyType"], "title": event["message"]}))
                    .await
            }
            Some("select")
                if self.taking_questions()
                    && id.is_string()
                    && event["title"].is_string()
                    && event["options"] == json!(["Allow", "Deny"]) =>
            {
                if self.questions.len() >= MAX_QUESTIONS {
                    self.closed =
                        Some("pi asked too many questions at once. The connection was closed.");
                    return;
                }
                let number = self.number();
                self.questions.insert(number, id.clone());
                let call = json!({"toolCallId": id, "kind": "other", "title": event["title"]});
                let params = json!({"sessionId": self.session, "subject": {"type": "tool_call", "toolCall": call},
                    "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                        {"optionId": "deny", "name": "Deny", "kind": "reject_once"}]});
                let request = json!({"jsonrpc": "2.0", "id": number,
                    "method": "session/request_permission", "params": params});
                self.acp.send(request).await;
            }
            Some("select" | "confirm" | "input" | "editor") => {
                self.send(json!({"type": "extension_ui_response", "id": id, "cancelled": true}));
            }
            _ => {}
        }
    }

    pub(super) fn choice(&mut self, number: &Value, outcome: &Value) {
        let Some(id) = number.as_u64().and_then(|n| self.questions.remove(&n)) else {
            return;
        };
        let yes = outcome["outcome"] == "selected"
            && outcome["optionId"] == "allow"
            && self.taking_questions();
        let value = if yes { "Allow" } else { "Deny" };
        self.send(json!({"type": "extension_ui_response", "id": id, "value": value}));
    }

    pub(super) async fn withdraw(&mut self) {
        for (number, id) in std::mem::take(&mut self.questions) {
            self.send(json!({"type": "extension_ui_response", "id": id, "cancelled": true}));
            self.acp
                .send(json!({"jsonrpc": "2.0", "method": "$/cancel_request",
                "params": {"requestId": number}}))
                .await;
        }
    }
}
