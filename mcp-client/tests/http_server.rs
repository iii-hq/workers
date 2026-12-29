mod support;

use std::sync::Arc;
use std::time::Duration;

use mcp_client::config::RawConfig;
use mcp_client::reconcile::tool_response_format;
use mcp_client::server::{Manager, State};
use serde_json::{Value, json};
use support::mcp_mock::McpMock;
use support::{FakeHost, WAIT, connect, server};

fn cfg(entries: Value) -> Value {
    json!({ "mcpServers": entries })
}

fn tools() -> Value {
    json!([
        { "name": "echo", "description": "Echo the text. Second sentence.", "annotations": { "readOnlyHint": true },
          "inputSchema": { "$schema": "https://json-schema.org/draft/2020-12/schema", "type": "object",
                           "properties": { "text": { "type": "string" } }, "required": ["text"] } },
        { "name": "save_thing", "description": "Save a thing.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "fail", "description": "Always fails.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "bad.name", "description": "x", "inputSchema": { "type": "object" } }
    ])
}

async fn ready(mock: &McpMock) -> (Arc<FakeHost>, Arc<Manager>) {
    let host = FakeHost::new();
    let config = cfg(json!({"mock": {"type": "http", "url": mock.url()}}));
    let manager = connect(&host, config).await;
    assert!(
        manager.wait_for("mock", State::Ready, WAIT).await,
        "{}",
        server(&manager, "mock").await
    );
    (host, manager)
}

