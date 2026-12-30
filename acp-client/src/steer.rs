//! The extra ways an ACP version 1 agent can take a message mid-turn.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::{Instant, timeout_at};

use crate::habits::Steer;
use crate::rpc::{RpcClient, RpcError};

impl Steer {
    pub(crate) fn waits_for_work(self) -> bool {
        matches!(self, Self::Prompt)
    }
}

type Answer = Result<Value, RpcError>;

struct Prompt {
    answer: Pin<Box<dyn Future<Output = Answer> + Send>>,
    /// Only fx may reject an already dispatched steer as too late.
    plain: Option<Value>,
}

/// The first prompt and any others still open, in order of sending.
#[derive(Default)]
pub(crate) struct Prompts(VecDeque<Prompt>);

impl Prompts {
    /// `method` is the prompt's, or that of Kiro's own `/compact`.
    pub(crate) fn start(&mut self, rpc: &RpcClient, method: &str, params: Value) {
        self.0.push_back(Prompt {
            answer: Box::pin(rpc.send_now(method, params)),
            plain: None,
        });
    }

    /// A steer must leave time to answer the harness before it queues the
    /// message. Kiro acknowledges it separately. A second prompt can stay
    /// open for the rest of the turn, so wait only for a quick rejection.
    pub(crate) async fn send(
        &mut self,
        how: Steer,
        rpc: &RpcClient,
        session: &str,
        prompt: Vec<Value>,
        deadline: Instant,
    ) -> Result<(), &'static str> {
        let until = deadline - Duration::from_millis(100);
        if until <= Instant::now() {
            return Err("too late to send the message");
        }
        if how == Steer::Kiro {
            let parts: Vec<_> = prompt.iter().filter_map(|b| b["text"].as_str()).collect();
            let params = json!({"sessionId": session, "message": parts.join("\n")});
            let queued = timeout_at(until, rpc.request("_session/steer", params)).await;
            return match queued {
                Ok(Ok(r))
                    if r["queued"] == true
                        && r["messageId"].as_str().is_some_and(|id| !id.is_empty()) =>
                {
                    Ok(())
                }
                _ => Err("the agent did not confirm the message"),
            };
        }
        let mut params = json!({"sessionId": session, "prompt": prompt});
        let plain = (how == Steer::Fx).then(|| params.clone());
        if plain.is_some() {
            params["_meta"] = json!({"fx": {"steer": true}});
        }
        let mut answer = Box::pin(rpc.send_now("session/prompt", params));
        let quick = Instant::now() + Duration::from_millis(200);
        match timeout_at(until.min(quick), &mut answer).await {
            Ok(Ok(r)) if r["stopReason"] != "refusal" => Ok(()),
            // Including fx's -32600: no row, no retry here. The harness queues it.
            Ok(_) => Err("the agent refused the message"),
            Err(_) => {
                self.0.push_back(Prompt { answer, plain });
                Ok(())
            }
        }
    }

    /// Each request is already on its way. Neither prompt's answer alone
    /// ends the turn. Keep the queue between polls of the turn's select.
    pub(crate) async fn answer(&mut self, rpc: &RpcClient, stopping: bool) -> Answer {
        while let Some(first) = self.0.front_mut() {
            // fx can leave a steer open after the first prompt answered.
            // On Stop, let the turn close the session and its sub-agents.
            if stopping && first.plain.is_some() {
                return Ok(json!({"stopReason": "cancelled"}));
            }
            let result = first.answer.as_mut().await;
            if !stopping
                && matches!(result, Err(RpcError::Remote { code: -32600, .. }))
                && let Some(params) = first.plain.take()
            {
                // The harness already has a yes. fx says the previous turn
                // ended without reading this message. Start it once, unmarked.
                first.answer = Box::pin(rpc.send_now("session/prompt", params));
                continue;
            }
            self.0.pop_front();
            if stopping || self.0.is_empty() || result.is_err() {
                return result;
            }
        }
        // ACP version 2 ends at its idle state.
        std::future::pending().await
    }
}

/// Kiro adds a note to streamed text once it reads a steer. Only withhold
/// what could still be a note. Give back an unfinished prefix at the end.
#[derive(Default)]
pub(crate) struct Notes {
    active: bool,
    pending: String,
}

impl Notes {
    pub(crate) fn queued(&mut self, how: Steer) {
        self.active = how == Steer::Kiro;
    }

    pub(crate) fn filter(&mut self, update: &mut Value) -> Option<Value> {
        match update["sessionUpdate"].as_str() {
            Some("session_info_update") => match update.pointer("/_meta/kiro/kind")?.as_str()? {
                "steering_injected" => self.active = true,
                "steering_cleared" => return self.finish(),
                _ => {}
            },
            Some("agent_message_chunk") if self.active && update["content"]["type"] == "text" => {
                let text = update["content"]["text"].as_str()?;
                let shown = self.visible(text);
                if shown.is_empty() {
                    *update = Value::Null;
                } else {
                    update["content"]["text"] = Value::String(shown);
                }
            }
            _ => {}
        }
        None
    }

    fn visible(&mut self, text: &str) -> String {
        const START: &str = "[STEERING steer-";
        self.pending.push_str(text);
        let mut rest = self.pending.as_str();
        let mut out = String::new();
        while let Some(i) = rest.find('[') {
            out.push_str(&rest[..i]);
            rest = &rest[i..];
            if START.starts_with(rest) {
                break;
            }
            if let Some(note) = rest.strip_prefix(START) {
                let Some((body, tail)) = note.split_once(']') else {
                    break;
                };
                if body
                    .split_once(':')
                    .is_some_and(|(id, _)| !id.is_empty() && !id.contains(char::is_whitespace))
                {
                    rest = tail;
                    continue;
                }
            }
            out.push('[');
            rest = &rest[1..];
        }
        if !rest.starts_with('[') {
            out.push_str(rest);
            rest = "";
        }
        self.pending = rest.to_string();
        out
    }

    pub(crate) fn finish(&mut self) -> Option<Value> {
        self.active = false;
        let text = std::mem::take(&mut self.pending);
        (!text.is_empty()).then(|| {
            json!({
                "sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_notes_disappear_at_every_chunk_boundary() {
        let words = "é[STEERING steer-42: use this]中[STEPS][STEERING steer-b: next]！[ST";
        for (at, _) in words.char_indices() {
            let mut notes = Notes::default();
            let (left, right) = words.split_at(at);
            let shown = notes.visible(left) + &notes.visible(right);
            let tail = notes.finish().unwrap();
            assert_eq!(
                shown + tail["content"]["text"].as_str().unwrap(),
                "é中[STEPS]！[ST"
            );
        }
    }

    #[test]
    fn clearing_the_steer_releases_unfinished_text_and_leaves_later_examples_alone() {
        let mut notes = Notes::default();
        notes.queued(Steer::Kiro);
        let mut chunk = json!({"sessionUpdate":"agent_message_chunk",
            "content":{"type":"text","text":"[STEERING steer-"}});
        notes.filter(&mut chunk);
        assert!(chunk.is_null());
        let mut cleared = json!({"sessionUpdate":"session_info_update",
            "_meta":{"kiro":{"kind":"steering_cleared"}}});
        let tail = notes.filter(&mut cleared).unwrap();
        assert_eq!(tail["content"]["text"], "[STEERING steer-");
        let mut example = json!({"sessionUpdate":"agent_message_chunk",
            "content":{"type":"text","text":"[STEERING steer-a: example]"}});
        notes.filter(&mut example);
        assert_eq!(example["content"]["text"], "[STEERING steer-a: example]");
    }
}
