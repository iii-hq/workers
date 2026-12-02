//! `provider-antigravity mcp-stub <tools.json>`, the stdio MCP server agy
//! launches for a turn that offers functions, run as agy runs it.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// The running stub and its directory: killed, reaped and removed however the test ends.
struct Stub {
    child: Child,
    dir: PathBuf,
}

impl Drop for Stub {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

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
    let child = Command::new(env!("CARGO_BIN_EXE_provider-antigravity"))
        .arg("mcp-stub")
        .arg(&file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stub = Stub { child, dir };
    let mut stdin = stub.child.stdin.take().unwrap();
    // Read on a thread, so a stub that stays alive but silent fails the test instead of hanging it.
    let (lines, replies) = mpsc::channel();
    let stdout = BufReader::new(stub.child.stdout.take().unwrap());
    std::thread::spawn(move || {
        stdout
            .lines()
            .map_while(Result::ok)
            .try_for_each(|line| lines.send(line))
    });
    let mut ask = |id: u64, method: &str, params: Value| -> Value {
        let request = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        writeln!(stdin, "{request}").unwrap();
        // stdout carries only the protocol: the next line is the answer
        let Ok(line) = replies.recv_timeout(Duration::from_secs(10)) else {
            panic!("mcp-stub gave no reply to {method}");
        };
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], id);
        reply
            .get("result")
            .cloned()
            .unwrap_or_else(|| reply["error"].clone())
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
    assert_eq!(ask(5, "ping", json!({})), json!({}));
    assert_eq!(ask(6, "resources/list", json!({}))["code"], -32601);
    // it serves until stdin closes
    drop(stdin);
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = stub.child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "mcp-stub ignored stdin EOF");
        std::thread::sleep(Duration::from_millis(25));
    };
    assert!(status.success());
}
