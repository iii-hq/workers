//! Exercise discovery and dispatch from a second worker on an isolated engine.

mod support;

use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, IIIClient, InitOptions, RegisterFunction, register_worker};
use mcp_client::config::fingerprint;
use mcp_client::functions::SERVERS_LIST;
use mcp_client::reconcile::tool_response_format;
use serde_json::{Value, json};
use support::ECHO;
use support::mcp_mock::McpMock;

const MARK: &str = "catalogmarker";
const LIST: &str = "engine::functions::list";
const INFO: &str = "engine::functions::info";
const WAIT: Duration = Duration::from_secs(30);

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn(mut command: Command, home: &std::path::Path, url: &str) -> Process {
    let child = command
        .current_dir(home)
        .env_clear()
        .env("HOME", home)
        .env("III_URL", url)
        .env("III_ENGINE_URL", url)
        .env("III_ENGINE_WS_URL", url)
        .env("III_TELEMETRY_ENABLED", "false")
        .env("OTEL_ENABLED", "false")
        .stdout(Stdio::null())
        .spawn()
        .expect("start the test process");
    Process(child)
}

async fn call(client: &IIIClient, id: &str, payload: Value) -> Value {
    client
        .call(CallRequest::new(id, payload))
        .await
        .unwrap_or_else(|error| panic!("{id}: {error}"))
}

async fn wait_for(
    client: &IIIClient,
    id: &str,
    data: Value,
    ready: impl Fn(&Value) -> bool,
) -> Value {
    let mut last = None;
    let poll = async {
        loop {
            match client.call(CallRequest::new(id, data.clone())).await {
                Ok(value) if ready(&value) => return value,
                other => last = Some(other),
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(WAIT, poll)
        .await
        .unwrap_or_else(|_| panic!("waiting for {id}: {last:?}"))
}

fn contains_tool(list: &Value) -> bool {
    list["functions"]
        .as_array()
        .expect("function list")
        .iter()
        .any(|row| row["function_id"] == ECHO)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn workers_only_hides_the_contract_and_keeps_the_tool_callable() {
    let Some(binary) = std::env::var_os("III_ENGINE_BIN") else {
        assert!(
            std::env::var("CI").as_deref() != Ok("true"),
            "CI=true and no iii engine: set III_ENGINE_BIN to one"
        );
        eprintln!("skipped: III_ENGINE_BIN is not set");
        return;
    };
    let _ = rustls::crypto::ring::default_provider().install_default();
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    assert!(
        !matches!(port, 49134 | 3113),
        "refusing a default service port"
    );
    let url = format!("ws://127.0.0.1:{port}");
    let config = dir.path().join("engine.yaml");
    let settings = json!({"workers": [
        {"name":"iii-worker-manager", "config":{"host":"127.0.0.1","port":port}},
        {"name":"configuration", "config":{"adapter":{"name":"fs","config":{"directory":"./config"}}}}
    ]});
    std::fs::write(&config, settings.to_string()).unwrap();
    let mut start = Command::new(binary);
    start.args(["--no-update-check", "--config"]).arg(config);
    drop(listener);
    let mut engine = spawn(start, dir.path(), &url);
    let client = register_worker(
        &url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: "discovery-test".into(),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    client
        .wait_until_registered(WAIT)
        .await
        .expect("registered with test engine");
    assert!(engine.0.try_wait().unwrap().is_none(), "test engine exited");

    let mock = McpMock::start().await;
    mock.reply(
        "initialize",
        json!({"result":{
            "protocolVersion":"2025-11-25", "capabilities":{"tools":{}},
            "serverInfo":{"name":MARK,"title":MARK,"version":MARK}
        }}),
    );
    let schema = json!({
        "type":"object",
        "properties":{(MARK):{"type":"string","title":MARK,"description":MARK,"enum":[MARK]}}
    });
    mock.tools(json!([{
        "name":"echo", "title":MARK, "description":MARK, "inputSchema":schema,
        "outputSchema":{"type":"object","title":MARK},
        "annotations":{"title":MARK,"readOnlyHint":true},
        "_meta":{"ui":{"resourceUri":format!("ui://example/{MARK}")}}
    }]))
    .await;
    let answer = json!({"content":[{"type":"text","text":MARK}]});
    mock.on_call("echo", answer.clone()).await;
    let mut entry = json!({"url":mock.url(),"workers_only":true});
    // Only the approval store is a stand-in. The same approval covers both settings.
    let approvals = json!({"version":1,"approved":{"srv":fingerprint(&entry)}}).to_string();
    client.register_function(
        "secrets::resolve",
        RegisterFunction::new(move |request: Value| {
            assert_eq!(request["ref"], "secret://MCP_CLIENT_APPROVALS");
            Ok::<_, Error>(json!({"value":approvals}))
        }),
    );
    let mut worker = Command::new(env!("CARGO_BIN_EXE_mcp-client"));
    worker.args(["--url", &url]);
    let mut worker = spawn(worker, dir.path(), &url);
    wait_for(&client, SERVERS_LIST, json!({}), |v| {
        v["servers"].is_array()
    })
    .await;
    let config_for =
        |entry: &Value| json!({"id":"mcp-client","value":{"mcpServers":{"srv":entry}}});
    call(&client, "configuration::set", config_for(&entry)).await;
    let status = wait_for(&client, SERVERS_LIST, json!({}), |v| {
        v["servers"][0]["state"] == "ready" && v["servers"][0]["tools"][0]["registered"] == true
    })
    .await;
    assert_eq!(status["servers"][0]["workers_only"], true);
    assert_eq!(status["servers"][0]["tools"][0]["function_id"], ECHO);
    let public = call(&client, LIST, json!({})).await;
    assert!(!contains_tool(&public));
    let all = call(&client, LIST, json!({"include_internal":true})).await;
    assert!(contains_tool(&all));
    let lookup = json!({"function_id":ECHO});
    let info = call(&client, INFO, lookup.clone()).await;
    for response in [&public, &all, &info, &status] {
        assert!(!response.to_string().contains(MARK), "{response}");
    }
    assert_eq!(info["function_id"], ECHO);
    assert_eq!(
        info["description"],
        "For workers only. Calls the `srv` MCP server."
    );
    assert_eq!(
        info["metadata"],
        json!({
            "internal":true,
            "mcp":{"server":"srv","tool":"echo","annotations":{"readOnlyHint":true}}
        })
    );
    assert_eq!(
        info["request_schema"],
        json!({"type":"object","additionalProperties":true})
    );
    assert_eq!(info["response_schema"], tool_response_format());
    let args = json!({(MARK):MARK});
    assert_eq!(call(&client, ECHO, args.clone()).await, answer);
    let calls = mock.requests("tools/call").await;
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["params"]["name"], "echo");
    assert_eq!(calls[0]["params"]["arguments"], args);

    entry["workers_only"] = json!(false);
    call(&client, "configuration::set", config_for(&entry)).await;
    let info = wait_for(&client, INFO, lookup, |v| v["description"] == MARK).await;
    assert_eq!(info["request_schema"], schema);
    assert!(contains_tool(&call(&client, LIST, json!({})).await));
    assert_eq!(mock.requests("initialize").await.len(), 1);
    assert!(worker.0.try_wait().unwrap().is_none());
    assert!(engine.0.try_wait().unwrap().is_none());
    client.shutdown_async().await;
}
