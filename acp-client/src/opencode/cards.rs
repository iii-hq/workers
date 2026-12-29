//! Requests stay with the session that sent them, including a child's.
use super::acp::{INVALID, Out, Refusal, refusal, too_much};
use super::server::{Server, id, lost};
use reqwest::Method;
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Cards {
    next: u64,
    pending: HashMap<u64, Card>,
}

struct Card {
    session: String,
    key: String,
    form: Option<Value>,
}

impl Card {
    async fn answer(self, server: &Server, answer: &Value) -> Result<(), Refusal> {
        let session = self.session;
        let key = self.key;
        if let Some(form) = self.form {
            let path = format!("session/{session}/form/{key}");
            if answer["action"] == "accept" && answer["content"].is_object() {
                let answer = fill(&form, answer["content"].clone());
                server
                    .post(&format!("{path}/reply"), json!({"answer":answer}))
                    .await?;
            } else {
                server.call(Method::DELETE, &path, None).await?;
            }
        } else {
            let picked = &answer["outcome"];
            let decision = if picked["outcome"] == "selected" && picked["optionId"] == "once" {
                json!({"decision":"once"})
            } else {
                // Without a message OpenCode stops the whole turn.
                json!({"decision":"reject","message":"The user declined this request."})
            };
            server
                .post(
                    &format!("session/{session}/permission/{key}/reply"),
                    decision,
                )
                .await?;
        }
        Ok(())
    }
}

impl Cards {
    pub(super) async fn ask(
        &mut self,
        out: &mut Out,
        data: &Value,
        form: bool,
    ) -> Result<(), Refusal> {
        let key = id(&data["id"])?;
        let session = id(&data["sessionID"])?;
        if self.pending.values().any(|card| card.key == key) {
            return Err(refusal(
                INVALID,
                "OpenCode reused an open question id. The turn stopped.",
            ));
        }
        if self.pending.len() >= 32 {
            return Err(too_much());
        }
        let (method, mut params) = if form {
            (
                "elicitation/create",
                question(data).unwrap_or_else(|| json!({"mode":"form"})),
            )
        } else {
            let action = data["action"].as_str().ok_or_else(lost)?;
            let resources = data["resources"].as_array().ok_or_else(lost)?;
            let names: Option<Vec<_>> = resources.iter().map(Value::as_str).collect();
            let title = format!("{} {}", action, names.ok_or_else(lost)?.join(", "));
            let kind = super::events::kind(action);
            let source = data["source"]["id"].as_str().unwrap_or(key);
            let mut call =
                json!({"toolCallId":source,"title":title,"kind":kind,"status":"pending"});
            if kind == "edit" {
                call["locations"] =
                    Value::Array(resources.iter().map(|path| json!({"path":path})).collect());
            }
            (
                "session/request_permission",
                json!({
                    "subject":{"type":"tool_call","toolCall":call},
                    "description":data["message"],
                    "options":[
                        {"optionId":"once","kind":"allow_once","name":"Allow once"},
                        {"optionId":"reject","kind":"reject_once","name":"Reject"}
                    ]
                }),
            )
        };
        self.next += 1;
        self.pending.insert(
            self.next,
            Card {
                session: session.into(),
                key: key.into(),
                form: form.then(|| data.clone()),
            },
        );
        params["sessionId"] = json!(session);
        out.send(json!({"jsonrpc":"2.0","method":method,"id":self.next,"params":params}))
            .await;
        Ok(())
    }

    pub(super) async fn answer(
        &mut self,
        server: &Server,
        number: u64,
        result: &Value,
    ) -> Result<(), Refusal> {
        if let Some(card) = self.pending.remove(&number) {
            card.answer(server, result).await?;
        }
        Ok(())
    }

    pub(super) async fn withdraw(&mut self, out: &mut Out, session: &str, key: Option<&str>) {
        let ids: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, card)| session == card.session && key.is_none_or(|k| k == card.key))
            .map(|(i, _)| *i)
            .collect();
        for number in ids {
            self.pending.remove(&number);
            out.send(
                json!({"jsonrpc":"2.0","method":"$/cancel_request","params":{"requestId":number}}),
            )
            .await;
        }
    }
}

