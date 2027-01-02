//! What the worker can go on with after a card. No answer is kept: the process
//! that asked gets it, and ends with the worker. What is kept is which calls had
//! an answer, so that the transcript can say how they ended.

use crate::cli::sess::{Sess, Turn};
use crate::cli::turns::retry_message;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

const UNKNOWN: &str = "The worker restarted, and it is not clear whether the call ran that your card was about. So Claude does not go on by itself.";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Card {
    /// The call it is about.
    call: String,
    /// Claude Code may have the answer.
    answered: bool,
    /// Identifies this one exchange, even across a change of Chat turn.
    #[serde(skip)]
    request: String,
}

/// A request may arrive before the Chat has its turn for the last answer.
pub(super) fn asked(s: &mut Sess, request: &Value) -> Option<String> {
    let began = s.began.as_mut()?;
    let key = uuid::Uuid::new_v4().to_string();
    began.cards.push(Card {
        call: request["tool_use_id"].as_str().unwrap_or_default().into(),
        answered: false,
        request: key.clone(),
    });
    Some(key)
}

/// The answer to `key` is about to go to Claude Code. One that `cuts` the turn
/// short leaves nothing to go on with.
pub(super) fn answered(s: &mut Sess, key: &str, cuts: bool) {
    let Some(began) = &mut s.began else { return };
    if let Some(card) = began.cards.iter_mut().find(|c| c.request == key) {
        card.answered = true;
        if cuts {
            s.began = None;
        }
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
/// takes nothing, and one that is no answer ends what could go on.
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

/// Why the turn does not go on, when `last`, the end of the transcript, does not
/// say how each call with an answer ended. One without an answer never ran.
pub(super) fn refusal(cards: &[Card], last: &str) -> Option<&'static str> {
    let answered = cards.iter().filter(|card| card.answered);
    let mut unknown: HashSet<&str> = answered.map(|card| card.call.as_str()).collect();
    let mut failed = HashSet::new();
    for line in last.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if entry["isSidechain"] == true || entry["isMeta"] == true {
            continue;
        }
        if entry["type"] == "assistant" && entry["message"]["model"] != "<synthetic>" {
            // Claude went on after it, so it failed by itself.
            unknown.retain(|call| !failed.contains(*call));
        }
        if entry["type"] != "user" {
            continue;
        }
        for block in entry["message"]["content"].as_array().into_iter().flatten() {
            let Some(call) = block["tool_use_id"].as_str() else {
                continue;
            };
            if block["is_error"] == true && entry["toolDenialKind"].is_null() {
                // Perhaps cut in the middle as the worker ended.
                failed.insert(call.to_string());
            } else {
                unknown.remove(call);
            }
        }
    }
    (!unknown.is_empty()).then_some(UNKNOWN)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn card(s: &mut Sess, call: &str) -> String {
        asked(s, &json!({ "tool_use_id": call, "tool_name": "Bash" })).unwrap()
    }

    fn result(call: &str, error: bool) -> Value {
        json!({ "type": "user", "message": { "content": [
            { "type": "tool_result", "tool_use_id": call, "is_error": error }
        ] } })
    }

    fn refused(cards: &[Card], lines: &[Value]) -> bool {
        let lines: Vec<String> = lines.iter().map(Value::to_string).collect();
        refusal(cards, &lines.join("\n")).is_some()
    }

    #[tokio::test]
    async fn an_answer_counts_for_its_own_card_and_the_turn_that_follows_it() {
        let mut s = Sess::new("c1", "/");
        super::super::again::note(&mut s, "t0", None, &retry_message(), false);
        let key = card(&mut s, "one");
        ended(&mut s, &Turn::new("t0", 0), true);
        follow(&mut s, "t1", true);
        answered(&mut s, "another request", false);
        assert!(!s.began.as_ref().unwrap().cards[0].answered);
        answered(&mut s, &key, false);
        let began = s.began.as_ref().unwrap();
        assert_eq!(began.turn, "t1");
        assert!(began.cards[0].answered);
        ended(&mut s, &Turn::new("t1", 0), true);
        follow(&mut s, "unrelated", false);
        assert!(s.began.is_none());
    }

    #[tokio::test]
    async fn a_no_that_cuts_the_turn_short_leaves_nothing_to_go_on_with() {
        let mut s = Sess::new("c1", "/");
        super::super::again::note(&mut s, "t0", None, &retry_message(), false);
        let key = card(&mut s, "one");
        answered(&mut s, &key, true);
        assert!(s.began.is_none());
    }

    // Prevents: a call run a second time because nobody knew that it had run,
    // and a turn given up because a command it ran had failed.
    #[tokio::test]
    async fn a_turn_goes_on_only_when_the_call_has_a_known_end() {
        let mut s = Sess::new("c1", "/");
        super::super::again::note(&mut s, "t0", None, &retry_message(), false);
        let key = card(&mut s, "one");
        card(&mut s, "never answered");
        assert!(!refused(&s.began.as_ref().unwrap().cards, &[]));
        answered(&mut s, &key, false);
        let cards = &s.began.as_ref().unwrap().cards;
        let said = |model: &str| json!({ "type": "assistant", "message": { "model": model } });
        assert!(refused(cards, &[]));
        assert!(refused(cards, &[result("two", false)]));
        assert!(!refused(cards, &[result("one", false)]));
        assert!(refused(cards, &[result("one", true)]));
        assert!(refused(cards, &[result("one", true), said("<synthetic>")]));
        assert!(!refused(cards, &[result("one", true), said("m")]));
        let mut denied = result("one", true);
        denied["toolDenialKind"] = json!("user-rejected");
        assert!(!refused(cards, &[denied]));
    }
}
