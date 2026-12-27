//! How an http session starts: `server/discover` for a server that speaks MCP
//! 2026-07-28, and the `initialize` every other one always got.

mod support;

use std::sync::Arc;
use std::time::Duration;

use mcp_client::server::{Manager, State, Timings};
use serde_json::{Value, json};
use support::mcp_mock::{McpMock, echo_mock};
use support::{
    ECHO, FakeHost, WAIT, connect, connect_with, eventually, fast_timings, hi, server, tool,
};
use wiremock::matchers::body_partial_json;
use wiremock::{Mock, Request, ResponseTemplate};

fn open(mock: &McpMock) -> Value {
    json!({"mcpServers": {"srv": {"type": "http", "url": mock.url()}}})
}

fn keyed(mock: &McpMock) -> Value {
    json!({"mcpServers": {"srv": {"type": "http", "url": mock.url(),
        "auth": {"type": "bearer", "token": "secret://K"}}}})
}

async fn modern() -> McpMock {
    let mock = echo_mock().await;
    mock.stateless().await;
    mock
}

async fn settle(m: &Arc<Manager>, state: State) {
    let reached = m.wait_for("srv", state, WAIT).await;
    assert!(reached, "{}", server(m, "srv").await);
}

async fn modern_ready() -> (McpMock, Arc<FakeHost>, Arc<Manager>) {
    let mock = modern().await;
    let host = FakeHost::new();
    host.set_secret("secret://K", "k1");
    let m = connect(&host, keyed(&mock)).await;
    settle(&m, State::Ready).await;
    (mock, host, m)
}

#[tokio::test]
async fn a_2026_server_is_asked_once_for_itself_and_once_for_its_tools() {
    let (mock, host, m) = modern_ready().await;
    assert_eq!(host.call(ECHO, json!({"text": "x"})).await, Ok(hi()));
    assert_eq!(server(&m, "srv").await["protocol_version"], "2026-07-28");
    assert_eq!(mock.requests("server/discover").await.len(), 1);
    assert_eq!(mock.requests("tools/list").await.len(), 1);
    assert!(mock.requests("initialize").await.is_empty());
    m.reconnect("srv").await.unwrap();
    settle(&m, State::Ready).await;
    assert_eq!(mock.requests("tools/list").await.len(), 2, "listed anew");
}

#[tokio::test]
async fn a_change_right_after_the_subscription_is_not_missed() {
    let mock = modern().await;
    let answer =
        |body: &Value, result: Value| json!({"jsonrpc": "2.0", "id": body["id"], "result": result});
    Mock::given(body_partial_json(json!({"method": "server/discover"})))
        .respond_with(move |request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            ResponseTemplate::new(200).set_body_json(answer(
                &body,
                json!({"resultType": "complete", "supportedVersions": ["2026-07-28"],
                    "capabilities": {"tools": {"listChanged": true}},
                    "ttlMs": 0, "cacheScope": "public"}),
            ))
        })
        .with_priority(1)
        .mount(mock.server())
        .await;
    // Takes the subscription, says at once that the tools changed, and ends.
    Mock::given(body_partial_json(json!({"method": "subscriptions/listen"})))
        .respond_with(move |request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let meta = json!({"io.modelcontextprotocol/subscriptionId": body["id"]});
            let note = |method: &str, mut params: Value| {
                params["_meta"] = meta.clone();
                json!({"jsonrpc": "2.0", "method": method, "params": params})
            };
            let taken = json!({"notifications": {"toolsListChanged": true}});
            let events = [
                note("notifications/subscriptions/acknowledged", taken),
                note("notifications/tools/list_changed", json!({})),
                answer(&body, json!({"resultType": "complete", "_meta": meta})),
            ];
            let events: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
            ResponseTemplate::new(200).set_body_raw(events, "text/event-stream")
        })
        .up_to_n_times(1)
        .with_priority(1)
        .mount(mock.server())
        .await;
    let host = FakeHost::new();
    let m = connect(&host, open(&mock)).await;
    settle(&m, State::Ready).await;
    eventually("listed again for the change", || async {
        mock.requests("tools/list").await.len() == 2
    })
    .await;
    let received = mock.server().received_requests().await.unwrap();
    let methods: Vec<String> = received
        .iter()
        .filter_map(|r| serde_json::from_slice::<Value>(&r.body).ok())
        .filter_map(|b| b["method"].as_str().map(String::from))
        .collect();
    let order = ["server/discover", "subscriptions/listen", "tools/list"];
    assert_eq!(methods[..3], order, "{methods:?}");
}

