//! `harness-integration acp-agent`: the ACP agent `acp-client` runs in a
//! scenario that asks for one ([`crate::fixtures::ScenarioFixture::acp_agent`]).
//!
//! It answers every prompt with what it got and the mode its session is in, so
//! the transcript shows what reached the agent. Only the agent is scripted:
//! `acp-client` starts it and talks ACP to it as to any other.

use std::collections::BTreeMap;
use std::io::{BufRead, Write};

use serde_json::{Value, json};

/// The harness `acp-client` makes of the agent.
pub const HARNESS: &str = "acp-scripted";

/// `acp-client`'s configuration entry: this agent alone, none of those
/// installed on the machine.
pub fn configuration(runner: &std::path::Path, folder: &std::path::Path) -> Value {
    json!({
        "id": "acp-client",
        "name": "acp-client",
        "description": "The scripted agent of an integration scenario.",
        "value": {
            "auto_detect": false,
            "login_shell_path": false,
            "agents": { "scripted": {
                "name": "Scripted",
                "command": runner,
                "args": ["acp-agent"],
                "cwd": folder,
            } },
        },
    })
}

/// What the agent answers to `prompt` in `mode`.
pub fn answer(mode: &str, prompt: &str) -> String {
    format!("In mode {mode} I got: {prompt}")
}

/// Serve ACP on stdin and stdout until the client closes them.
pub fn serve(input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
    let mut modes = BTreeMap::<String, String>::new();
    for line in input.lines() {
        let Ok(frame) = serde_json::from_str::<Value>(&line?) else {
            continue;
        };
        let (Some(method), Some(id)) = (frame["method"].as_str(), frame.get("id")) else {
            continue;
        };
        let params = &frame["params"];
        let session = params["sessionId"].as_str().unwrap_or_default().to_string();
        let result = match method {
            "initialize" => json!({
                "protocolVersion": 1,
                "agentInfo": { "name": "scripted", "version": "0.0.1" },
                "agentCapabilities": {},
                "authMethods": [],
            }),
            "session/new" => {
                // Two conversations are two processes, and no session is both's.
                let session = format!("scripted-{}-{}", std::process::id(), modes.len() + 1);
                modes.insert(session.clone(), "default".into());
                json!({ "sessionId": session, "configOptions": options("default") })
            }
            "session/set_config_option" => {
                let value = params["value"].as_str().unwrap_or_default().to_string();
                if params["configId"] == "mode" {
                    modes.insert(session.clone(), value);
                }
                json!({ "configOptions": options(&modes[&session]) })
            }
            "session/prompt" => {
                let blocks = params["prompt"].as_array().into_iter().flatten();
                let texts: Vec<&str> = blocks.filter_map(|block| block["text"].as_str()).collect();
                let text = answer(&modes[&session], &texts.join("\n"));
                let update = json!({ "sessionUpdate": "agent_message_chunk",
                                     "content": { "type": "text", "text": text } });
                let params = json!({ "sessionId": session, "update": update });
                let update =
                    json!({ "jsonrpc": "2.0", "method": "session/update", "params": params });
                writeln!(output, "{update}")?;
                json!({ "stopReason": "end_turn" })
            }
            _ => {
                let error = json!({ "code": -32601, "message": format!("no {method}") });
                writeln!(
                    output,
                    "{}",
                    json!({ "jsonrpc": "2.0", "id": id, "error": error })
                )?;
                output.flush()?;
                continue;
            }
        };
        writeln!(
            output,
            "{}",
            json!({ "jsonrpc": "2.0", "id": id, "result": result })
        )?;
        output.flush()?;
    }
    Ok(())
}

fn options(mode: &str) -> Value {
    json!([{
        "id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": mode,
        "options": [{ "value": "default", "name": "Default" }, { "value": "auto", "name": "Auto" }],
    }])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_answers_with_the_prompt_and_the_mode_picked_before() {
        let new = r#"{"jsonrpc":"2.0","id":1,"method":"session/new","params":{}}"#;
        let session = format!("scripted-{}-1", std::process::id());
        let pick = json!({ "jsonrpc": "2.0", "id": 2, "method": "session/set_config_option",
            "params": { "sessionId": session, "configId": "mode", "value": "auto" } });
        let prompt = json!({ "jsonrpc": "2.0", "id": 3, "method": "session/prompt",
            "params": { "sessionId": session, "prompt": [{ "type": "text", "text": "Why?" }] } });
        let mut output = Vec::new();
        serve(format!("{new}\n{pick}\n{prompt}\n").as_bytes(), &mut output).unwrap();
        let frames: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(frames[0]["result"]["sessionId"], json!(session));
        assert_eq!(
            frames[2]["params"]["update"]["content"]["text"],
            answer("auto", "Why?")
        );
        assert_eq!(frames[3]["result"]["stopReason"], "end_turn");
    }
}
