use crate::{Outcome::*, Step, Suite, Verdict, chat::Turn};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use tokio::time::{Duration, sleep, timeout};

impl Suite<'_> {
    async fn open(&self, t: &Turn) -> Result<Vec<Value>> {
        let data = self
            .rpc(
                "harness::ask::list",
                json!({"session_id":t.session,"state":"open"}),
            )
            .await?;
        let mut cards = data["entries"]
            .as_array()
            .cloned()
            .context("no list of questions")?;
        cards.sort_by_key(|c| c["question_id"].as_str().unwrap_or_default().to_owned());
        Ok(cards)
    }

    async fn question(&self, t: &Turn, two: bool, answered: Option<&str>) -> Result<Value> {
        let missing = if answered.is_some() {
            "the second question never reached the person"
        } else {
            "the expected question did not open"
        };
        timeout(Duration::from_secs(10), async {
            loop {
                let cards = self.open(t).await?;
                if let Some(card) = next_card(&cards, &t.id, two, answered)? {
                    return Ok(card.clone());
                }
                if self
                    .stack
                    .ends(&t.session)
                    .iter()
                    .any(|e| e["turn_id"] == t.id)
                {
                    anyhow::bail!(missing);
                }
                sleep(Duration::from_millis(40)).await;
            }
        })
        .await
        .context(missing)?
    }

    pub async fn cards(&self, name: &str, s: &Step) -> Verdict {
        let permission = matches!(name, "allow" | "deny");
        let dismiss = name == "dismiss";
        let two = name == "ask_two";
        if !dismiss && name != "ask_stop" && (s.answer.is_empty() || two && s.second.is_empty()) {
            return Ok((Open, "add the answers to send"));
        }
        if !permission && !matches!(name, "ask_stop" | "ask_end") && s.expect.is_empty() {
            return Ok((Open, "add the reply expected after the card closes"));
        }
        let t = self.send(None, &s.say).await?;
        let mut card = self.question(&t, two, None).await?;
        if name == "ask_stop" {
            self.cancel(&t).await?;
            self.stable(&t, s, 1).await?;
            ensure!(self.open(&t).await?.is_empty(), "Stop left a card open");
            return Ok((Pass, "Stop closed the open card."));
        }
        for i in 0..if two { 2 } else { 1 } {
            // The permission object is extra detail for the card. A question
            // never carries one.
            ensure!(
                permission || card["permission"].is_null(),
                "the wrong kind of card opened"
            );
            let q = &card["questions"][0];
            let mut data = json!({"session_id":t.session,"question_id":card["question_id"],"by":{"channel":"chat"}});
            if dismiss {
                data["dismissed"] = json!(true)
            } else {
                let value = if i == 0 { &s.answer } else { &s.second };
                let key = if q["options"]
                    .as_array()
                    .is_some_and(|opts| opts.iter().any(|o| o["label"] == value.as_str()))
                {
                    "choice"
                } else {
                    "other"
                };
                data["answers"] = json!([{"header":q["header"],(key):value}]);
            }
            if name == "ask_end" {
                self.end(&t, "completed", 1).await?;
                ensure!(
                    self.open(&t).await?.is_empty(),
                    "the turn ended with a card still open"
                );
                // The harness refuses a second answer to a withdrawn card. Exercise
                // a delivery that was already on its way to the worker instead.
                data["turn_id"] = json!(t.id);
                data["answer_text"] = json!(s.answer);
                data["dismissed"] = json!(false);
                let late = self
                    .rpc(&format!("{}::harness::answer", self.id), data)
                    .await?;
                ensure!(
                    late["delivered"] == false,
                    "the worker accepted a late answer"
                );
                self.stable(&t, s, 1).await?;
                return Ok((
                    Pass,
                    "The card closed and a late answer came back undelivered.",
                ));
            }
            let result = self.rpc("harness::ask::answer", data).await?;
            let expected = if dismiss { "dismissed" } else { "answered" };
            ensure!(
                result["outcome"] == expected,
                "the worker did not receive the answer"
            );
            if two && i == 0 {
                let first = card["question_id"]
                    .as_str()
                    .context("missing question id")?;
                card = self.question(&t, true, Some(first)).await?;
            }
        }
        self.end(&t, "completed", 1).await?;
        if !permission {
            let mut rows = self.stable(&t, s, 1).await?;
            ensure!(self.open(&t).await?.is_empty(), "a card stayed open");
            rows.retain(|row| !is_card(row));
            self.reply_row(&rows, &t.id, &s.expect)?
        }
        Ok((
            Pass,
            match name {
                "dismiss" => "The agent continued after dismissal.",
                "ask_two" => "Both questions got an answer in turn.",
                _ => "The answer arrived and the turn completed.",
            },
        ))
    }
}

