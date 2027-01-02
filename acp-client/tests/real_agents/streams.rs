//! Text on the three connections and a shell call on Chat Completions.
use super::MAKE;
use serde_json::{Value, json};

pub(super) fn has_tools(body: &Value) -> bool {
    body["tools"]
        .as_array()
        .is_some_and(|tools| !tools.is_empty())
}

pub(super) fn chat(body: &Value) -> String {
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
            .find(|f| matches!(f["name"].as_str(), Some("bash" | "shell")))
            .expect("fx's shell");
        let props = &tool["parameters"]["properties"];
        let args = if props.get("action").is_some() {
            json!({"action":"run","command":MAKE})
        } else {
            json!({"command":MAKE,"description":"Write a marker"})
        };
        json!({"role":"assistant","tool_calls":[{"index":0,"id":"call_told","type":"function","function":{"name":tool["name"],"arguments":args.to_string()}}]})
    } else {
        json!({"role":"assistant","content":"Chat answered."})
    };
    let chunk = |delta: Value, finish: Value| {
        let data = json!({"id":"chatcmpl-told","model":"chat","created":1,"object":"chat.completion.chunk",
            "choices":[{"index":0,"delta":delta,"finish_reason":finish}]});
        format!("data: {data}\n\n")
    };
    let stop = if run || settings.is_some() {
        "tool_calls"
    } else {
        "stop"
    };
    let usage = json!({"id":"chatcmpl-told","model":"chat","created":1,"object":"chat.completion.chunk",
        "choices":[],"usage":{"prompt_tokens":10,"completion_tokens":4,"total_tokens":14}});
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

pub(super) fn responses() -> String {
    let text = "Responses answered.";
    let item = json!({"type":"message","role":"assistant","id":"msg_told","status":"completed",
        "content":[{"type":"output_text","text":text,"annotations":[]}]});
    events(&[
        json!({"type":"response.created","response":{"object":"response","created_at":1,"id":"resp_told","model":"responses","status":"in_progress","output":[]}}),
        json!({"type":"response.output_item.added","output_index":0,"item":{"type":"message","role":"assistant","id":"msg_told","content":[],"status":"in_progress"}}),
        json!({"type":"response.output_text.delta","item_id":"msg_told","output_index":0,"content_index":0,"delta":text}),
        json!({"type":"response.output_text.done","item_id":"msg_told","output_index":0,"content_index":0,"text":text}),
        json!({"type":"response.output_item.done","output_index":0,"item":item}),
        json!({"type":"response.completed","response":{"object":"response","created_at":1,"id":"resp_told","model":"responses","status":"completed","output":[item],"usage":{"input_tokens":10,"output_tokens":4,"total_tokens":14}}}),
    ])
}

pub(super) fn messages() -> String {
    events(&[
        json!({"type":"message_start","message":{"type":"message","id":"msg_told","role":"assistant","model":"messages","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":0}}}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Messages answered."}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":4}}),
        json!({"type":"message_stop"}),
    ])
}
