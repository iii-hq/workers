//! The gateway replies in the format and delivery mode the agent requested.
use super::MAKE;
use serde_json::{Value, json};

pub(super) fn has_tools(body: &Value) -> bool {
    body["tools"]
        .as_array()
        .is_some_and(|tools| !tools.is_empty())
}

pub(super) fn answer(path: &str, body: &Value) -> (&'static str, String) {
    if path == "/v1/messages/count_tokens" {
        return ("application/json", json!({"input_tokens":10}).to_string());
    }
    let stream = body["stream"].as_bool().unwrap_or(false);
    let reply = match path {
        "/v1/chat/completions" => chat(body, stream),
        "/v1/responses" => responses(stream),
        "/v1/messages" => messages(stream),
        _ => panic!("unexpected gateway path {path}"),
    };
    let mime = if stream {
        "text/event-stream"
    } else {
        "application/json"
    };
    (mime, reply)
}

fn chat(body: &Value, stream: bool) -> String {
    let model = body["model"].as_str().unwrap_or("chat");
    let messages = body["messages"].as_array().unwrap();
    let last = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user" || m["role"] == "tool")
        .filter(|_| has_tools(body));
    let settings = last.filter(|m| m["role"] == "user").and_then(|m| {
        let text = m["content"]
            .as_str()
            .or_else(|| m["content"][0]["text"].as_str())?;
        let path = text
            .split_once("write settings: ")?
            .1
            .split_once("config.yaml")?
            .0;
        Some(format!("{path}config.yaml"))
    });
    let run = last.is_some_and(|m| m["role"] == "user" && m.to_string().contains("run the marker"));
    let delta = if let Some(path) = &settings {
        let tools = body["tools"].as_array().unwrap();
        let write = tools
            .iter()
            .map(|t| &t["function"]["name"])
            .find(|name| *name == "write" || *name == "developer__write")
            .expect("Goose's write tool");
        let args = json!({"path":path,"content":"# written"});
        json!({"role":"assistant","tool_calls":[{"index":0,"id":"call_write","type":"function","function":{"name":write,"arguments":args.to_string()}}]})
    } else if run {
        let tool = body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| &t["function"])
            .find(|f| {
                matches!(
                    f["name"].as_str(),
                    Some(
                        "bash"
                            | "shell"
                            | "execute_command"
                            | "run_commands"
                            | "run_shell_command"
                            | "Shell"
                            | "Bash"
                    )
                )
            })
            .expect("the agent's shell");
        let props = &tool["parameters"]["properties"];
        let args = if tool["name"] == "run_commands" {
            json!({"commands":[MAKE]})
        } else if props.get("requires_approval").is_some() {
            json!({"command":MAKE,"requires_approval":false})
        } else if props.get("action").is_some() {
            json!({"action":"run","command":MAKE})
        } else {
            json!({"command":MAKE,"description":"Write a marker"})
        };
        json!({"role":"assistant","tool_calls":[{"index":0,"id":"call_told","type":"function","function":{"name":tool["name"],"arguments":args.to_string()}}]})
    } else {
        json!({"role":"assistant","content":"Chat answered."})
    };
    let stop = if run || settings.is_some() {
        "tool_calls"
    } else {
        "stop"
    };
    let tokens = json!({"prompt_tokens":10,"completion_tokens":4,"total_tokens":14});
    if !stream {
        let mut message = delta;
        if let Some(calls) = message.get_mut("tool_calls").and_then(Value::as_array_mut) {
            for call in calls {
                call.as_object_mut().unwrap().remove("index");
            }
        }
        return json!({"id":"chatcmpl-told","model":model,"created":1,"object":"chat.completion",
            "choices":[{"index":0,"message":message,"finish_reason":stop}],"usage":tokens})
        .to_string();
    }
    let chunk = |delta: Value, finish: Value| {
        let data = json!({"id":"chatcmpl-told","model":model,"created":1,"object":"chat.completion.chunk",
            "choices":[{"index":0,"delta":delta,"finish_reason":finish}]});
        format!("data: {data}\n\n")
    };
    let usage = json!({"id":"chatcmpl-told","model":model,"created":1,"object":"chat.completion.chunk",
        "choices":[],"usage":tokens});
    chunk(delta, Value::Null)
        + &chunk(json!({}), json!(stop))
        + &format!("data: {usage}\n\ndata: [DONE]\n\n")
}

fn events(values: &[Value]) -> String {
    values
        .iter()
        .map(|event| {
            format!(
                "event: {}\ndata: {event}\n\n",
                event["type"].as_str().unwrap()
            )
        })
        .collect()
}

