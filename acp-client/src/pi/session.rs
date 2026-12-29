//! The checks before agreeing to v2, then the options and commands
//! the worker gets at the start of a session.
use serde_json::{Value, json};

use super::bridge::{Bridge, Pending};

impl Bridge {
    pub(super) async fn initialize(&mut self, id: Value, state: &Value) {
        if self.version.is_none()
            || !state["isStreaming"].is_boolean()
            || !state["isCompacting"].is_boolean()
            || !state["pendingMessageCount"].is_u64()
            || state["sessionId"].as_str().is_none_or(str::is_empty)
            || (self.chat && !state["sessionFile"].is_string())
        {
            return self
                .fail(id, "Direct mode needs pi 1.12.0 or later with RPC support.")
                .await;
        }
        self.request(json!({"type": "get_available_models"}), Pending::Hello(id));
    }

    pub(super) async fn hello(&mut self, id: Value, data: &Value) {
        if let Err(why) = self.models.read(data) {
            return self.fail(id, why).await;
        }
        // An empty list means signed out. Accept the handshake so the
        // worker can still offer the terminal.
        let hello = json!({
            "protocolVersion": 2,
            "info": {"name": "pi-rpc", "title":"pi", "version": self.version},
            "capabilities":{"session":{"prompt":{"image":{}}}},
            "authMethods":[{"methodId":"login", "type":"terminal", "name":"Sign in to pi",
                "description":"Type /login in pi."}]
        });
        self.answer(id, hello).await;
    }

    pub(super) fn levels(&mut self, id: Value, data: &Value, opening: bool) {
        self.models.state(data);
        self.request(
            json!({"type": "get_available_thinking_levels"}),
            Pending::Levels(id, opening),
        );
    }

    pub(super) async fn opened(&mut self, id: Value, data: &Value) {
        let commands = super::commands::list(data);
        if !self.chat
            && let Some(size) = self.models.window
        {
            self.update(json!({"sessionUpdate": "usage_update", "size": size}))
                .await;
        }
        // The v2 reader delivers available_commands_update before the answer.
        self.answer(
            id,
            json!({"sessionId": self.session, "configOptions": self.models.options(),
                "availableCommands": commands}),
        )
        .await;
    }
}
