//! Claude Code's dialogs as Chat question cards (through the hooks).

use std::sync::Arc;

use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::cli::config::{NS, PROVIDER};
use crate::cli::hooks::Abort;
use crate::cli::sess::{CardAnswer, Pending};
use crate::cli::turns::card_answer_json;
use crate::cli::util::{now_ms, sleep_ms};
use crate::cli::worker::Worker;

const ASK_FN: &str = "harness::ask";
const ASK_WAITING: &str = "Waiting for the person's answer.";
/// Question ids of folder-trust cards.
pub const TRUST_PREFIX: &str = "cc_trust_";

fn card_id(prefix: &str, id: Option<&str>) -> String {
    let raw = id
        .map(str::to_string)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let clean: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    format!("{prefix}_{clean}")
}

/// Whether `harness::ask::answer` handed the answer to this worker's hook.
/// The harness closes the card either way: when `<ns>::harness::answer`
/// failed or timed out, the entry it answers says `not_delivered`.
fn delivered(entry: &Value) -> bool {
    entry["outcome"] != "not_delivered"
}

impl Worker {
    pub fn withdraw_card(&self, id: &str, question: &str) {
        self.call_void(
            "harness::ask::withdraw",
            json!({ "session_id": id, "question_id": question }),
        );
    }

    /// Folder-trust cards an earlier worker left open: nothing waits for
    /// their answer any more (a hook's card is different: the hook asks again
    /// and the card is picked up). The next message asks again.
    pub async fn withdraw_stale_trust_cards(&self, id: &str) {
        let Ok(list) = self
            .call("harness::ask::list", json!({ "session_id": id }), 10_000)
            .await
        else {
            return;
        };
        for entry in list["entries"].as_array().into_iter().flatten() {
            if entry["state"] == "open"
                && let Some(question) = entry["question_id"].as_str()
                && question.starts_with(TRUST_PREFIX)
            {
                tracing::info!(%question, "withdrawing a folder-trust card left open");
                self.withdraw_card(id, question);
            }
        }
    }

    /// Registers `tx` for the answer to the card `question`, in place of an older waiter.
    fn await_card(
        &self,
        id: &str,
        question: &str,
        request: &Value,
        tx: oneshot::Sender<Option<CardAnswer>>,
    ) -> Option<()> {
        self.with(id, |s| {
            s.asks.retain(|(q, _)| q != question);
            s.asks.push((
                question.to_string(),
                Pending {
                    request: request.clone(),
                    tx: Some(tx),
                },
            ));
        })
    }

    /// Removes the waiter for the card `question`; false when it was gone
    /// (an answer took it, or the turn ended or the conversation went away
    /// and answered it).
    fn take_waiter(&self, id: &str, question: &str) -> bool {
        self.with(id, |s| {
            let at = s.asks.iter().position(|(q, _)| q == question)?;
            s.asks.remove(at);
            Some(())
        })
        .flatten()
        .is_some()
    }

    /// Hands an answer to the card `question`, once.
    fn settle(&self, id: &str, question: &str, answer: Option<CardAnswer>) -> bool {
        let tx = self
            .with(id, |s| {
                let at = s.asks.iter().position(|(q, _)| q == question)?;
                let (_, mut pending) = s.asks.remove(at);
                pending.tx.take()
            })
            .flatten();
        match tx {
            Some(tx) => {
                let _ = tx.send(answer);
                true
            }
            None => false,
        }
    }

    /// The Chat turn a card belongs to: the running one, or one opened for it
    /// (a question with no turn).
    async fn turn_for_card(self: &Arc<Self>, id: &str) -> Option<String> {
        if self.with(id, |s| s.turn.is_none()) == Some(true) {
            self.wake(id, "Claude Code has a question.").await;
        }
        for _ in 0..60 {
            if let Some(turn) = self.with(id, |s| s.turn_id()).flatten() {
                return Some(turn);
            }
            sleep_ms(250).await;
        }
        None
    }