#[tokio::test]
async fn connects_lists_and_registers_tools() {
    let mock = McpMock::start().await;
    mock.tools(tools()).await;
    mock.instructions("Use echo first.").await;
    let (host, _manager) = ready(&mock).await;

    assert_eq!(
        host.registered_ids(),
        [
            "mcp::mock::echo",
            "mcp::mock::fail",
            "mcp::mock::instructions",
            "mcp::mock::save_thing"
        ]
    );
    let echo = host.def("mcp::mock::echo").unwrap();
    assert_eq!(echo.description, "Echo the text. Second sentence.");
    assert_eq!(
        echo.request_format,
        json!({"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]})
    );
    assert_eq!(echo.response_format, tool_response_format());
    // Which server stands behind the name: every tool of it says the same.
    let identity = echo.metadata["mcp"]["identity"].as_str().expect("one");
    let save = host.def("mcp::mock::save_thing").unwrap();
    assert_eq!(save.metadata["mcp"]["identity"], identity);
    assert_eq!(
        echo.metadata,
        json!({"mcp": {"server": "mock", "tool": "echo", "identity": identity,
            "annotations": {"readOnlyHint": true}}})
    );

    let init = &mock.requests("initialize").await[0]["params"];
    assert_eq!(init["protocolVersion"], "2025-11-25");
    // MCP Apps announced: a server may leave its views out for a client that does not.
    assert_eq!(
        init["capabilities"],
        json!({"extensions": {"io.modelcontextprotocol/ui": {"mimeTypes": ["text/html;profile=mcp-app"]}}})
    );
    assert_eq!(init["clientInfo"]["name"], "iii-mcp-client");
    assert_eq!(mock.requests("notifications/initialized").await.len(), 1);
    let listed = &mock.headers_of("tools/list").await[0];
    assert_eq!(listed["mcp-protocol-version"], "2025-11-25");
    assert!(
        listed["accept"].contains("text/event-stream")
            && listed["accept"].contains("application/json")
    );
    assert!(!listed.contains_key("authorization"));
}

/// What `echo` says of its server, once it is connected on `host`.
async fn said(host: &Arc<FakeHost>, mock: &McpMock) -> Option<String> {
    let config = cfg(json!({"mock": {"type": "http", "url": mock.url()}}));
    let manager = connect(host, config).await;
    assert!(manager.wait_for("mock", State::Ready, WAIT).await);
    let echo = host.def("mcp::mock::echo").unwrap();
    manager.shutdown().await;
    echo.metadata["mcp"]["identity"]
        .as_str()
        .map(str::to_string)
}

#[tokio::test]
async fn which_server_it_is_is_hashed_with_this_installations_own_key() {
    const KEY: &str = "secret://MCP_CLIENT_IDENTITY_KEY";
    let mock = McpMock::start().await;
    mock.tools(tools()).await;
    let host = FakeHost::new();
    let first = said(&host, &mock).await.expect("one");
    // The key stays, so a restart finds the same server.
    assert_eq!(said(&host, &mock).await.as_ref(), Some(&first));
    let other = said(&FakeHost::new(), &mock).await.expect("one");
    assert_ne!(other, first);

    // Without the key nothing is said, and the server works all the same.
    host.forbid(KEY);
    assert_eq!(said(&host, &mock).await, None);
    let broken = FakeHost::new();
    broken.set_secret(KEY, "not a key");
    assert_eq!(said(&broken, &mock).await, None);
}

#[tokio::test]
async fn two_that_make_the_key_at_once_end_with_the_same_one() {
    use mcp_client::identity_key::IdentityKey;
    let host = FakeHost::new();
    // Somebody else was faster.
    host.refuse_next_swap();
    let (one, two) = (IdentityKey::default(), IdentityKey::default());
    let (one, two) = tokio::join!(one.get(&*host), two.get(&*host));
    let tag = |key: Option<ring::hmac::Key>| ring::hmac::sign(&key.expect("a key"), b"garden");
    assert_eq!(tag(one).as_ref(), tag(two).as_ref());
}

#[tokio::test]
async fn servers_list_has_the_final_shape() {
    let mock = McpMock::start().await;
    mock.tools(tools()).await;
    mock.instructions("Use echo first.").await;
    let (host, manager) = ready(&mock).await;

    let list = serde_json::to_value(manager.list().await).unwrap();
    assert_eq!(list["stdio_enabled"], true);
    assert_eq!(
        list["callback_url"],
        "http://127.0.0.1:3111/mcp-client/oauth/callback"
    );
    assert_eq!(list["servers"].as_array().unwrap().len(), 1);
    let mut row = list["servers"][0].clone();
    let fields = row.as_object_mut().unwrap();
    let since = fields.remove("since").unwrap();
    assert!(since.as_u64().unwrap() > 1_700_000_000_000, "{since}");
    let fingerprint = fields.remove("fingerprint").unwrap();
    assert_eq!(fingerprint.as_str().unwrap().len(), 64);
    let reason = row["skipped"][0].as_object_mut().unwrap().remove("reason");
    assert!(reason.unwrap().is_string());
    assert_eq!(
        row,
        json!({
            "name": "mock",
            "transport": "http",
            "target": mock.url(),
            "auth": "none",
            "manual": true,
            "state": "ready",
            "stage": null,
            "error": null,
            "approved": true,
            "protocol_version": "2025-11-25",
            "server_info": {"name": "mock", "title": null, "version": "1.0.0"},
            "tools_listed": true,
            "tools": [
                {"name": "echo", "function_id": "mcp::mock::echo", "registered": true, "annotations": {"readOnlyHint": true}},
                {"name": "fail", "function_id": "mcp::mock::fail", "registered": true, "annotations": null},
                {"name": "save_thing", "function_id": "mcp::mock::save_thing", "registered": true, "annotations": null}
            ],
            "skipped": [{"kind": "tool", "name": "bad.name"}],
            "has_instructions": true,
            "capabilities": {"resources": false, "prompts": false},
            "resource_functions": [],
            "prompts": [],
            "list_errors": {"prompts": null, "templates": null},
            "login": null,
            "process": null
        })
    );

    host.set_http_port(Some(4555));
    host.drop_registration("mcp::mock::echo");
    let list = serde_json::to_value(manager.list().await).unwrap();
    assert_eq!(
        list["callback_url"],
        "http://127.0.0.1:4555/mcp-client/oauth/callback"
    );
    assert_eq!(list["servers"][0]["tools"][0]["name"], "echo");
    assert_eq!(list["servers"][0]["tools"][0]["registered"], false);
}

#[tokio::test]
async fn disabled_and_invalid_entries_do_not_connect_and_do_not_stop_the_others() {
    let idle = McpMock::start().await;
    let mock = McpMock::start().await;
    mock.tools(tools()).await;
    let host = FakeHost::new();
    let (pw, key) = ("pw-sentinel-7c1", "key-sentinel-9d2");
    let userinfo = format!("u:{pw}");
    let config = cfg(json!({
        "off": {"url": idle.url(), "disabled": true},
        "bad": {"url": "ftp://example.com/mcp"},
        "dollar": {"url": "https://example.com/${TENANT}/mcp"},
        "creds": {"url": format!("https://{userinfo}@host.example/mcp?api_key={key}#{key}")},
        "junk": {"url": format!("https://{userinfo}@[::1")},
        "ok": {"url": mock.url()}
    }));
    let manager = connect(&host, config).await;
    assert!(
        manager.wait_for("ok", State::Ready, WAIT).await,
        "{}",
        server(&manager, "ok").await
    );

    let off = server(&manager, "off").await;
    assert_eq!(off["state"], "disabled", "{off}");
    assert_eq!(off["stage"], Value::Null, "{off}");
    assert_eq!(off["error"], Value::Null, "{off}");
    for name in ["bad", "dollar", "creds", "junk"] {
        let r = server(&manager, name).await;
        assert_eq!(r["state"], "config_error", "{r}");
        assert_eq!(r["stage"], "config", "{r}");
        assert_eq!(r["error"]["code"], "invalid_config", "{r}");
        assert_eq!(r["tools_listed"], false, "{r}");
    }
    let dollar = server(&manager, "dollar").await;
    assert!(
        dollar["error"]["message"]
            .as_str()
            .unwrap()
            .contains("env://"),
        "{dollar}"
    );
    assert_eq!(dollar["target"], "https://example.com/${TENANT}/mcp");
    let creds = server(&manager, "creds").await;
    assert_eq!(creds["target"], "https://host.example/mcp", "{creds}");
    assert_eq!(server(&manager, "junk").await["target"], "");
    let list = serde_json::to_string(&manager.list().await).unwrap();
    assert!(!list.contains(pw) && !list.contains(key), "{list}");
    assert_eq!(idle.request_count().await, 0);
    assert!(!host.registered_ids().is_empty());
    assert!(
        host.registered_ids()
            .iter()
            .all(|id| id.starts_with("mcp::ok::"))
    );
}

#[tokio::test]
async fn applying_the_same_config_twice_does_not_reconnect() {
    let mock = McpMock::start().await;
    let (_host, manager) = ready(&mock).await;
    let config = cfg(json!({"mock": {"type": "http", "url": mock.url()}}));
    manager.apply_config(RawConfig::from_value(&config)).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(mock.requests("initialize").await.len(), 1);
    assert_eq!(server(&manager, "mock").await["state"], "ready");
}

#[tokio::test]
async fn call_strips_engine_keys_and_translates_the_result() {
    let mock = McpMock::start().await;
    mock.tools(tools()).await;
    mock.instructions("Use echo first.").await;
    mock.on_call("echo", json!({"content": [{"type": "text", "text": "hi"}]}))
        .await;
    let (host, _manager) = ready(&mock).await;

    let out = host
        .call(
            "mcp::mock::echo",
            json!({ "text": "hi", "_caller_worker_id": "w1" }),
        )
        .await;
    assert_eq!(
        out,
        Ok(json!({ "content": [{ "type": "text", "text": "hi" }] }))
    );
    let sent = &mock.requests("tools/call").await[0]["params"];
    assert_eq!(sent["name"], "echo");
    assert_eq!(sent["arguments"], json!({ "text": "hi" }));

    host.call("mcp::mock::echo", json!("not an object"))
        .await
        .unwrap();
    let sent = &mock.requests("tools/call").await[1]["params"];
    assert_eq!(sent["arguments"], json!({}));

    assert_eq!(
        host.call("mcp::mock::instructions", json!({})).await,
        Ok(json!({ "content": [{ "type": "text", "text": "Use echo first." }] }))
    );
}

#[tokio::test]
async fn tool_errors_come_back_as_err() {
    let mock = McpMock::start().await;
    mock.tools(tools()).await;
    mock.on_call(
        "fail",
        json!({"content": [{"type": "text", "text": "boom"}], "isError": true}),
    )
    .await;
    mock.on_call_error("echo", -32602, "team is required").await;
    mock.on_call_error("save_thing", -32000, "nope").await;
    let (host, manager) = ready(&mock).await;

    assert_eq!(
        host.call("mcp::mock::fail", json!({})).await,
        Err("boom".into())
    );
    assert_eq!(
        host.call("mcp::mock::echo", json!({"text": "x"})).await,
        Err("invalid_argument: team is required".into())
    );
    assert_eq!(
        host.call("mcp::mock::save_thing", json!({})).await,
        Err("MCP error -32000: nope".into())
    );
    assert_eq!(server(&manager, "mock").await["state"], "ready");
}

#[tokio::test]
async fn a_huge_error_message_and_huge_instructions_are_cut() {
    let mock = McpMock::start().await;
    mock.tools(tools()).await;
    mock.instructions(&"i".repeat(300_000)).await;
    mock.on_call_error("save_thing", -32000, &"x".repeat(300_000))
        .await;
    let (host, _manager) = ready(&mock).await;

    let error = host
        .call("mcp::mock::save_thing", json!({}))
        .await
        .unwrap_err();
    let prefix = "MCP error -32000: ";
    assert_eq!(error, format!("{prefix}{}", "x".repeat(4096)));
    let out = host
        .call("mcp::mock::instructions", json!({}))
        .await
        .unwrap();
    let text = out["content"][0]["text"].as_str().unwrap();
    assert!(
        text.ends_with("\ninstructions cut at 120 KiB"),
        "{}",
        &text[text.len() - 40..]
    );
    assert!(text.len() < 123_000, "{}", text.len());
}

#[tokio::test]
async fn a_call_past_the_limit_says_outcome_unknown() {
    let mock = McpMock::start().await;
    mock.tools(tools()).await;
    mock.on_call("echo", json!({"content": []})).await;
    mock.delay("tools/call", Duration::from_secs(3)).await;
    let (host, manager) = ready(&mock).await;

    let error = host
        .call("mcp::mock::echo", json!({"text": "x"}))
        .await
        .unwrap_err();
    assert!(
        error.contains("outcome unknown: check before retrying a write"),
        "{error}"
    );
    assert_eq!(server(&manager, "mock").await["state"], "ready");
}

fn bearer(mock: &McpMock) -> Value {
    json!({"url": mock.url(), "auth": {"type": "bearer", "token": "secret://MOCK_KEY"}})
}

async fn settle(manager: &Arc<Manager>, name: &str, state: State) -> Value {
    let reached = manager.wait_for(name, state, WAIT).await;
    let row = server(manager, name).await;
    assert!(reached, "{row}");
    row
}

#[tokio::test]
async fn bearer_and_headers_are_sent_and_never_listed() {
    let mock = McpMock::start().await;
    mock.tools(tools()).await;
    mock.on_call("echo", json!({"content": []})).await;
    let host = FakeHost::new();
    host.set_secret("secret://MOCK_KEY", "tok-123");
    host.set_secret("env://WS_KEY", "k-9");
    let mut entry = bearer(&mock);
    entry["headers"] = json!({"X-API-Key": "env://WS_KEY", "X-Workspace": "acme"});
    let manager = connect(&host, cfg(json!({ "mock": entry }))).await;
    settle(&manager, "mock", State::Ready).await;
    host.call("mcp::mock::echo", json!({"text": "x"}))
        .await
        .unwrap();

    for method in ["initialize", "tools/list", "tools/call"] {
        let headers = &mock.headers_of(method).await[0];
        assert_eq!(headers["authorization"], "Bearer tok-123", "{method}");
        assert_eq!(headers["x-api-key"], "k-9", "{method}");
        assert_eq!(headers["x-workspace"], "acme", "{method}");
    }
    let listed = serde_json::to_string(&manager.list().await).unwrap();
    assert!(
        !listed.contains("tok-123") && !listed.contains("k-9"),
        "{listed}"
    );
    assert_eq!(server(&manager, "mock").await["auth"], "bearer");
}

#[tokio::test]
async fn secret_errors_map_to_states_and_send_nothing() {
    let mock = McpMock::start().await;
    let config = cfg(json!({ "mock": bearer(&mock) }));

    let host = FakeHost::new();
    let manager = connect(&host, config.clone()).await;
    let r = settle(&manager, "mock", State::ConfigError).await;
    assert_eq!(r["stage"], "secret", "{r}");
    assert_eq!(r["error"]["code"], "secret_missing", "{r}");
    let message = r["error"]["message"].as_str().unwrap();
    assert!(message.contains("`secret://MOCK_KEY`"), "{message}");

    let host = FakeHost::new();
    host.set_secret("secret://MOCK_KEY", "tok-123");
    host.forbid("secret://MOCK_KEY");
    let manager = connect(&host, config).await;
    let r = settle(&manager, "mock", State::ConfigError).await;
    assert_eq!(r["stage"], "secret", "{r}");
    assert_eq!(r["error"]["code"], "secret_not_shared", "{r}");
    let message = r["error"]["message"].as_str().unwrap();
    assert!(message.contains("`mcp-client`"), "{message}");

    assert_eq!(mock.request_count().await, 0);
}

#[tokio::test]
async fn a_401_is_needs_login_without_auth_and_auth_failed_with_a_credential() {
    let mock = McpMock::start().await;
    mock.http_status(
        "initialize",
        401,
        &[(
            "WWW-Authenticate",
            r#"Bearer resource_metadata="http://127.0.0.1/.well-known/oauth-protected-resource""#,
        )],
    )
    .await;
    let host = FakeHost::new();
    host.set_secret("secret://MOCK_KEY", "tok-123");
    let manager = connect(
        &host,
        cfg(json!({
            "auto": {"url": mock.url()},
            "keyed": bearer(&mock),
            "hdr": {"url": mock.url(), "headers": {"X-API-Key": "secret://MOCK_KEY"}}
        })),
    )
    .await;

    let auto = settle(&manager, "auto", State::NeedsLogin).await;
    assert_eq!(auto["stage"], "authorize", "{auto}");
    assert_eq!(auto["auth"], "oauth", "{auto}");
    assert_eq!(
        auto["error"],
        json!({"code": "login_required", "message": "sign-in required, an operator must sign in on the MCP client page"})
    );
    let rejected = json!({"code": "credential_rejected", "message": "credential rejected, an operator must fix `secret://MOCK_KEY`"});
    let keyed = settle(&manager, "keyed", State::AuthFailed).await;
    assert_eq!(keyed["stage"], "authorize", "{keyed}");
    assert_eq!(keyed["auth"], "bearer", "{keyed}");
    assert_eq!(keyed["error"], rejected);
    let hdr = settle(&manager, "hdr", State::AuthFailed).await;
    assert_eq!(hdr["auth"], "header", "{hdr}");
    assert_eq!(hdr["error"], rejected);
    assert!(host.registered_ids().is_empty());

    mock.http_status("initialize", 401, &[]).await;
    let host = FakeHost::new();
    let manager = connect(&host, cfg(json!({"plain": {"url": mock.url()}}))).await;
    let plain = settle(&manager, "plain", State::AuthFailed).await;
    assert_eq!(plain["auth"], "none", "{plain}");
    assert_eq!(
        plain["error"],
        json!({"code": "credential_rejected", "message": "plain answered 401 and offers no sign-in"})
    );
}

#[tokio::test]
async fn a_connect_error_never_carries_a_resolved_value() {
    let host = FakeHost::new();
    host.set_secret(
        "secret://MOCK_URL",
        "http://127.0.0.1:1/mcp?key=tok-123-sentinel",
    );
    let manager = connect(&host, cfg(json!({"m": {"url": "secret://MOCK_URL"}}))).await;
    let r = settle(&manager, "m", State::Unavailable).await;
    assert_eq!(r["stage"], "connect", "{r}");
    assert_eq!(r["error"]["code"], "connect_failed", "{r}");
    assert_eq!(r["target"], "secret://MOCK_URL", "{r}");
    let message = r["error"]["message"].as_str().unwrap();
    assert!(
        message.starts_with("could not reach secret://MOCK_URL: "),
        "{message}"
    );
    assert!(
        !r.to_string().contains("sentinel") && !r.to_string().contains("127.0.0.1:1"),
        "{r}"
    );
}

#[tokio::test]
async fn a_url_reference_that_resolves_to_plain_http_is_refused() {
    let host = FakeHost::new();
    host.set_secret("secret://MOCK_URL", "http://mcp.example.com/mcp");
    let manager = connect(&host, cfg(json!({"m": {"url": "secret://MOCK_URL"}}))).await;
    let r = settle(&manager, "m", State::ConfigError).await;
    assert_eq!(r["stage"], "secret", "{r}");
    assert_eq!(r["error"]["code"], "invalid_config", "{r}");
    assert_eq!(
        r["error"]["message"],
        "the address stored in `secret://MOCK_URL` must be https, or http on a loopback host"
    );
    assert!(!r.to_string().contains("mcp.example.com"), "{r}");
}

#[tokio::test]
async fn a_url_secret_is_scrubbed_in_its_normalized_form() {
    let mock = McpMock::start().await;
    mock.tools(tools()).await;
    let base = mock.url().trim_end_matches("/mcp").to_string();
    let host = FakeHost::new();
    // reqwest prints it as `<base>/?api_key=…`, which the stored text is not.
    host.set_secret("secret://MOCK_URL", &format!("{base}?api_key=SENTINEL-KEY"));
    let manager = connect(&host, cfg(json!({"m": {"url": "secret://MOCK_URL"}}))).await;
    settle(&manager, "m", State::Ready).await;

    drop(mock);
    let error = host
        .call("mcp::m::echo", json!({"text": "x"}))
        .await
        .unwrap_err();
    assert!(!error.contains("SENTINEL-KEY"), "{error}");
    let listed = serde_json::to_string(&manager.list().await).unwrap();
    assert!(!listed.contains("SENTINEL-KEY"), "{listed}");
}

/// What is registered for a server with an app, written down for whoever reads
/// it: the harness's `tests/app_picture_engine.rs` registers just this in its
/// place. `UPDATE_GOLDENS=1` writes it anew.
#[tokio::test]
async fn what_the_harness_reads_of_a_server_with_an_app() {
    let mock = McpMock::start().await;
    mock.with_resources().await;
    mock.tools(json!([
        {"name": "beds", "inputSchema": {"type": "object"},
            "_meta": {"ui": {"resourceUri": "ui://garden/beds.html"}}},
        {"name": "water", "inputSchema": {"type": "object"}}
    ]))
    .await;
    let host = FakeHost::new();
    let config = cfg(json!({"garden": {"type": "http", "url": mock.url()}}));
    let manager = connect(&host, config).await;
    assert!(manager.wait_for("garden", State::Ready, WAIT).await);
    let identity = host.def("mcp::garden::beds").unwrap().metadata["mcp"]["identity"].clone();
    let registered: Vec<Value> = host
        .registered_ids()
        .iter()
        .map(|id| {
            let mut def = host.def(id).unwrap();
            // The hash is this installation's own.
            if let Some(said) = def.metadata["mcp"].get_mut("identity") {
                assert_eq!(*said, identity, "{id}");
                *said = json!("IDENTITY");
            }
            json!({"id": id, "request_format": def.request_format, "metadata": def.metadata})
        })
        .collect();
    let written = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/server_with_an_app.json"
    );
    let now = format!("{:#}\n", Value::Array(registered));
    if std::env::var_os("UPDATE_GOLDENS").is_some() {
        std::fs::write(written, &now).unwrap();
    }
    let kept = std::fs::read_to_string(written).unwrap_or_default();
    assert_eq!(
        kept.replace("\r\n", "\n"),
        now,
        "UPDATE_GOLDENS=1 writes it"
    );
}

#[tokio::test]
async fn a_server_nobody_can_name_gives_no_page_to_who_asks_for_one_by_name() {
    let mock = McpMock::start().await;
    mock.tools(json!([{"name": "draw", "inputSchema": {"type": "object"},
        "_meta": {"ui": {"resourceUri": "ui://mock/app.html"}}}]))
        .await;
    mock.on_read(
        "ui://mock/app.html",
        json!({"contents": [{"uri": "ui://mock/app.html",
            "mimeType": "text/html;profile=mcp-app", "text": "<p>Beds"}]}),
    )
    .await;
    let host = FakeHost::new();
    host.forbid("secret://MCP_CLIENT_IDENTITY_KEY");
    let config = cfg(json!({"mock": {"type": "http", "url": mock.url()}}));
    let manager = connect(&host, config).await;
    assert!(manager.wait_for("mock", State::Ready, WAIT).await);
    let draw = host.def("mcp::mock::draw").unwrap();
    assert_eq!(draw.metadata["mcp"].get("identity"), None);

    for named in [json!(7), Value::Null, json!("one"), json!([]), json!("")] {
        let asked = json!({"uri": "ui://mock/app.html", "identity": named});
        let refused = host.call("mcp::mock::ui::read", asked).await.unwrap_err();
        assert!(refused.starts_with("another_server"), "{named}: {refused}");
    }
    assert!(mock.requests("resources/read").await.is_empty());
    // Whoever names nobody reads it as before.
    let asked = json!({"uri": "ui://mock/app.html"});
    let view = host.call("mcp::mock::ui::read", asked).await.unwrap();
    assert_eq!(view["text"], "<p>Beds");
}

#[tokio::test]
async fn a_server_s_view_is_kept_and_read_whole_through_ui_read() {
    let mock = McpMock::start().await;
    mock.tools(json!([
        {"name": "draw", "inputSchema": {"type": "object"}, "_meta": {"ui": {"resourceUri": "ui://mock/app.html"}}},
        {"name": "save", "inputSchema": {"type": "object"}, "_meta": {"ui": {"visibility": ["app"]}}}
    ]))
    .await;
    let html = format!("<!doctype html>{}", "x".repeat(300_000));
    mock.on_read(
        "ui://mock/app.html",
        json!({"contents": [{"uri": "ui://mock/app.html", "mimeType": "text/html;profile=mcp-app", "text": html, "_meta": {"ui": {"prefersBorder": true}}}]}),
    )
    .await;
    mock.on_call(
        "draw",
        json!({"content": [{"type": "text", "text": "drawn"}], "structuredContent": {"id": "c-1"}}),
    )
    .await;
    let (host, _manager) = ready(&mock).await;

    assert_eq!(
        host.def("mcp::mock::draw").unwrap().metadata["ui_read"],
        json!("mcp::mock::ui::read")
    );
    let view = host
        .call("mcp::mock::ui::read", json!({"uri": "ui://mock/app.html"}))
        .await
        .unwrap();
    assert_eq!(view["text"].as_str().unwrap().len(), html.len());
    assert_eq!(view["_meta"], json!({"ui": {"prefersBorder": true}}));
    // Asked for one server's page, it reads no other's.
    let identity = host.def("mcp::mock::draw").unwrap().metadata["mcp"]["identity"].clone();
    let from = |identity: Value| {
        let asked = json!({"uri": "ui://mock/app.html", "identity": identity});
        host.call("mcp::mock::ui::read", asked)
    };
    assert_eq!(from(identity).await, Ok(view));
    let reads = mock.requests("resources/read").await.len();
    for other in [json!("another"), json!(""), Value::Null, json!(7)] {
        let refused = from(other.clone()).await.unwrap_err();
        assert!(refused.starts_with("another_server"), "{other}: {refused}");
    }
    assert_eq!(mock.requests("resources/read").await.len(), reads);
    let refused = host
        .call(
            "mcp::mock::ui::read",
            json!({"uri": "https://example.com/x"}),
        )
        .await
        .unwrap_err();
    assert!(refused.contains("ui://"), "{refused}");
    let drawn = host.call("mcp::mock::draw", json!({})).await.unwrap();
    assert_eq!(drawn["structuredContent"], json!({"id": "c-1"}));
}