/// A background command can start a new execution without a worker turn.
/// There is then no turn to hold a question card.
pub(super) async fn decline(
    server: &Server,
    out: &mut Out,
    root: &str,
    data: &Value,
    form: bool,
) -> Result<(), Refusal> {
    let session = id(&data["sessionID"])?;
    let card = Card {
        session: session.into(),
        key: id(&data["id"])?.into(),
        form: form.then_some(Value::Null),
    };
    card.answer(server, &Value::Null).await?;
    let title = if session != root {
        "OpenCode asked on an unknown session, so the request was declined."
    } else if form {
        "OpenCode asked a question between turns, so it was cancelled."
    } else {
        "OpenCode asked for permission between turns, so it was declined."
    };
    out.update(
        root,
        json!({"sessionUpdate":"notice","severity":"warning","title":title}),
    )
    .await;
    Ok(())
}

pub(super) async fn clear_leftovers(server: &Server, session: &str) -> Result<(), Refusal> {
    for kind in ["permission", "form"] {
        let list = server.get(&format!("session/{session}/{kind}")).await?;
        for row in list["data"].as_array().ok_or_else(lost)? {
            let card = Card {
                session: session.into(),
                key: id(&row["id"])?.into(),
                form: (kind == "form").then_some(Value::Null),
            };
            card.answer(server, &Value::Null).await?;
        }
    }
    Ok(())
}

fn question(form: &Value) -> Option<Value> {
    let mut properties = json!({});
    let mut required = Vec::new();
    for field in form["fields"].as_array()? {
        let key = field["key"].as_str()?;
        if field["hidden"] == true
            || field["when"].as_array().is_some_and(|w| !w.is_empty())
            || field["type"] == "external"
        {
            return None;
        }
        let mut property = field.clone();
        if let Some(options) = field["options"].as_array().filter(|o| !o.is_empty()) {
            let choices:Vec<_> = options.iter().map(|o| json!({"const":o["value"],"title":o["label"],"description":o["description"]})).collect();
            if field["type"] == "multiselect" {
                property["type"] = json!("array");
                property["items"] = json!({"type":"string","anyOf":choices});
            } else {
                property["oneOf"] = json!(choices);
            }
            if field["custom"] == true {
                properties[format!("{key}_custom")] = json!({"type":"string"});
            }
        }
        properties[key] = property;
        if field["required"] == true || field["minItems"].as_u64().unwrap_or(0) > 0 {
            required.push(key);
        }
    }
    Some(
        json!({"mode":"form","message":form["title"],"requestedSchema":{"type":"object","properties":properties,"required":required}}),
    )
}

fn fill(form: &Value, mut answer: Value) -> Value {
    for field in form["fields"].as_array().into_iter().flatten() {
        if field["custom"] != true {
            continue;
        }
        let Some(key) = field["key"].as_str() else {
            continue;
        };
        let extra = answer
            .as_object_mut()
            .and_then(|a| a.remove(&format!("{key}_custom")));
        if let Some(Value::String(text)) = extra {
            if field["type"] == "multiselect" {
                let mut values = answer[key].take().as_array().cloned().unwrap_or_default();
                values.push(json!(text));
                answer[key] = Value::Array(values);
            } else {
                answer[key] = json!(text);
            }
        }
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Prevents an answer typed beside a multiple choice from being sent
    /// back under a made-up field name.
    #[test]
    fn custom_answers_are_part_of_the_original_choice() {
        let field = json!({"key":"q0","type":"multiselect","custom":true,"title":"Colours",
            "options":[{"label":"Red","value":"r"},{"label":"Blue","value":"b"}]});
        let form = json!({"fields":[field],"title":"Pick colours"});
        let params = question(&form).unwrap();
        assert!(crate::elicitation::form(&params).is_some());
        let filled = fill(&form, json!({"q0":["r"],"q0_custom":"Green"}));
        assert_eq!(filled, json!({"q0":["r","Green"]}));
    }
}
