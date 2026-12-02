//! The stdio MCP server agy launches for one turn (`provider-antigravity
//! mcp-stub <tools.json>`). It only declares the caller's functions, read from
//! the JSON file, so the model calls them natively. It never runs them: the
//! agent's deny-all hook blocks every call, and the ACP client turns each
//! blocked call into a router function call that the caller executes.

use std::io::{self, BufRead, Write};
use std::path::Path;

use serde_json::{Value, json};

/// Serves stdin until it closes.
pub fn serve(tools_file: &Path) -> io::Result<()> {
    let tools: Value = serde_json::from_slice(&std::fs::read(tools_file)?)?;
    let mut stdout = io::stdout().lock();
    for line in io::stdin().lock().split(b'\n') {
        if let Some(reply) = reply(&String::from_utf8_lossy(&line?), &tools) {
            writeln!(stdout, "{reply}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

/// The answer to one JSON-RPC line; `None` for notifications and blank lines.
pub fn reply(line: &str, tools: &Value) -> Option<Value> {
    let message = match serde_json::from_str::<Value>(line) {
        Ok(Value::Object(message)) => message,
        Err(_) if line.trim().is_empty() => return None,
        Err(_) => return Some(error(&Value::Null, -32700, "Parse error")),
        Ok(_) => return Some(error(&Value::Null, -32600, "Invalid Request")),
    };
    // notifications need no answer
    let id = message.get("id")?;
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        return Some(error(id, -32600, "Invalid Request"));
    };
    let result = match method {
        "initialize" => {
            // An unknown revision is echoed on purpose, so a newer agy keeps working; a non-string is not one.
            let version = message
                .get("params")
                .and_then(|params| params.get("protocolVersion"))
                .filter(|version| version.is_string())
                .cloned()
                .unwrap_or_else(|| json!("2025-06-18"));
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "iii", "version": "0.1.0" },
            })
        }
        "tools/list" => json!({ "tools": tools }),
        "tools/call" => json!({
            "isError": true,
            "content": [{ "type": "text", "text": "This function runs on the host, not here." }],
        }),
        // server/discover keeps the answer agy has always had: how agy takes an error there is untested
        "ping" | "server/discover" => json!({}),
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(id: u64, method: &str, params: Value, tools: &Value) -> Value {
        let line = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let reply = reply(&line.to_string(), tools).expect("a request gets an answer");
        assert_eq!(reply["id"], id);
        reply["result"].clone()
    }

    #[test]
    fn the_mcp_stub_lists_the_declared_tools_and_refuses_to_run_them() {
        let tools = json!([{ "name": "agent_call", "description": "d", "inputSchema": { "type": "object" } }]);
        let init = ask(
            1,
            "initialize",
            json!({ "protocolVersion": "2025-11-25" }),
            &tools,
        );
        assert_eq!(init["protocolVersion"], "2025-11-25");
        let init = ask(1, "initialize", json!({ "protocolVersion": 42 }), &tools);
        assert_eq!(init["protocolVersion"], "2025-06-18", "not a revision");
        assert_eq!(ask(2, "tools/list", json!({}), &tools)["tools"], tools);
        let call = json!({ "name": "agent_call", "arguments": {} });
        assert_eq!(ask(3, "tools/call", call, &tools)["isError"], true);
        assert_eq!(ask(4, "server/discover", json!({}), &tools), json!({}));
        assert_eq!(ask(5, "ping", json!({}), &tools), json!({}));
        let unknown = json!({ "jsonrpc": "2.0", "id": 6, "method": "resources/list" });
        assert_eq!(
            reply(&unknown.to_string(), &tools),
            Some(
                json!({ "jsonrpc": "2.0", "id": 6, "error": { "code": -32601, "message": "Method not found" } })
            )
        );
        // notifications and blank lines get no answer; anything else that is not a request, an error
        let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert_eq!(reply(&note.to_string(), &tools), None);
        assert_eq!(reply("  ", &tools), None);
        let code = |line: &str| {
            reply(line, &tools).map(|reply| (reply["id"].clone(), reply["error"]["code"].clone()))
        };
        assert_eq!(code("not json"), Some((Value::Null, json!(-32700))));
        assert_eq!(code("[1]"), Some((Value::Null, json!(-32600))));
        assert_eq!(
            code(r#"{"jsonrpc":"2.0","id":7}"#),
            Some((json!(7), json!(-32600)))
        );
    }
}
