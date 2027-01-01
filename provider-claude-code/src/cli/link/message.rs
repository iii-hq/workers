//! The lines Claude Code and this worker write to each other.

use serde_json::{Map, Value, json};

/// One line of Claude Code's.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// Part of the conversation, or news of the session: `assistant`, `user`,
    /// `result`, `stream_event`, `system`, `command_lifecycle` and what later
    /// versions add.
    Message(Value),
    /// Claude Code asks, and waits for an answer under this id.
    Asked { id: String, request: Value },
    /// It no longer waits for the answer to this id.
    Withdrawn { id: String },
    /// The answer to a request of this worker's.
    Answer {
        id: String,
        answer: Result<Value, String>,
    },
    /// Nothing to act on: a sign of life, or a line that is no message.
    Nothing,
}

/// Reads one line. Never fails: a line nobody understands ends no turn.
pub fn read(line: &str) -> Incoming {
    let Ok(Value::Object(mut line)) = serde_json::from_str(line) else {
        return Incoming::Nothing;
    };
    let id = |line: &Map<String, Value>| line.get("request_id")?.as_str().map(str::to_string);
    let kind = line.get("type").and_then(Value::as_str).map(str::to_string);
    match kind.as_deref() {
        Some("control_request") => match (id(&line), line.remove("request")) {
            (Some(id), Some(request)) => Incoming::Asked { id, request },
            _ => Incoming::Nothing,
        },
        Some("control_cancel_request") => {
            id(&line).map_or(Incoming::Nothing, |id| Incoming::Withdrawn { id })
        }
        Some("control_response") => {
            let Some(Value::Object(mut response)) = line.remove("response") else {
                return Incoming::Nothing;
            };
            let Some(id) = id(&response) else {
                return Incoming::Nothing;
            };
            let answer = if response.get("subtype").and_then(Value::as_str) == Some("success") {
                Ok(response.remove("response").unwrap_or(Value::Null))
            } else {
                let why = response.get("error").and_then(Value::as_str);
                Err(why.unwrap_or("no reason given").to_string())
            };
            Incoming::Answer { id, answer }
        }
        Some("keep_alive") | None => Incoming::Nothing,
        Some(_) => Incoming::Message(Value::Object(line)),
    }
}

/// When Claude Code reads a message that comes while it works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// In its turn, after the one that runs.
    Later,
    /// At its next step.
    Next,
}

/// A message of the person's. Every reply to it names `uuid`, which must be
/// new each time: Claude Code passes over one its session already has.
pub fn user(content: Value, uuid: &str, when: When) -> Value {
    let mut line = json!({
        "type": "user",
        "message": { "role": "user", "content": content },
        "parent_tool_use_id": null,
        "uuid": uuid,
    });
    if when == When::Next {
        line["priority"] = json!("next");
    }
    line
}

/// A request of this worker's; `fields` go beside its `subtype`.
pub fn request(id: &str, subtype: &str, mut fields: Map<String, Value>) -> Value {
    fields.insert("subtype".into(), json!(subtype));
    json!({ "type": "control_request", "request_id": id, "request": fields })
}

/// The answer to a request of Claude Code's.
pub fn answer(id: &str, answer: Result<Value, String>) -> Value {
    let response = match answer {
        Ok(value) => json!({ "subtype": "success", "request_id": id, "response": value }),
        Err(why) => json!({ "subtype": "error", "request_id": id, "error": why }),
    };
    json!({ "type": "control_response", "response": response })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: a line of a newer Claude Code, or a warning some wrapper
    // prints, ending a conversation.
    #[test]
    fn a_line_nobody_knows_is_passed_on_or_over() {
        for line in [
            "",
            "Warning: something",
            "[1]",
            "{}",
            r#"{"type":"keep_alive"}"#,
            r#"{"type":"control_request","request_id":"1"}"#,
            r#"{"type":"control_response","response":{"subtype":"success"}}"#,
        ] {
            assert_eq!(read(line), Incoming::Nothing, "{line}");
        }
        let new = r#"{"type":"made_up_later","x":1}"#;
        assert_eq!(
            read(new),
            Incoming::Message(json!({ "type": "made_up_later", "x": 1 }))
        );
    }

    #[test]
    fn requests_answers_and_withdrawals_carry_their_id() {
        let asked = r#"{"type":"control_request","request_id":"a","request":{"subtype":"can_use_tool","tool_name":"Bash"}}"#;
        assert_eq!(
            read(asked),
            Incoming::Asked {
                id: "a".into(),
                request: json!({ "subtype": "can_use_tool", "tool_name": "Bash" }),
            }
        );
        let gone = r#"{"type":"control_cancel_request","request_id":"a"}"#;
        assert_eq!(read(gone), Incoming::Withdrawn { id: "a".into() });
        let yes =
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"b"}}"#;
        assert_eq!(
            read(yes),
            Incoming::Answer {
                id: "b".into(),
                answer: Ok(Value::Null)
            }
        );
        let no = r#"{"type":"control_response","response":{"subtype":"error","request_id":"b","error":"not now"}}"#;
        assert_eq!(
            read(no),
            Incoming::Answer {
                id: "b".into(),
                answer: Err("not now".into())
            }
        );
    }

    // Prevents: our answer read as anything but an answer. Both sides use one shape.
    #[test]
    fn what_is_written_reads_back() {
        let line = answer("c", Ok(json!({ "behavior": "deny" }))).to_string();
        assert_eq!(
            read(&line),
            Incoming::Answer {
                id: "c".into(),
                answer: Ok(json!({ "behavior": "deny" }))
            }
        );
        let fields = json!({ "model": "opus" }).as_object().cloned().unwrap();
        let line = request("d", "set_model", fields).to_string();
        assert_eq!(
            read(&line),
            Incoming::Asked {
                id: "d".into(),
                request: json!({ "subtype": "set_model", "model": "opus" }),
            }
        );
    }

    #[test]
    fn only_a_message_into_the_running_turn_says_so() {
        let later = user(json!("hi"), "u1", When::Later);
        assert_eq!(later["message"]["content"], "hi");
        assert_eq!(later["uuid"], "u1");
        assert!(later.get("priority").is_none(), "{later}");
        assert_eq!(user(json!("hi"), "u2", When::Next)["priority"], "next");
    }
}
