//! Which chats wait for a person, as the harness and the approval gate say.
//!
//! A chat's status is for display: it can say nothing while a question is
//! open. So a pass that deletes asks for the questions and the held calls
//! themselves: for all of them when it starts, and for a chat and those above
//! it before the chat is written. When an answer fails or is not clear, the
//! pass ends there.
//!
//! What an answer cannot tell:
//!
//! - The harness says how many questions it could not read. The approval gate
//!   does not: a held call it cannot read is missing from its list. The status
//!   `working`, which a held call gives its chat, usually keeps the chat then.
//! - Neither knows what was lost from its store.

use std::collections::HashSet;

use async_trait::async_trait;
use serde_json::{Value, json};

use super::returned_values;
use crate::store::Connected;
use crate::types::{AgentMessage, ContentBlock, SessionEntry};

/// Every question card, closed ones too.
const ASKS_FN: &str = "harness::ask::list";
const ASKS_PER_PAGE: u64 = 200;
/// The cards of one chat that were closed, the newest 32. It also has those
/// from before the harness kept the list above.
const SETTLEMENTS_FN: &str = "harness::ask::settlements";
/// Every call held for an approval.
const HOLDS_FN: &str = "approval::list-pending";
const HOLDS_PER_PAGE: u64 = 500;
/// More pages than any store has; a list that does not end is no answer.
const MAX_PAGES: usize = 1_000;

/// The status in the result of a `harness::ask` that shows a card.
const AWAITING: &str = "awaiting_answer";

/// What a pass has to ask others, so that tests need no engine.
#[async_trait]
pub trait Others: Send + Sync {
    /// What is stored for the setting now, or why that is not known.
    async fn setting(&self) -> Result<Value, String>;

    /// The function's answer, or why there is none.
    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, String>;

    /// Asked right before a file is replaced.
    fn connected(&self) -> Connected {
        std::sync::Arc::new(|| true)
    }
}

/// What waited for a person when it was read.
#[derive(Debug, Default)]
pub struct Waiting {
    sessions: HashSet<String>,
    /// The cards nobody has to answer any more: session and question id.
    closed: HashSet<(String, String)>,
}

impl Waiting {
    /// Both lists, whole and unfiltered. `Err` says who could not tell.
    ///
    /// A worker that is not installed looks the same as one that restarts:
    /// the function is not there. So both are needed for a pass.
    pub async fn read(others: &dyn Others) -> Result<Self, String> {
        let mut waiting = Self::default();
        waiting.add_lists(others, &json!({})).await?;
        Ok(waiting)
    }

    /// What both lists have of `session_ids`.
    pub async fn read_for(others: &dyn Others, session_ids: &[&str]) -> Result<Self, String> {
        let mut waiting = Self::default();
        for session_id in session_ids {
            let filter = json!({ "session_id": session_id });
            waiting.add_lists(others, &filter).await?;
        }
        Ok(waiting)
    }

    async fn add_lists(&mut self, others: &dyn Others, filter: &Value) -> Result<(), String> {
        for page in pages(others, ASKS_FN, filter, ASKS_PER_PAGE, "cursor").await? {
            // It counts every chat's, whatever the filter: one that cannot be
            // read could be this chat's.
            match page.get("unreadable").and_then(Value::as_u64) {
                Some(0) => {}
                Some(count) => {
                    return Err(format!("{ASKS_FN} could not read {count} of its questions"));
                }
                None => {
                    return Err(format!(
                        "{ASKS_FN} does not say whether it read every question: \
                         the harness is too old"
                    ));
                }
            }
            for ask in rows(&page, ASKS_FN, "entries")? {
                self.add_ask(ask)?;
            }
        }
        for page in pages(others, HOLDS_FN, filter, HOLDS_PER_PAGE, "next_cursor").await? {
            for hold in rows(&page, HOLDS_FN, "pending")? {
                self.sessions.insert(text(hold, HOLDS_FN, "session_id")?);
            }
        }
        Ok(())
    }