// The list is sorted by question id. After the first answer the other
// card may already be there, or the worker may open it only now.
fn next_card<'a>(
    cards: &'a [Value],
    turn: &str,
    two: bool,
    answered: Option<&str>,
) -> Result<Option<&'a Value>> {
    ensure!(
        cards.len() <= if two { 2 } else { 1 }
            && cards.iter().all(|c| c["turn_id"] == turn
                && c["question_id"].as_str().is_some_and(|id| !id.is_empty())),
        "unexpected cards or wrong turn"
    );
    ensure!(
        cards.len() != 2 || cards[0]["question_id"] != cards[1]["question_id"],
        "duplicate question id"
    );
    let mut remaining = cards
        .iter()
        .filter(|c| c["question_id"].as_str() != answered);
    let card = remaining.next();
    ensure!(
        answered.is_none() || remaining.next().is_none(),
        "unexpected third question"
    );
    Ok(card)
}

// Some workers save the question itself as an assistant call and a result.
fn is_card(row: &Value) -> bool {
    let message = &row["message"];
    message["role"] == "assistant"
        && message["stop_reason"] == "function_call"
        && message["streaming"] != true
        && message["content"].as_array().is_some_and(|blocks| {
            !blocks.is_empty()
                && blocks
                    .iter()
                    .all(|b| b["type"] == "function_call" && b["function_id"] == "harness::ask")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question() -> Value {
        json!({"header":"Pick","question":"Which one?","multi_select":false,
            "options":[{"label":"Blue"},{"label":"Red"}]})
    }

    #[test]
    fn a_dropped_second_question_cannot_be_answered_by_reusing_the_first() {
        let card = |id: &str| {
            json!({
                "session_id":"s","question_id":id,"turn_id":"t","state":"open","deliver_to":"pine",
                "asked_at":1,"on_expiry":"block","about":{"class":"scope"},
                "questions":[question()]
            })
        };
        let cards = [card("a"), card("b")];
        let next = |visible: &[Value]| next_card(visible, "t", true, Some("a")).unwrap().cloned();
        assert_eq!(next(&cards), Some(cards[1].clone()));
        assert_eq!(next(&cards[1..]), Some(cards[1].clone()));
        assert_eq!(next(&cards[..1]), None);
        assert_eq!(next(&[]), None);
        assert!(next_card(&cards, "other", true, Some("a")).is_err());
    }

    #[test]
    fn only_a_finished_question_call_is_left_out_of_the_replies() {
        let mut row = json!({"entry_id":"e_t_1","origin":{"turn_id":"t"},"message":{
            "role":"assistant","agent":"acp-pine","provider":"acp-pine","model":"fake-smart",
            "timestamp":1,"stop_reason":"function_call",
            "content":[{"type":"function_call","id":"q_t_1","function_id":"harness::ask",
                "arguments":{"questions":[question()]}}]
        }});
        assert!(is_card(&row));
        row["message"]["streaming"] = json!(true);
        assert!(!is_card(&row));
        row["message"].as_object_mut().unwrap().remove("streaming");
        row["message"]["content"][0]["function_id"] = json!("other");
        assert!(!is_card(&row));
        row["message"]["content"] = json!([{"type":"text","text":"Blue"}]);
        assert!(!is_card(&row));
    }
}
