//! `provider-antigravity mcp-stub <tools.json>`, the stdio MCP server agy
//! launches for a turn that offers functions, run as agy runs it.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

#[test]
fn the_mcp_stub_lists_the_declared_tools_and_refuses_to_run_them() {
    let dir = std::env::temp_dir().join(format!(
        "provider-antigravity-stub-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("tools.json");
    let tools =
        json!([{ "name": "agent_call", "description": "d", "inputSchema": { "type": "object" } }]);
    std::fs::write(&file, tools.to_string()).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_provider-antigravity"))
        .arg("mcp-stub")
        .arg(&file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut ask = |id: u64, method: &str, params: Value| -> Value {
        let request = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        writeln!(stdin, "{request}").unwrap();
        // stdout carries only the protocol: the next line is the answer
        let reply: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        assert_eq!(reply["id"], id);
        reply["result"].clone()
    };
    let init = ask(1, "initialize", json!({ "protocolVersion": "2025-11-25" }));
    assert_eq!(init["protocolVersion"], "2025-11-25");
    assert_eq!(ask(2, "tools/list", json!({}))["tools"], tools);
    let call = ask(
        3,
        "tools/call",
        json!({ "name": "agent_call", "arguments": {} }),
    );
    assert_eq!(call["isError"], true);
    assert_eq!(ask(4, "server/discover", json!({})), json!({}));
    // it serves until stdin closes
    drop(stdin);
    assert!(child.wait().unwrap().success());
    std::fs::remove_dir_all(&dir).unwrap();
}