    fn add_ask(&mut self, ask: &Value) -> Result<(), String> {
        let session_id = text(ask, ASKS_FN, "session_id")?;
        let question_id = text(ask, ASKS_FN, "question_id")?;
        let closed = match text(ask, ASKS_FN, "state")?.as_str() {
            "dismissed" | "withdrawn" => true,
            // The answer may still be on its way to the agent, or be lost.
            "answered" => match ask.get("relay") {
                None | Some(Value::Null) => true,
                Some(relay) => relay["state"] == "applied",
            },
            // Open, expired, answering, or a state this version does not know.
            _ => false,
        };
        if closed {
            self.closed.insert((session_id, question_id));
        } else {
            self.sessions.insert(session_id);
        }
        Ok(())
    }

    /// Whether the chat has an open question or a held call.
    pub fn has(&self, session_id: &str) -> bool {
        self.sessions.contains(session_id)
    }

    /// Whether the list has the card, as closed.
    pub fn is_closed(&self, session_id: &str, question_id: &str) -> bool {
        self.closed
            .contains(&(session_id.to_string(), question_id.to_string()))
    }
}

/// The cards of one chat that were settled without an entry in the list.
pub async fn settled_cards(
    others: &dyn Others,
    session_id: &str,
) -> Result<HashSet<String>, String> {
    let reply = others
        .call(SETTLEMENTS_FN, json!({ "session_id": session_id }))
        .await
        .map_err(|e| format!("{SETTLEMENTS_FN}: {e}"))?;
    rows(&reply, SETTLEMENTS_FN, "settlements")?
        .iter()
        .map(|settlement| text(settlement, SETTLEMENTS_FN, "question_id"))
        .collect()
}

/// The question id of the card that `entry` shows, whatever became of it.
pub fn question_card(entry: &SessionEntry) -> Option<String> {
    let SessionEntry::Message { message, .. } = entry else {
        return None;
    };
    let AgentMessage::FunctionResult {
        function_call_id,
        function_id,
        content,
        details,
        ..
    } = &**message
    else {
        return None;
    };
    let in_text = |block: &ContentBlock| matches!(block, ContentBlock::Text { text } if text.contains(AWAITING));
    if !details.as_str().contains(AWAITING) && !content.iter().any(in_text) {
        return None;
    }
    // An agent can call it through a function of its own, so the id alone does
    // not tell.
    let returned = returned_values(content, details).unwrap_or_default();
    let card = returned.iter().find(|value| value["status"] == AWAITING);
    if card.is_none() && function_id != "harness::ask" {
        return None;
    }
    let question_id = card.and_then(|card| card["question_id"].as_str());
    Some(question_id.unwrap_or(function_call_id).to_string())
}

/// Every page of what `filter` selects of a list, following the reply's `next`
/// field.
async fn pages(
    others: &dyn Others,
    function_id: &str,
    filter: &Value,
    limit: u64,
    next: &str,
) -> Result<Vec<Value>, String> {
    let mut pages = Vec::new();
    let mut cursor = Value::Null;
    for _ in 0..MAX_PAGES {
        let mut payload = filter.clone();
        payload["limit"] = json!(limit);
        if !cursor.is_null() {
            payload["cursor"] = cursor.clone();
        }
        let page = others
            .call(function_id, payload)
            .await
            .map_err(|e| format!("{function_id}: {e}"))?;
        let after = page.get(next).cloned().unwrap_or_default();
        pages.push(page);
        if after.is_null() {
            return Ok(pages);
        }
        if after == cursor {
            break;
        }
        cursor = after;
    }
    Err(format!("{function_id} gave a list that does not end"))
}

fn rows<'a>(reply: &'a Value, function_id: &str, field: &str) -> Result<&'a [Value], String> {
    reply
        .get(field)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| format!("{function_id} answered without `{field}`"))
}

