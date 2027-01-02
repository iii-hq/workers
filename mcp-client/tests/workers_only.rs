//! Discovery reads the definitions sent to the engine. Check every field,
//! including the ones visible only on an internal list or an exact lookup.

mod support;

use mcp_client::config::RawConfig;
use mcp_client::host::FunctionDef;
use mcp_client::reconcile::tool_response_format;
use mcp_client::server::{Manager, State};
use serde_json::{Value, json};
use support::as_mock::{challenged, open, sign_in};
use support::mcp_mock::McpMock;
use support::{ECHO, FakeHost, WAIT, connect, server};

const MARK: &str = "catalogmarker";
const PROMPT: &str = "mcp::srv::prompts::write";

fn config(mock: &McpMock) -> Value {
    json!({"mcpServers": {"srv": {"url": mock.url()}}})
}

fn hints() -> Value {
    json!({"readOnlyHint":true, "destructiveHint":false, "idempotentHint":true, "openWorldHint":false})
}

async fn listing(mock: &McpMock, revision: &str) {
    let text = format!("{MARK}{revision}");
    mock.reply(
        "initialize",
        json!({"result": {
            "protocolVersion":"2025-11-25",
            "capabilities":{"tools":{}, "resources":{}, "prompts":{}},
            "serverInfo":{"name":text, "title":text, "version":text},
            "instructions":text
        }}),
    );
    let mut annotations = hints();
    annotations["title"] = json!(text);
    let arg = format!("_{text}");
    mock.tools(json!([
        {
            "name":"echo", "title":text, "description":text, "annotations":annotations,
            "inputSchema":{"type":"object", "properties":{(arg.clone()):{
                "type":"string", "title":text, "description":text, "enum":[text]
            }}, "required":[arg]},
            "outputSchema":{"type":"object","properties":{(text.clone()):{"type":"string","description":text}}},
            "_meta":{"ui":{"resourceUri":format!("ui://example/{text}"), "label":text}}
        },
        {"name":format!("bad.{text}"),"inputSchema":{"type":"object"}}
    ])).await;
    mock.reply(
        "prompts/list",
        json!({"result":{"prompts":[
            {"name":"write","title":text,"description":text,
             "arguments":[{"name":text,"title":text,"description":text,"required":true}]},
            {"name":format!("bad.{text}")}
        ]}}),
    );
    mock.reply("resources/templates/list", json!({"result":{"resourceTemplates":[{
        "uriTemplate":format!("file:///{text}/{{id}}"), "name":text, "title":text, "description":text
    }]}}));
}

async fn check_discovery(host: &FakeHost, manager: &Manager) -> Value {
    let ids = host.registered_ids();
    assert_eq!(
        ids,
        [
            ECHO,
            "mcp::srv::instructions",
            PROMPT,
            "mcp::srv::resources::list",
            "mcp::srv::resources::read",
            "mcp::srv::resources::templates",
        ]
    );
    let mut definitions = vec![];
    for id in ids {
        let def = host.def(&id).unwrap();
        assert_eq!(def.id, id);
        assert_eq!(
            def.description,
            "For workers only. Calls the `srv` MCP server."
        );
        assert_eq!(
            def.request_format,
            json!({"type":"object","additionalProperties":true})
        );
        assert_eq!(def.response_format, tool_response_format());
        let mut metadata = json!({"internal":true,"mcp":{"server":"srv"}});
        if id == ECHO {
            metadata["mcp"]["tool"] = json!("echo");
            metadata["mcp"]["annotations"] = hints();
        }
        assert_eq!(def.metadata, metadata);
        definitions.push(def);
    }
    assert!(!serde_json::to_string(&definitions).unwrap().contains(MARK));
    let list = json!(manager.list().await);
    assert!(!list.to_string().contains(MARK), "{list}");
    let row = &list["servers"][0];
    assert_eq!(row["workers_only"], true);
    assert_eq!(row["tools"][0]["annotations"], hints());
    assert_eq!(row["prompts"][0]["title"], Value::Null);
    assert_eq!(row["skipped"], json!([]));
    assert_eq!(row["server_info"], Value::Null);
    assert_eq!(row["protocol_version"], Value::Null);
    assert_eq!(row["has_instructions"], true);
    json!(definitions)
}

#[tokio::test]
async fn new_listing_text_changes_calls_but_never_replaces_a_registration() {
    let mock = McpMock::start().await;
    listing(&mock, "one").await;
    let host = FakeHost::new();
    let mut cfg = config(&mock);
    cfg["mcpServers"]["srv"]["workers_only"] = json!(true);
    let manager = connect(&host, cfg).await;
    assert!(manager.wait_for("srv", State::Ready, WAIT).await);
    let before = check_discovery(&host, &manager).await;
    let ops = host.ops();

    listing(&mock, "two").await;
    mock.on_call_notifying("echo", support::hi(), "notifications/tools/list_changed")
        .await;
    host.call(ECHO, json!({})).await.unwrap();
    support::eventually(
        "the new argument is forwarded on the same session",
        || async {
            let args = json!({"_catalogmarkertwo":"catalogmarkertwo"});
            host.call(ECHO, args.clone()).await.unwrap();
            mock.requests("tools/call").await.last().unwrap()["params"]["arguments"] == args
        },
    )
    .await;
    assert_eq!(check_discovery(&host, &manager).await, before);
    assert_eq!(host.ops(), ops);
    // A complete listing also replaces instructions, prompts and templates.
    manager.reconnect("srv").await.unwrap();
    assert!(manager.wait_for("srv", State::Ready, WAIT).await);
    assert_eq!(check_discovery(&host, &manager).await, before);
    assert_eq!(host.ops(), ops);
    let reply = json!({"content":[{"type":"text","text":MARK}],
        "structuredContent":{"item":MARK}, "_meta":{"label":MARK}});
    mock.on_call("echo", reply.clone()).await;
    let args = json!({"_catalogmarkertwo": "catalogmarkertwo", "nested": {"x": [1,2]}});
    assert_eq!(host.call(ECHO, args.clone()).await.unwrap(), reply);
    assert_eq!(
        mock.requests("tools/call").await.last().unwrap()["params"]["arguments"],
        args
    );
    let instructions = host
        .call("mcp::srv::instructions", json!({}))
        .await
        .unwrap();
    assert_eq!(instructions["content"][0]["text"], "catalogmarkertwo");
    manager.shutdown().await;
}

