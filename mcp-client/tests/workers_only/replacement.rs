use super::*;
use std::sync::Arc;

fn restricted(mock: &McpMock) -> Value {
    let mut cfg = config(mock);
    cfg["mcpServers"]["srv"]["workers_only"] = json!(true);
    cfg
}

async fn previous(host: &Arc<FakeHost>, a: &McpMock) -> Arc<Manager> {
    listing(a, "previous").await;
    let manager = connect(host, restricted(a)).await;
    assert!(manager.wait_for("srv", State::Ready, WAIT).await);
    assert!(host.def(PROMPT).is_some());
    manager
}

async fn publish(host: &FakeHost, manager: &Arc<Manager>, b: &McpMock) {
    manager
        .apply_config(RawConfig::from_value(&config(b)))
        .await;
    let defs: Vec<_> = host
        .registered_ids()
        .iter()
        .map(|id| host.def(id).unwrap())
        .collect();
    let after = json!({"functions": defs, "status":manager.list().await});
    assert!(
        !after.to_string().contains("catalogmarkerprevious"),
        "{after}"
    );
}

#[tokio::test]
async fn switching_off_before_the_replacement_lists_drops_the_previous_server() {
    let (a, b) = (McpMock::start().await, McpMock::start().await);
    let host = FakeHost::new();
    let manager = previous(&host, &a).await;
    listing(&b, "current").await;
    b.http_status("initialize", 503, &[]).await;
    support::apply(&manager, restricted(&b)).await;
    assert!(manager.wait_for("srv", State::Unavailable, WAIT).await);
    assert_eq!(host.def(ECHO).unwrap().metadata["internal"], true);
    publish(&host, &manager, &b).await;
    assert!(host.registered_ids().is_empty());
    b.clear_http_status().await;
    assert!(manager.wait_for("srv", State::Ready, WAIT).await);
    assert_eq!(host.def(ECHO).unwrap().description, "catalogmarkercurrent");
    assert_eq!(
        host.def(PROMPT).unwrap().description,
        "catalogmarkercurrent"
    );
    manager.shutdown().await;
}

#[tokio::test]
async fn failed_lists_on_the_replacement_drop_previous_prompts_and_templates() {
    let (a, b) = (McpMock::start().await, McpMock::start().await);
    let host = FakeHost::new();
    let manager = previous(&host, &a).await;
    listing(&b, "current").await;
    for method in ["prompts/list", "resources/templates/list"] {
        b.reply(
            method,
            json!({"error":{"code":-32001,"message":"listing failed"}}),
        );
    }
    support::apply(&manager, restricted(&b)).await;
    assert!(manager.wait_for("srv", State::Ready, WAIT).await);
    publish(&host, &manager, &b).await;
    assert_eq!(host.def(ECHO).unwrap().description, "catalogmarkercurrent");
    assert!(host.def(PROMPT).is_none());
    assert!(host.def("mcp::srv::resources::templates").is_none());
    let row = server(&manager, "srv").await;
    assert_eq!(row["prompts"], json!([]));
    assert!(row["list_errors"]["prompts"].is_string());
    manager.shutdown().await;
}

#[tokio::test]
async fn calls_during_the_replacement_prompt_list_report_connecting() {
    let (a, b) = (McpMock::start().await, McpMock::start().await);
    let host = FakeHost::new();
    let manager = previous(&host, &a).await;
    listing(&b, "current").await;
    b.delay("prompts/list", std::time::Duration::from_secs(2))
        .await;
    support::apply(&manager, restricted(&b)).await;
    support::eventually("B is listing prompts", || async {
        !b.requests("prompts/list").await.is_empty()
    })
    .await;
    let error = host.call(ECHO, json!({})).await.unwrap_err();
    assert!(
        error.starts_with("`srv` MCP unavailable (`connecting`)"),
        "{error}"
    );
    assert!(b.requests("tools/call").await.is_empty());
    manager.shutdown().await;
}
