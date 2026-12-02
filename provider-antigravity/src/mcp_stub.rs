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

/// The answer to one JSON-RPC line; `None` for notifications and junk.
pub fn reply(line: &str, tools: &Value) -> Option<Value> {
    let Ok(Value::Object(message)) = serde_json::from_str::<Value>(line) else {
        return None;
    };
    // notifications need no answer
    let id = message.get("id")?;
    let result = match message.get("method").and_then(Value::as_str) {
        Some("initialize") => {
            let version = message
                .get("params")
                .and_then(|params| params.get("protocolVersion"))
                .filter(|version| !version.is_null())
                .cloned()
                .unwrap_or_else(|| json!("2025-06-18"));
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "iii", "version": "0.1.0" },
            })
        }
        Some("tools/list") => json!({ "tools": tools }),
        Some("tools/call") => json!({
            "isError": true,
            "content": [{ "type": "text", "text": "This function runs on the host, not here." }],
        }),
        // server/discover keeps the answer agy has always had: how agy takes an error there is untested
        Some("ping" | "server/discover") => json!({}),
        _ => {
            let error = json!({ "code": -32601, "message": "Method not found" });
            return Some(json!({ "jsonrpc": "2.0", "id": id, "error": error }));
        }
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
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
        // notifications and junk get no answer
        let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert_eq!(reply(&note.to_string(), &tools), None);
        assert_eq!(reply("not json", &tools), None);
    }
}
