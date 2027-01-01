//! What the worker can continue after a card. No answer is saved. The old
//! process gets it under its request id, and only the transcript can say
//! whether that call finished.

use crate::cli::sess::{Sess, Turn};
use crate::cli::turns::retry_message;
use crate::cli::util::now_ms;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

/// Give a restart as long as Claude Code can sit idle. Older work waits for
/// the person to decide whether it still matters.
const AFTER_CARD_MS: u64 = super::unused::UNUSED.as_millis() as u64;

const UNKNOWN: &str =
    "Claude Code could not tell whether the call ran, so the Chat did not try it again.";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Card {
    id: String,
    input: [u8; 32],
    pub(super) answered: Option<u64>,
    /// Identifies this one exchange, even across a change of Chat turn.
    #[serde(skip)]
    request: String,
}

fn fingerprint(tool: &Value, input: &Value) -> [u8; 32] {
    Sha256::digest(format!("[{tool},{input}]")).into()
}

/// A request may arrive before the Chat has its turn for the last answer.
pub(super) fn asked(s: &mut Sess, request: &Value) -> Option<String> {
    let began = s.began.as_mut()?;
    let key = uuid::Uuid::new_v4().to_string();
    began.cards.push(Card {
        id: request["tool_use_id"].as_str().unwrap_or_default().into(),
        input: fingerprint(&request["tool_name"], &request["input"]),
        answered: None,
        request: key.clone(),
    });
    Some(key)
}

pub(super) fn sent(s: &mut Sess, key: &str) {
    let Some(began) = &mut s.began else { return };
    if let Some(card) = began.cards.iter_mut().find(|c| c.request == key) {
        card.answered = Some(now_ms());
    }
}

/// Only a turn that sent a message can pass its work on. Between turns
/// nothing is saved, even if the person answered on the card already.
pub(crate) fn ended(s: &mut Sess, turn: &Turn, keep_cards: bool) {
    s.began = s.began.take().filter(|b| {
        keep_cards
            && !turn.stopping
            && !turn.slash
            && !b.command
            && !b.again
            && b.turn == turn.id
            && !b.cards.is_empty()
    });
    if let Some(began) = &mut s.began {
        began.between = true;
        began.message = retry_message();
        began.prepared = None;
        began.entry = None;
        began.want = Default::default();
        began.lines.clear();
        began.unsent = false;
    }
}

/// A reply by message or the notice for a direct answer. An unrelated turn
/// takes nothing, and a card still waiting has no answer to save.
pub(crate) fn follow(s: &mut Sess, turn: &str, answer: bool) {
    if let Some(began) = &mut s.began
        && began.between
    {
        if answer {
            began.turn = turn.into();
            began.between = false;
        } else {
            s.began = None;
        }
    }
}

/// A result must follow the exact call, and no later call may still be
/// outstanding. A partial transcript, including a missing start, proves nothing.
pub(super) fn refusal(cards: &[Card], last: &str, now: u64) -> Option<&'static str> {
    if cards.is_empty() {
        return None;
    }
    let mut found = HashSet::new();
    let mut pending = HashSet::new();
    for line in last.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            if !found.is_empty() && !line.trim().is_empty() {
                return Some(UNKNOWN);
            }
            continue;
        };
        if entry["isSidechain"] == true || entry["isMeta"] == true {
            continue;
        }
        for block in entry["message"]["content"].as_array().into_iter().flatten() {
            match block["type"].as_str() {
                Some("tool_use") if entry["type"] == "assistant" => {
                    let id = block["id"].as_str().unwrap_or_default();
                    if let Some(card) = cards.iter().find(|c| c.id == id) {
                        if id.is_empty()
                            || !found.insert(card.id.as_str())
                            || fingerprint(&block["name"], &block["input"]) != card.input
                        {
                            return Some(UNKNOWN);
                        }
                    }
                    if !found.is_empty() {
                        pending.insert(id.to_string());
                    }
                }
                Some("tool_result") if entry["type"] == "user" => {
                    if let Some(id) = block["tool_use_id"].as_str()
                        && pending.remove(id)
                        && block["is_error"] == true
                        && entry["toolDenialKind"].is_null()
                    {
                        // A tool interrupted partway may have changed something.
                        return Some(UNKNOWN);
                    }
                }
                _ => {}
            }
        }
    }
    if found.len() != cards.len() || !pending.is_empty() {
        return Some(UNKNOWN);
    }
    let fresh = |card: &Card| {
        card.answered
            .and_then(|at| now.checked_sub(at))
            .is_some_and(|age| age <= AFTER_CARD_MS)
    };
    (!cards.iter().all(fresh)).then_some("The card answer is too old to continue automatically.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn the_call_its_arguments_and_the_turn_must_match() {
        let mut s = Sess::new("c1", "/");
        let turn = Turn::new("t0", 0);
        super::super::again::note(&mut s, "t0", None, &retry_message(), false);
        let request = json!({"tool_use_id":"one", "tool_name":"Bash", "input":{"command":"ls"}});
        let key = asked(&mut s, &request).unwrap();
        ended(&mut s, &turn, true);
        follow(&mut s, "t1", true);
        sent(&mut s, "another request");
        assert!(s.began.as_ref().unwrap().cards[0].answered.is_none());
        sent(&mut s, &key);
        let began = s.began.as_ref().unwrap();
        assert_eq!(began.turn, "t1");
        let now = now_ms();
        let lines = |id: &str, command: &str| {
            let call = json!({"type":"assistant","message":{"content":[{
                "type":"tool_use","id":id,"name":"Bash","input":{"command":command}
            }]}});
            let result = json!({"type":"user","message":{"content":[{
                "type":"tool_result","tool_use_id":id
            }]}});
            format!("{call}\n{result}")
        };
        assert_eq!(refusal(&began.cards, &lines("one", "ls"), now), None);
        assert_eq!(
            refusal(&began.cards, &lines("two", "ls"), now),
            Some(UNKNOWN)
        );
        assert_eq!(
            refusal(&began.cards, &lines("one", "pwd"), now),
            Some(UNKNOWN)
        );
        ended(&mut s, &Turn::new("t1", now), true);
        follow(&mut s, "unrelated", false);
        assert!(s.began.is_none());
    }

    #[test]
    fn an_old_answer_does_not_start_a_turn() {
        let card = Card {
            id: "one".into(),
            input: fingerprint(&json!("Bash"), &json!({})),
            answered: Some(1),
            request: String::new(),
        };
        let lines = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"one","name":"Bash","input":{}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"one"}]}}"#;
        let cards = &[card];
        assert_eq!(refusal(cards, lines, AFTER_CARD_MS + 1), None);
        assert!(refusal(cards, lines, AFTER_CARD_MS + 2).is_some());
        assert!(refusal(cards, lines, 0).is_some());
    }
}