#[tokio::test]
async fn a_legacy_server_gets_the_same_requests_as_before_after_one_probe() {
    let mock = McpMock::start().await;
    mock.tools(json!([tool("echo")])).await;
    let host = FakeHost::new();
    let m = connect(&host, open(&mock)).await;
    settle(&m, State::Ready).await;
    mock.wait_for_get_stream().await;
    let received = mock.server().received_requests().await.unwrap();
    let methods: Vec<String> = received
        .iter()
        .filter(|r| r.method.as_str() == "POST")
        .map(|r| serde_json::from_slice::<Value>(&r.body).unwrap())
        .map(|b| b["method"].as_str().unwrap().to_string())
        .collect();
    let expected = [
        "server/discover",
        "initialize",
        "notifications/initialized",
        "tools/list",
    ];
    assert_eq!(methods, expected);
    let init = &mock.requests("initialize").await[0]["params"];
    assert_eq!(init["protocolVersion"], "2025-11-25");
    assert!(init["capabilities"].get("elicitation").is_none(), "{init}");
    assert!(!mock.headers_of("initialize").await[0].contains_key("mcp-protocol-version"));
    assert_eq!(server(&m, "srv").await["protocol_version"], "2025-11-25");
}

#[tokio::test]
async fn a_server_silent_on_the_probe_connects_after_it_and_is_asked_once() {
    let mock = McpMock::start().await;
    mock.tools(json!([tool("echo")])).await;
    mock.delay("server/discover", Duration::from_secs(30)).await;
    let host = FakeHost::new();
    let discover = Duration::from_millis(100);
    let m = connect_with(
        &host,
        open(&mock),
        Timings {
            discover,
            ..fast_timings()
        },
    )
    .await;
    settle(&m, State::Ready).await;
    // An outage reconnects without waiting for the probe again.
    mock.http_status("tools/call", 503, &[]).await;
    assert!(host.call(ECHO, json!({})).await.is_err());
    eventually("a second session", || async {
        mock.requests("initialize").await.len() == 2
    })
    .await;
    settle(&m, State::Ready).await;
    assert_eq!(mock.requests("server/discover").await.len(), 1);
}

#[tokio::test]
async fn a_2026_server_slow_on_the_first_probe_connects_on_the_next() {
    for refuse_with_http in [false, true] {
        let mock = modern().await;
        if refuse_with_http {
            mock.http_status("initialize", 400, &[]).await;
        }
        mock.delay("server/discover", Duration::from_millis(400))
            .await;
        let host = FakeHost::new();
        let discover = Duration::from_millis(100);
        let timings = Timings {
            discover,
            ..fast_timings()
        };
        let m = connect_with(&host, open(&mock), timings).await;
        settle(&m, State::Ready).await;
        assert_eq!(server(&m, "srv").await["protocol_version"], "2026-07-28");
        assert_eq!(mock.requests("initialize").await.len(), 1);
    }
}