    /// The card `question` when the harness still holds it open (the hook
    /// asks again after a worker restart).
    async fn card_still_open(&self, id: &str, question: &str) -> Option<Value> {
        let list = self
            .call("harness::ask::list", json!({ "session_id": id }), 10_000)
            .await
            .ok()?;
        list["entries"]
            .as_array()?
            .iter()
            .find(|e| e["question_id"] == question && e["state"] == "open")
            .cloned()
    }

    /// The card in the conversation. The Chat apps draw a question card from
    /// a `harness::ask` call and its result, whose `details` is the
    /// AskResponse `harness::ask::open` answered (`status: awaiting_answer`):
    /// the two entries acp-client writes, the result with the harness's entry
    /// id (`e_<turn>_<question>`).
    async fn write_card(
        &self,
        id: &str,
        turn: &str,
        question: &str,
        request: &Value,
        details: &Value,
    ) {
        let timestamp = now_ms();
        self.write(
            "session::append",
            json!({
                "session_id": id,
                "entry_id": format!("cc_ask_{question}"),
                "message": {
                    "role": "assistant",
                    "content": [{ "type": "function_call", "id": question, "function_id": ASK_FN, "arguments": request }],
                    "stop_reason": "function_call", "agent": NS, "provider": PROVIDER, "model": "claude-code", "timestamp": timestamp,
                },
                "origin": { "turn_id": turn },
            }),
        )
        .await;
        self.write(
            "session::append",
            json!({
                "session_id": id,
                "entry_id": format!("e_{turn}_{question}"),
                "message": {
                    "role": "function_result", "function_call_id": question, "function_id": ASK_FN,
                    "content": [{ "type": "text", "text": ASK_WAITING }], "details": details, "is_error": false,
                    "timestamp": timestamp,
                },
                "origin": { "turn_id": turn },
            }),
        )
        .await;
    }

    /// Opens a question card and waits for the person. Answers their answer,
    /// or None when there is no card (Claude Code then asks in the terminal)
    /// or the hook went away (Claude Code was interrupted).
    pub async fn open_card(
        self: &Arc<Self>,
        id: &str,
        question: &str,
        request: Value,
        abort: Abort,
    ) -> Option<CardAnswer> {
        let mut asking_turn: Option<String> = None;
        let (tx, rx) = oneshot::channel();
        if let Some(open) = self.card_still_open(id, question).await {
            self.await_card(id, question, &request, tx)?;
            tracing::info!(%question, "question card picked up again");
            // Its turn may still run (a worker from before this one kept it running).
            let current = self.with(id, |s| s.turn_id()).flatten();
            if current.is_some() && current.as_deref() == open["turn_id"].as_str() {
                asking_turn = current;
            }
        } else {
            let turn = self.turn_for_card(id).await?;
            if abort.aborted() {
                return None;
            }
            // Waiting before the card opens: other surfaces (the harness's
            // `on-ask`) show it at once, and an answer that finds no waiter
            // closes the card as not delivered, with the hook still waiting.
            // Not before `turn_for_card`: a waiting card holds back its wake.
            self.await_card(id, question, &request, tx)?;
            let details = match self
                .call(
                    "harness::ask::open",
                    json!({ "session_id": id, "turn_id": turn, "question_id": question, "request": request }),
                    10_000,
                )
                .await
            {
                Ok(details) => details,
                Err(error) => {
                    tracing::warn!(%error, "harness::ask::open failed");
                    // The open may still have reached the harness and the
                    // card been answered (`on_answer` took the waiter and
                    // said delivered): that answer goes to the hook, and
                    // Claude Code goes on in the turn that asked. A waiter
                    // still here had no answer.
                    if self.take_waiter(id, question) {
                        return None;
                    }
                    return rx.await.ok().flatten();
                }
            };
            // After the stream's entries, so the card follows the call that asked.
            let chain = self.with(id, |s| s.chain.clone())?;
            let (me, sid, tid, q, r) = (
                self.clone(),
                id.to_string(),
                turn.clone(),
                question.to_string(),
                request.clone(),
            );
            let _ = chain
                .push(Box::pin(async move {
                    me.write_card(&sid, &tid, &q, &r, &details).await
                }))
                .await;
            tracing::info!(%question, "question card open");
            asking_turn = Some(turn);
        }
        // The Android and Apple apps send a card's answer as the person's next
        // message, and show the card answered once the conversation's turn
        // moves past the one that asked. So the asking turn ends here (Claude
        // Code waits in the hook) and the answer arrives as a turn of its own.
        if let Some(turn) = &asking_turn
            && self.with(id, |s| s.turn_id()).flatten().as_deref() == Some(turn.as_str())
        {
            self.end_turn(id, "completed", json!({}), true).await;
        }
        tokio::select! {
            answer = rx => answer.ok().flatten(),
            _ = abort.wait() => {
                if self.settle(id, question, None) {
                    self.withdraw_card(id, question);
                }
                None
            }
        }
    }