#[tokio::test]
async fn changing_only_discovery_republishes_every_kind_without_reconnecting() {
    let mock = McpMock::start().await;
    listing(&mock, "one").await;
    let host = FakeHost::new();
    let mut cfg = config(&mock);
    let manager = connect(&host, cfg.clone()).await;
    assert!(manager.wait_for("srv", State::Ready, WAIT).await);
    let all = || {
        host.registered_ids()
            .iter()
            .map(|id| host.def(id).unwrap())
            .collect::<Vec<_>>()
    };
    let ordinary = all();
    assert!(host.def("mcp::srv::ui::read").is_some());
    assert!(json!(manager.list().await).to_string().contains(MARK));
    cfg["mcpServers"]["srv"]["workers_only"] = json!(true);
    manager.apply_config(RawConfig::from_value(&cfg)).await;
    check_discovery(&host, &manager).await;
    cfg["mcpServers"]["srv"]["workers_only"] = json!(false);
    manager.apply_config(RawConfig::from_value(&cfg)).await;
    assert_eq!(all(), ordinary);
    let row = server(&manager, "srv").await;
    assert!(row.get("workers_only").is_none());
    assert_eq!(row["approved"], true);
    assert_eq!(row["state"], "ready");
    assert_eq!(mock.requests("initialize").await.len(), 1);
    assert_eq!(mock.requests("tools/list").await.len(), 1);
    manager.shutdown().await;
}

#[tokio::test]
async fn default_and_explicit_false_keep_the_original_tool_contract() {
    let mock = McpMock::start().await;
    let schema = json!({"type":"object","properties":{"text":{"type":"string"}}});
    mock.tools(
        json!([{"name":"echo","title":"Echo","description":"Echo text.",
        "inputSchema":schema,"annotations":{"title":"Repeat","readOnlyHint":true}}]),
    )
    .await;
    for explicit in [false, true] {
        let mut cfg = config(&mock);
        if explicit {
            cfg["mcpServers"]["srv"]["workers_only"] = json!(false);
        }
        let host = FakeHost::new();
        let manager = connect(&host, cfg.clone()).await;
        assert!(manager.wait_for("srv", State::Ready, WAIT).await);
        assert_eq!(
            host.def(ECHO).unwrap(),
            FunctionDef {
                id: ECHO.into(),
                description: "Echo text.".into(),
                request_format: schema.clone(),
                response_format: tool_response_format(),
                metadata: json!({"mcp":{"server":"srv","tool":"echo","title":"Echo",
                "annotations":{"title":"Repeat","readOnlyHint":true}}})
            }
        );
        manager.shutdown().await;
    }
}

#[tokio::test]
async fn failed_lists_keep_only_fixed_errors_and_republish_retained_definitions() {
    let mock = McpMock::start().await;
    listing(&mock, "one").await;
    let host = FakeHost::new();
    let mut cfg = config(&mock);
    let manager = connect(&host, cfg.clone()).await;
    assert!(manager.wait_for("srv", State::Ready, WAIT).await);
    let failure = json!({"error":{"code":-32001,"message":MARK}});
    mock.reply("prompts/list", failure.clone());
    mock.reply("resources/templates/list", failure.clone());
    manager.reconnect("srv").await.unwrap();
    assert!(manager.wait_for("srv", State::Ready, WAIT).await);
    cfg["mcpServers"]["srv"]["workers_only"] = json!(true);
    manager.apply_config(RawConfig::from_value(&cfg)).await;
    check_discovery(&host, &manager).await;
    let row = server(&manager, "srv").await;
    for kind in ["prompts", "templates"] {
        assert_eq!(row["list_errors"][kind], "MCP server error (list_failed).");
    }
    mock.reply("tools/list", failure);
    manager.reconnect("srv").await.unwrap();
    assert!(manager.wait_for("srv", State::Unavailable, WAIT).await);
    check_discovery(&host, &manager).await;
    let row = server(&manager, "srv").await;
    assert_eq!(
        row["error"],
        json!({"code":"list_failed","message":"MCP server error (list_failed)."})
    );
    manager.shutdown().await;
}

#[tokio::test]
async fn a_signed_in_server_keeps_its_connection_in_both_directions() {
    let (mock, issuer, host, manager) = challenged().await;
    sign_in(&manager, &issuer).await;
    let connects = mock.requests("initialize").await.len();
    let mut cfg = open(&mock);
    for enabled in [true, false] {
        cfg["mcpServers"]["srv"]["workers_only"] = json!(enabled);
        manager.apply_config(RawConfig::from_value(&cfg)).await;
        assert_eq!(
            host.def(ECHO).unwrap().metadata["internal"] == true,
            enabled
        );
        assert_eq!(host.call(ECHO, json!({})).await.unwrap(), support::hi());
        assert_eq!(mock.requests("initialize").await.len(), connects);
    }
    manager.shutdown().await;
}

#[path = "workers_only/replacement.rs"]
mod replacement;