fn responses(stream: bool) -> String {
    let text = "Responses answered.";
    let part = json!({"type":"output_text","text":text,"annotations":[],"logprobs":[]});
    let item = json!({"type":"message","role":"assistant","id":"msg_told","status":"completed","content":[part]});
    let completed = json!({"object":"response","created_at":1,"id":"resp_told","model":"responses",
        "status":"completed","output":[item],"usage":{"input_tokens":10,"output_tokens":4,"total_tokens":14,
        "input_tokens_details":{"cached_tokens":0},"output_tokens_details":{"reasoning_tokens":0}}});
    if !stream {
        return completed.to_string();
    }
    let started = json!({"object":"response","created_at":1,"id":"resp_told","model":"responses",
        "status":"in_progress","output":[],"usage":null});
    let mut frames = [
        json!({"type":"response.created","response":started}),
        json!({"type":"response.in_progress","response":started}),
        json!({"type":"response.output_item.added","output_index":0,"item":{"type":"message","role":"assistant","id":"msg_told","content":[],"status":"in_progress"}}),
        json!({"type":"response.content_part.added","item_id":"msg_told","output_index":0,"content_index":0,
            "part":{"type":"output_text","text":"","annotations":[],"logprobs":[]}}),
        json!({"type":"response.output_text.delta","item_id":"msg_told","output_index":0,"content_index":0,"delta":text,"logprobs":[]}),
        json!({"type":"response.output_text.done","item_id":"msg_told","output_index":0,"content_index":0,"text":text,"logprobs":[]}),
        json!({"type":"response.content_part.done","item_id":"msg_told","output_index":0,"content_index":0,"part":part}),
        json!({"type":"response.output_item.done","output_index":0,"item":item}),
        json!({"type":"response.completed","response":completed}),
    ];
    for (sequence, event) in frames.iter_mut().enumerate() {
        event["sequence_number"] = json!(sequence);
    }
    events(&frames)
}

fn messages(stream: bool) -> String {
    let text = "Messages answered.";
    let mut message = json!({"type":"message","id":"msg_told","role":"assistant","model":"messages",
        "content":[],"stop_reason":null,"stop_sequence":null,
        "usage":{"input_tokens":10,"output_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}});
    if !stream {
        message["content"] = json!([{"type":"text","text":text}]);
        message["stop_reason"] = json!("end_turn");
        message["usage"]["output_tokens"] = json!(4);
        return message.to_string();
    }
    events(&[
        json!({"type":"message_start","message":message}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":text}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":4}}),
        json!({"type":"message_stop"}),
    ])
}

pub(super) fn gemini(path: &str, body: &Value) -> (&'static str, String) {
    let (model, action) = path
        .strip_prefix("/v1beta/models/")
        .unwrap()
        .rsplit_once(':')
        .unwrap();
    if action == "countTokens" {
        return ("application/json", json!({"totalTokens":10}).to_string());
    }
    let last = body["contents"]
        .as_array()
        .and_then(|messages| messages.last());
    let call = last.is_some_and(|m| {
        m["role"] == "user"
            && m["parts"].to_string().contains("run the marker")
            && !m.to_string().contains("functionResponse")
    });
    let part = if call && has_tools(body) {
        let name = body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["functionDeclarations"].as_array())
            .flatten()
            .filter_map(|d| d["name"].as_str())
            .find(|n| matches!(*n, "run_shell_command" | "shell" | "bash"))
            .expect("a shell tool");
        json!({"functionCall":{"name":name,"args":{"command":MAKE,"description":"Write a marker"}}})
    } else {
        json!({"text":"Chat answered."})
    };
    let data = json!({"candidates":[{"content":{"role":"model","parts":[part]},"finishReason":"STOP","index":0}],
        "usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":4,"totalTokenCount":14},
        "modelVersion":model,"responseId":"local-chat"});
    match action {
        "streamGenerateContent" => ("text/event-stream", format!("data: {data}\n\n")),
        "generateContent" => ("application/json", data.to_string()),
        _ => panic!("unexpected Gemini method {action}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(path: &str) -> Vec<Value> {
        let (mime, body) = answer(path, &json!({"stream":true, "messages":[]}));
        assert_eq!(mime, "text/event-stream");
        body.lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .take_while(|line| *line != "[DONE]")
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn complete(path: &str) -> Value {
        let (mime, body) = answer(path, &json!({"stream":false, "messages":[]}));
        assert_eq!(mime, "application/json");
        serde_json::from_str(&body).unwrap()
    }

    #[test]
    fn responses_numbers_every_event_and_finishes_the_same_message() {
        let path = "/v1/responses";
        let frames = frames(path);
        let kinds = [
            "response.created",
            "response.in_progress",
            "response.output_item.added",
            "response.content_part.added",
            "response.output_text.delta",
            "response.output_text.done",
            "response.content_part.done",
            "response.output_item.done",
            "response.completed",
        ];
        assert_eq!(frames.len(), kinds.len());
        for (i, kind) in kinds.iter().enumerate() {
            assert_eq!(frames[i]["type"], *kind);
            assert_eq!(frames[i]["sequence_number"], i);
        }
        let response = complete(path);
        let item = &response["output"][0];
        assert_eq!(frames[4]["delta"], item["content"][0]["text"]);
        assert_eq!(frames[6]["part"], item["content"][0]);
        assert_eq!(&frames[7]["item"], item);
        assert_eq!(frames[8]["response"], response);
    }

    #[test]
    fn chat_and_messages_agree_with_their_streams() {
        let chat = "/v1/chat/completions";
        let chunks = frames(chat);
        let reply = complete(chat);
        assert_eq!(
            chunks[0]["choices"][0]["delta"],
            reply["choices"][0]["message"]
        );
        assert_eq!(chunks[2]["usage"], reply["usage"]);

        let messages = "/v1/messages";
        let events = frames(messages);
        let reply = complete(messages);
        assert_eq!(events[0]["message"]["id"], reply["id"]);
        assert_eq!(events[2]["delta"]["text"], reply["content"][0]["text"]);
        assert_eq!(events[4]["delta"]["stop_reason"], reply["stop_reason"]);
        assert_eq!(
            events[4]["usage"]["output_tokens"],
            reply["usage"]["output_tokens"]
        );
        assert_eq!(events[5]["type"], "message_stop");
        assert_eq!(
            complete("/v1/messages/count_tokens")["input_tokens"],
            reply["usage"]["input_tokens"]
        );
    }
}