    /// A message sent while a card waits is the card's answer: through
    /// `harness::ask::answer`, which settles the card and hands the answer to
    /// `<ns>::harness::answer` (and so to the hook).
    pub async fn answer_by_message(self: &Arc<Self>, id: &str, message: &Value) {
        let Some((question, request)) = self
            .with(id, |s| {
                s.asks.last().map(|(q, p)| (q.clone(), p.request.clone()))
            })
            .flatten()
        else {
            return;
        };
        // Picks read from the person's words; what was attached (or could
        // not be) reaches Claude Code in the free text, and the person in a notice.
        let text = self.message_text(id, message).await;
        let answers = Value::Array(crate::cli::ask::answers_with_attachments(
            &request,
            &text.words,
            &text.attached,
        ));
        let sent = self
            .call(
                "harness::ask::answer",
                json!({
                    "session_id": id, "question_id": question, "answers": answers,
                    "dismissed": false, "by": { "channel": "chat" },
                }),
                10_000,
            )
            .await;
        let delivered = match sent {
            Ok(entry) if !delivered(&entry) => {
                tracing::warn!(%question, "the card's answer was not delivered; answering the hook directly");
                false
            }
            Ok(_) => true,
            Err(error) => {
                tracing::warn!(%error, "harness::ask::answer failed; answering the hook directly");
                self.withdraw_card(id, &question);
                false
            }
        };
        // `settle` finds the hook only while it still waits, so an answer the
        // callback did hand over is not given twice.
        if !delivered {
            self.settle(
                id,
                &question,
                Some(CardAnswer {
                    answers,
                    answer_text: Some(text.prompt),
                    ..Default::default()
                }),
            );
        }
    }