fn text(row: &Value, function_id: &str, field: &str) -> Result<String, String> {
    row.get(field)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("{function_id} has a row without `{field}`"))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// Answers each function with the page its cursor names, by position.
    struct Lists {
        asks: Vec<Value>,
        holds: Vec<Value>,
        settlements: Value,
        /// The function and the session id of each call.
        asked_for: Mutex<Vec<(String, Value)>>,
    }

    impl Default for Lists {
        fn default() -> Self {
            Self {
                asks: vec![json!({ "entries": [], "unreadable": 0 })],
                holds: vec![json!({ "pending": [] })],
                settlements: json!({ "settlements": [] }),
                asked_for: Mutex::default(),
            }
        }
    }

    #[async_trait]
    impl Others for Lists {
        async fn setting(&self) -> Result<Value, String> {
            Err("not asked here".into())
        }

        async fn call(&self, function_id: &str, payload: Value) -> Result<Value, String> {
            self.asked_for
                .lock()
                .unwrap()
                .push((function_id.to_string(), payload["session_id"].clone()));
            let pages = match function_id {
                ASKS_FN => &self.asks,
                HOLDS_FN => &self.holds,
                _ => return Ok(self.settlements.clone()),
            };
            let page = payload["cursor"]
                .as_str()
                .map_or(Ok(0), str::parse::<usize>);
            pages
                .get(page.expect("a cursor given out here"))
                .cloned()
                .ok_or_else(|| "remote error (function_not_found): no such function".into())
        }
    }

    fn ask(state: &str, relay: Value) -> Value {
        json!({ "session_id": "s", "question_id": "q", "state": state, "relay": relay })
    }

    fn asks(rows: Value) -> Lists {
        Lists {
            asks: vec![json!({ "entries": rows, "unreadable": 0 })],
            ..Lists::default()
        }
    }

    #[tokio::test]
    async fn a_chat_waits_until_its_question_is_closed() {
        for (state, relay, waits) in [
            ("open", Value::Null, true),
            ("expired", Value::Null, true),
            ("answering", Value::Null, true),
            ("a_later_state", Value::Null, true),
            ("answered", json!({ "state": "applying" }), true),
            ("answered", json!({ "state": "failed" }), true),
            ("answered", json!({ "state": "a_later_state" }), true),
            ("answered", json!({ "state": "applied" }), false),
            ("answered", Value::Null, false),
            ("dismissed", Value::Null, false),
            ("withdrawn", Value::Null, false),
        ] {
            let lists = asks(json!([ask(state, relay.clone())]));
            let waiting = Waiting::read(&lists).await.unwrap();
            assert_eq!(waiting.has("s"), waits, "{state} {relay}");
            assert_eq!(waiting.is_closed("s", "q"), !waits, "{state} {relay}");
            assert!(!waiting.has("other") && !waiting.is_closed("s", "other"));
        }
    }

    #[tokio::test]
    async fn every_page_of_both_lists_is_read() {
        let hold = |session_id: &str| json!([{ "session_id": session_id }]);
        let lists = Lists {
            asks: vec![
                json!({ "entries": [], "unreadable": 0, "cursor": "1" }),
                json!({ "entries": [ask("open", Value::Null)], "unreadable": 0 }),
            ],
            holds: vec![
                json!({ "pending": hold("s_1"), "next_cursor": "1" }),
                json!({ "pending": hold("s_2"), "next_cursor": null }),
            ],
            ..Lists::default()
        };
        let waiting = Waiting::read(&lists).await.unwrap();
        for session_id in ["s", "s_1", "s_2"] {
            assert!(waiting.has(session_id), "{session_id}");
        }
    }

    /// Prevents: a last look that leaves out the chats above, or reads every
    /// chat's questions for each chat.
    #[tokio::test]
    async fn a_last_look_asks_for_each_chat_by_its_id() {
        let lists = Lists::default();
        Waiting::read(&lists).await.unwrap();
        Waiting::read_for(&lists, &["s", "p"]).await.unwrap();
        let asked = |function_id: &str, session_id: Value| (function_id.to_string(), session_id);
        assert_eq!(
            *lists.asked_for.lock().unwrap(),
            [
                asked(ASKS_FN, Value::Null),
                asked(HOLDS_FN, Value::Null),
                asked(ASKS_FN, json!("s")),
                asked(HOLDS_FN, json!("s")),
                asked(ASKS_FN, json!("p")),
                asked(HOLDS_FN, json!("p")),
            ]
        );
        // Another chat's question that cannot be read counts here too.
        let lists = Lists {
            asks: vec![json!({ "entries": [], "unreadable": 1 })],
            ..Lists::default()
        };
        assert!(Waiting::read_for(&lists, &["s"]).await.is_err());
    }

    /// Prevents: a list that is not whole passing for one without questions.
    #[tokio::test]
    async fn an_answer_that_is_not_clear_is_none() {
        let page = |page: Value| Lists {
            asks: vec![page],
            ..Lists::default()
        };
        let holds = |holds: Vec<Value>| Lists {
            holds,
            ..Lists::default()
        };
        for (lists, why) in [
            (page(json!({ "entries": [] })), "too old"),
            (page(json!({ "entries": [], "unreadable": 2 })), "read 2"),
            (page(json!({ "unreadable": 0 })), "without `entries`"),
            (asks(json!([{ "state": "open" }])), "without `session_id`"),
            (holds(vec![json!({})]), "without `pending`"),
            (holds(vec![json!({ "pending": [{}] })]), "`session_id`"),
            // The harness or the gate is not there, also from the second page.
            (
                page(json!({ "entries": [], "unreadable": 0, "cursor": "9" })),
                "not_found",
            ),
            (holds(Vec::new()), "not_found"),
            (
                page(json!({ "entries": [], "unreadable": 0, "cursor": "0" })),
                "not end",
            ),
        ] {
            let refused = Waiting::read(&lists).await.unwrap_err();
            assert!(refused.contains(why), "{refused}");
        }
    }

    #[tokio::test]
    async fn settled_cards_are_named() {
        let lists = Lists {
            settlements: json!({ "settlements": [{ "question_id": "q", "outcome": "answered" }] }),
            ..Lists::default()
        };
        let settled = settled_cards(&lists, "s").await.unwrap();
        assert_eq!(settled, HashSet::from(["q".to_string()]));
        let lists = Lists {
            settlements: Value::Null,
            ..Lists::default()
        };
        assert!(settled_cards(&lists, "s").await.is_err());
    }

    #[test]
    fn a_card_is_found_in_the_details_and_in_the_text() {
        let card = |function_id: &str, text: &str, details: Value| {
            let entry = json!({ "kind": "message", "id": "e", "parent_id": null, "timestamp": 0,
                "message": { "role": "function_result", "function_call_id": "call",
                    "function_id": function_id, "content": [{ "type": "text", "text": text }],
                    "details": details, "is_error": false, "timestamp": 0 } });
            question_card(&serde_json::from_value(entry).expect("an entry"))
        };
        let shown = json!({ "status": "awaiting_answer", "question_id": "q" });
        let found = |id: &str| Some(id.to_string());
        assert_eq!(card("harness::ask", "", shown.clone()), found("q"));
        assert_eq!(
            card("harness::ask", &shown.to_string(), Value::Null),
            found("q")
        );
        assert_eq!(card("a::wrapper", "", shown), found("q"));
        let unnamed = json!({ "status": "awaiting_answer" });
        assert_eq!(card("harness::ask", "", unnamed), found("call"));
        // Cut off, it says enough.
        assert_eq!(
            card(
                "harness::ask",
                "{\"status\": \"awaiting_answer",
                Value::Null
            ),
            found("call")
        );
        // A command that printed the word.
        assert_eq!(card("shell::exec", "awaiting_answer", Value::Null), None);
        assert_eq!(card("harness::ask", "refused", Value::Null), None);
    }
}