#[tokio::test]
async fn a_discover_answer_that_cannot_be_read_gets_an_initialize() {
    let mock = echo_mock().await;
    Mock::given(body_partial_json(json!({"method": "server/discover"})))
        .respond_with(|request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            // Without the `ttlMs` and `cacheScope` the version requires.
            ResponseTemplate::new(200).set_body_json(json!({"jsonrpc": "2.0", "id": body["id"],
                "result": {"resultType": "complete", "supportedVersions": ["2026-07-28"],
                    "capabilities": {"tools": {}}}}))
        })
        .with_priority(1)
        .mount(mock.server())
        .await;
    let host = FakeHost::new();
    let m = connect(&host, open(&mock)).await;
    settle(&m, State::Ready).await;
    assert_eq!(server(&m, "srv").await["protocol_version"], "2025-11-25");
}

#[tokio::test]
async fn an_outage_of_a_2026_server_is_an_outage_and_not_a_legacy_server() {
    let (mock, host, m) = modern_ready().await;
    mock.http_status("server/discover", 503, &[]).await;
    mock.http_status("tools/call", 503, &[]).await;
    assert!(host.call(ECHO, json!({})).await.is_err());
    settle(&m, State::Unavailable).await;
    eventually("tried again", || async {
        mock.requests("server/discover").await.len() >= 3
    })
    .await;
    mock.clear_http_status().await;
    settle(&m, State::Ready).await;
    assert!(mock.requests("initialize").await.is_empty());
}

/// Answers the next `times` of `method` with an internal error.
async fn breaks_on(mock: &McpMock, method: &str, times: u64) {
    Mock::given(body_partial_json(json!({ "method": method })))
        .respond_with(|request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let error = json!({"code": -32603, "message": "internal error"});
            ResponseTemplate::new(200)
                .set_body_json(json!({"jsonrpc": "2.0", "id": body["id"], "error": error}))
        })
        .up_to_n_times(times)
        .with_priority(1)
        .mount(mock.server())
        .await;
}

#[tokio::test]
async fn an_internal_error_does_not_cost_a_2026_server_its_forms() {
    let (mock, host, m) = modern_ready().await;
    breaks_on(&mock, "server/discover", 1).await;
    mock.http_status("tools/call", 503, &[]).await;
    assert!(host.call(ECHO, json!({})).await.is_err());
    eventually("asked again after the error", || async {
        mock.requests("server/discover").await.len() >= 3
    })
    .await;
    settle(&m, State::Ready).await;
    assert!(mock.requests("initialize").await.is_empty());
}

#[tokio::test]
async fn a_reconnect_finds_out_that_a_server_moved_back() {
    let (mock, _host, m) = modern_ready().await;
    mock.legacy().await;
    breaks_on(&mock, "server/discover", u64::MAX).await;
    m.reconnect("srv").await.unwrap();
    settle(&m, State::Ready).await;
    assert_eq!(server(&m, "srv").await["protocol_version"], "2025-11-25");
}

#[tokio::test]
async fn a_2026_server_that_wants_a_sign_in_for_the_probe_gets_one() {
    let challenge = [("www-authenticate", r#"Bearer realm="srv""#)];
    for refuse_with_http in [false, true] {
        let mock = modern().await;
        mock.http_status("server/discover", 401, &challenge).await;
        if refuse_with_http {
            mock.http_status("initialize", 400, &[]).await;
        }
        let m = connect(&FakeHost::new(), open(&mock)).await;
        settle(&m, State::NeedsLogin).await;
    }
    // One that takes an `initialize` from anyone connects as it always did,
    // also when it fails the first time.
    let mock = echo_mock().await;
    mock.http_status("server/discover", 401, &challenge).await;
    breaks_on(&mock, "initialize", 1).await;
    let m = connect(&FakeHost::new(), open(&mock)).await;
    settle(&m, State::Ready).await;
}

#[tokio::test]
async fn an_open_2026_server_that_refuses_a_key_is_auth_failed() {
    let mock = modern().await;
    mock.require_bearer("other").await;
    let host = FakeHost::new();
    host.set_secret("secret://K", "k1");
    let m = connect(&host, keyed(&mock)).await;
    settle(&m, State::AuthFailed).await;
    assert_eq!(
        server(&m, "srv").await["error"]["code"],
        "credential_rejected"
    );
}