    /// `<ns>::harness::answer`.
    pub async fn on_answer(self: &Arc<Self>, payload: Value) -> Value {
        let id = payload["session_id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let question = payload["question_id"].as_str().unwrap_or_default();
        let answer = CardAnswer {
            answers: if payload["answers"].is_null() {
                json!([])
            } else {
                payload["answers"].clone()
            },
            answer_text: payload["answer_text"].as_str().map(str::to_string),
            dismissed: payload["dismissed"] == true,
            cancelled: false,
        };
        if !self.settle(&id, question, Some(answer)) {
            return json!({ "delivered": false });
        }
        // Answered on the card itself (the web), with no turn running: Claude
        // Code goes on in a turn of its own.
        if self.with(&id, |s| s.turn.is_none()) == Some(true) {
            let me = self.clone();
            tokio::spawn(async move { me.wake(&id, "Answer sent from the card.").await });
        }
        json!({ "delivered": true })
    }

    /// A hook event from one of this worker's background sessions.
    pub async fn on_hook(self: &Arc<Self>, event: Value, abort: Abort) -> Option<Value> {
        let hook = event["hook_event_name"].as_str();
        // A prompt waits for this answer: the conversations are loaded
        // before the hook socket opens, and that is all it needs.
        if hook != Some("UserPromptSubmit") {
            self.wait_resumed().await;
        }
        let claude = event["session_id"].as_str()?;
        let id = self.conversation_of_claude(claude, event["cwd"].as_str())?;
        self.with(&id, |s| s.last_activity = now_ms());
        let tool = event["tool_name"].as_str();
        match (hook, tool) {
            (Some("UserPromptSubmit"), _) => {
                self.bg_prompt_context(&id, event["prompt"].as_str().unwrap_or_default())
            }
            (Some("PreToolUse"), Some("AskUserQuestion")) => {
                self.ask_questions(&id, &event, abort).await
            }
            (Some("PermissionRequest"), Some(t)) if t != "AskUserQuestion" => {
                self.ask_permission(&id, &event, abort).await
            }
            _ => None,
        }
    }

    /// AskUserQuestion: the questions as a card; the answer goes back as the tool's `answers`.
    async fn ask_questions(
        self: &Arc<Self>,
        id: &str,
        event: &Value,
        abort: Abort,
    ) -> Option<Value> {
        let input = if event["tool_input"].is_object() {
            event["tool_input"].clone()
        } else {
            json!({})
        };
        let card = crate::cli::ask::question_card(&input["questions"])?;
        let question = card_id(
            "cc_q",
            event["tool_use_id"]
                .as_str()
                .or_else(|| event[crate::cli::hooks::REQUEST_ID].as_str()),
        );
        let answer = self
            .open_card(id, &question, card.request.clone(), abort)
            .await?;
        if answer.cancelled || answer.dismissed {
            let reason = if answer.cancelled {
                "The turn ended before the person answered."
            } else {
                "The person dismissed the question in the Chat without answering."
            };
            return Some(json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": reason,
                },
            }));
        }
        let answers =
            crate::cli::ask::claude_answers(&input["questions"], &card, &card_answer_json(&answer));
        tracing::info!(count = answers.len(), "question card answered in the Chat");
        let mut updated = input.clone();
        updated["answers"] = Value::Object(answers);
        Some(json!({
            "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecision": "allow", "updatedInput": updated },
        }))
    }

    /// A permission the terminal would ask for: a security card, allow or deny.
    async fn ask_permission(
        self: &Arc<Self>,
        id: &str,
        event: &Value,
        abort: Abort,
    ) -> Option<Value> {
        let tool = event["tool_name"].as_str().unwrap_or("tool");
        let input = if event["tool_input"].is_object() {
            event["tool_input"].clone()
        } else {
            json!({})
        };
        let label = crate::cli::labels::describe_call(tool, &input, &self.label_ctx(id))
            .unwrap_or_else(|| tool.to_string());
        let question = card_id(
            "cc_p",
            event["tool_use_id"]
                .as_str()
                .or_else(|| event[crate::cli::hooks::REQUEST_ID].as_str()),
        );
        let answer = self
            .open_card(
                id,
                &question,
                crate::cli::ask::permission_card(&label, tool),
                abort,
            )
            .await?;
        let choice = if answer.cancelled {
            crate::cli::ask::PermissionChoice::Deny { message: None }
        } else {
            crate::cli::ask::permission_choice(&card_answer_json(&answer))
        };
        if !answer.cancelled {
            // Claude Code may not take it from the hook (`permit.rs`).
            let (me, id, question, tool, label, choice) = (
                self.clone(),
                id.to_string(),
                question.clone(),
                tool.to_string(),
                label.clone(),
                choice.clone(),
            );
            tokio::spawn(async move {
                me.relay_permission(&id, &question, &tool, &label, choice)
                    .await
            });
        }
        let decision = match choice {
            crate::cli::ask::PermissionChoice::Allow => json!({ "behavior": "allow" }),
            crate::cli::ask::PermissionChoice::Deny { message } => json!({
                "behavior": "deny",
                "message": message.unwrap_or_else(|| "The person denied this in the Chat.".into()),
            }),
        };
        tracing::info!(%tool, decision = %decision["behavior"], "permission answered in the Chat");
        Some(
            json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision } }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_ids_keep_only_safe_characters() {
        assert_eq!(card_id("cc_q", Some("toolu_01:AB/c")), "cc_q_toolu_01ABc");
        assert!(card_id("cc_p", None).starts_with("cc_p_"));
    }

    #[test]
    fn an_answer_the_harness_could_not_hand_over_is_not_delivered() {
        assert!(delivered(
            &json!({ "state": "answered", "outcome": "answered" })
        ));
        assert!(!delivered(
            &json!({ "state": "answered", "outcome": "not_delivered" })
        ));
    }
}
