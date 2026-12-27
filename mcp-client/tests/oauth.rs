mod support;

use std::sync::Arc;
use std::time::Duration;

use mcp_client::config::RawConfig;
use mcp_client::functions::{
    CallbackOutcome, CallbackRequest, HttpReply, SecretChange, callback_page, handle_callback,
};
use mcp_client::host::EventKind;
use mcp_client::server::{Manager, State};
use serde_json::{Value, json};
use support::as_mock::{
    AsMock, age_stored_token, challenged, frame, oauth, query, refreshes, sign_in, stored, with,
};
use support::mcp_mock::{McpMock, echo_mock};
use support::{
    ECHO, FakeHost, WAIT, connect, connect_unapproved, connect_with, eventually, fast_timings, hi,
    server, unregistered,
};

const NONE_WAITING: &str = "no sign-in is waiting for this address; start again";
const SIGN_IN: &str = "sign-in required, an operator must sign in on the MCP client page";
const ISS_REFUSED: &str =
    "sign-in refused: the answer did not come from the expected authorization server";
/// How long the mock holds back a refresh answer in the race tests.
const HOLD: Duration = Duration::from_millis(400);

async fn settle(m: &Arc<Manager>, name: &str, state: State) -> Value {
    let reached = m.wait_for(name, state, WAIT).await;
    let row = server(m, name).await;
    assert!(reached, "{row}");
    row
}

/// The whole reply, for comparing one with `callback_page(<outcome>)`.
fn whole(reply: &HttpReply) -> Value {
    serde_json::to_value(reply).unwrap()
}

fn page(outcome: CallbackOutcome) -> Value {
    whole(&callback_page(outcome))
}

/// The callback address a provider sends for a denial of `authorize_url`'s
/// sign-in: its `state`, `error=access_denied`, `iss` and a description.
fn denial(as_mock: &AsMock, authorize_url: &str) -> String {
    let good = as_mock.authorize_redirect(authorize_url);
    let no_code = with(&good, "code", None);
    let denied = with(&no_code, "error", Some("access_denied"));
    with(&denied, "error_description", Some("The user said no"))
}

fn refresh_token(host: &FakeHost) -> String {
    let saved = stored(host);
    saved["credentials"]["token_response"]["refresh_token"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// Starts a call whose refresh the mock holds back by `HOLD`; returns once
/// that refresh reached the mock.
async fn call_mid_refresh(
    host: &Arc<FakeHost>,
    as_mock: &AsMock,
) -> tokio::task::JoinHandle<Result<Value, String>> {
    as_mock.hold_refresh(HOLD).await;
    age_stored_token(host);
    let h = host.clone();
    let call = tokio::spawn(async move { h.call(ECHO, json!({})).await });
    eventually("the refresh reached the mock", || async {
        refreshes(&as_mock.token_requests().await) == 1
    })
    .await;
    call
}

#[tokio::test]
async fn a_challenge_asks_for_sign_in_and_starts_nothing() {
    let (_mock, as_mock, _host, m) = challenged().await;
    let row = server(&m, "srv").await;
    assert_eq!(row["auth"], "oauth", "{row}");
    assert_eq!(row["error"]["code"], "login_required", "{row}");
    assert_eq!(row["login"], Value::Null, "{row}");
    assert_eq!(as_mock.registrations().await, 0);
}

#[tokio::test]
async fn the_full_loop_through_login_complete() {
    let (mock, as_mock, host, m) = challenged().await;
    host.set_http_port(Some(4321));
    let start = m.login_start("srv").await.unwrap();
    assert_eq!(
        start.redirect_uri,
        "http://127.0.0.1:4321/mcp-client/oauth/callback"
    );
    let asked = query(&start.authorize_url);
    assert_eq!(asked["code_challenge_method"], "S256");
    assert_eq!(asked["redirect_uri"], start.redirect_uri);
    assert_eq!(asked["resource"], mock.url());
    assert_eq!(asked["client_id"], "mock-client");
    assert_eq!(
        server(&m, "srv").await["login"],
        json!({"pending": true, "expires_at": start.expires_at})
    );

    let good = as_mock.authorize_redirect(&start.authorize_url);
    assert_eq!(
        m.login_complete(&good).await.unwrap(),
        ("srv".to_string(), State::Ready)
    );
    assert_eq!(as_mock.registrations().await, 1);
    // A loopback callback keeps rmcp's native client.
    assert_eq!(as_mock.registered().await[0]["application_type"], "native");
    let bodies = as_mock.token_requests().await;
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    assert!(
        bodies[0].contains("grant_type=authorization_code") && bodies[0].contains("code_verifier="),
        "{}",
        bodies[0]
    );
    let saved = stored(&host);
    assert_eq!(saved["version"], 1);
    assert_eq!(saved["resource"], mock.url());
    assert_eq!(saved["credentials"]["client_id"], "mock-client");
    assert_eq!(server(&m, "srv").await["login"], Value::Null);
    assert_eq!(host.call(ECHO, json!({})).await, Ok(hi()));
    let sent = mock.headers_of("tools/call").await;
    assert!(
        sent.last().unwrap()["authorization"].starts_with("Bearer at-1-"),
        "{sent:?}"
    );
    assert!(
        host.events()
            .iter()
            .any(|e| e.server == "srv" && e.kind == EventKind::Login)
    );
}

#[tokio::test]
async fn a_wrong_state_consumes_nothing_and_a_replay_is_refused() {
    let (_mock, as_mock, _host, m) = challenged().await;
    let start = m.login_start("srv").await.unwrap();
    let good = as_mock.authorize_redirect(&start.authorize_url);
    let wrong = with(&good, "state", Some("not-the-state"));
    assert_eq!(m.login_complete(&wrong).await.unwrap_err(), NONE_WAITING);
    assert_eq!(
        m.login_complete(&with(&good, "state", None))
            .await
            .unwrap_err(),
        "this address holds no sign-in state; paste the whole address the browser ended on"
    );
    assert!(as_mock.token_requests().await.is_empty());
    assert_eq!(server(&m, "srv").await["login"]["pending"], true);

    assert_eq!(
        m.login_complete(&good).await.unwrap(),
        ("srv".to_string(), State::Ready)
    );
    assert_eq!(m.login_complete(&good).await.unwrap_err(), NONE_WAITING);
    assert_eq!(as_mock.token_requests().await.len(), 1);
    assert_eq!(server(&m, "srv").await["state"], "ready");
}

#[tokio::test]
async fn a_wrong_or_missing_iss_is_refused() {
    let (_mock, as_mock, host, m) = challenged().await;
    for iss in [Some("https://evil.example"), None] {
        let start = m.login_start("srv").await.unwrap();
        let good = as_mock.authorize_redirect(&start.authorize_url);
        let answer = m.login_complete(&with(&good, "iss", iss)).await;
        assert_eq!(answer.unwrap_err(), ISS_REFUSED, "{iss:?}");
    }
    assert!(as_mock.token_requests().await.is_empty());
    assert_eq!(host.vault("MCP_CLIENT_SRV_OAUTH"), None);
    assert_eq!(server(&m, "srv").await["state"], "needs_login");
}

#[tokio::test]
async fn the_server_is_found_from_the_state_not_from_the_caller() {
    let mock = echo_mock().await;
    let as_mock = AsMock::start(&mock).await;
    let host = FakeHost::new();
    let entry = json!({"type": "http", "url": mock.url()});
    let m = connect(&host, json!({"mcpServers": {"a": entry, "b": entry}})).await;
    settle(&m, "a", State::NeedsLogin).await;
    settle(&m, "b", State::NeedsLogin).await;
    let a = m.login_start("a").await.unwrap();
    let b = m.login_start("b").await.unwrap();
    let done = m
        .login_complete(&as_mock.authorize_redirect(&b.authorize_url))
        .await;
    assert_eq!(done.unwrap(), ("b".to_string(), State::Ready));
    let row = server(&m, "a").await;
    assert_eq!(row["state"], "needs_login", "{row}");
    assert_eq!(row["login"]["expires_at"], a.expires_at, "{row}");
}

#[tokio::test]
async fn cancel_drops_the_pending_login() {
    let (_mock, as_mock, _host, m) = challenged().await;
    let start = m.login_start("srv").await.unwrap();
    let good = as_mock.authorize_redirect(&start.authorize_url);
    assert_eq!(m.login_cancel("srv").await, Ok(()));
    assert_eq!(m.login_cancel("srv").await, Ok(()), "nothing pending");
    assert_eq!(server(&m, "srv").await["login"], Value::Null);
    assert_eq!(m.login_complete(&good).await.unwrap_err(), NONE_WAITING);
    assert_eq!(
        m.login_cancel("nope").await.unwrap_err(),
        "no server named `nope`"
    );
}

#[tokio::test]
async fn an_expired_token_is_refreshed_once_for_two_concurrent_calls() {
    let (mock, as_mock, host, m) = challenged().await;
    sign_in(&m, &as_mock).await;
    age_stored_token(&host);
    let (one, two) = tokio::join!(host.call(ECHO, json!({})), host.call(ECHO, json!({})));
    assert_eq!((one, two), (Ok(hi()), Ok(hi())));
    assert_eq!(refreshes(&as_mock.token_requests().await), 1);
    assert!(refresh_token(&host).starts_with("rt-2-"));
    for sent in mock.headers_of("tools/call").await {
        assert!(
            sent["authorization"].starts_with("Bearer at-2-"),
            "{sent:?}"
        );
    }
}

#[tokio::test]
async fn a_token_the_server_rejects_is_refreshed_and_the_call_retried() {
    let (mock, as_mock, host, m) = challenged().await;
    sign_in(&m, &as_mock).await;
    // rmcp refreshes once per request the server refuses, so the GET stream
    // must have gone out before the token is refused.
    mock.wait_for_get_stream().await;
    as_mock.expire_access_token().await;
    assert_eq!(host.call(ECHO, json!({})).await, Ok(hi()));
    assert_eq!(refreshes(&as_mock.token_requests().await), 1);
    assert_eq!(server(&m, "srv").await["state"], "ready");
}

#[tokio::test]
async fn a_rejected_refresh_token_needs_login_and_keeps_the_functions() {
    let (mock, as_mock, host, m) = challenged().await;
    sign_in(&m, &as_mock).await;
    as_mock.reject_refresh().await;
    age_stored_token(&host);
    assert_eq!(host.call(ECHO, json!({})).await.unwrap_err(), SIGN_IN);
    assert_eq!(server(&m, "srv").await["state"], "needs_login");
    assert_eq!(stored(&host)["credentials"], Value::Null);
    assert!(host.registered_ids().contains(&ECHO.to_string()));
    assert!(unregistered(&host).is_empty());
    // Counted on `tools/call`: the closing session's DELETE may land at any time.
    let calls = mock.requests("tools/call").await.len();
    assert_eq!(host.call(ECHO, json!({})).await.unwrap_err(), SIGN_IN);
    assert_eq!(
        mock.requests("tools/call").await.len(),
        calls,
        "answered by the worker"
    );

    sign_in(&m, &as_mock).await;
    assert_eq!(
        as_mock.registrations().await,
        2,
        "a new client: the old id went with the session"
    );
}

#[tokio::test]
async fn sign_out_clears_the_session_and_keeps_the_functions() {
    let (_mock, as_mock, host, m) = challenged().await;
    sign_in(&m, &as_mock).await;
    assert_eq!(m.sign_out("srv").await, Ok(State::NeedsLogin));
    assert_eq!(stored(&host)["credentials"], Value::Null);
    assert_eq!(host.call(ECHO, json!({})).await.unwrap_err(), SIGN_IN);
    assert!(host.registered_ids().contains(&ECHO.to_string()));
}

#[tokio::test]
async fn a_stored_session_survives_a_restart() {
    let (mock, as_mock, host, m) = challenged().await;
    sign_in(&m, &as_mock).await;
    m.shutdown().await;
    let m = connect(&host, support::as_mock::open(&mock)).await;
    settle(&m, "srv", State::Ready).await;
    assert_eq!(as_mock.registrations().await, 1);
    assert_eq!(as_mock.token_requests().await.len(), 1);
}

#[tokio::test]
async fn an_oauth_entry_with_no_session_needs_login_without_a_request() {
    let mock = echo_mock().await;
    let host = FakeHost::new();
    let m = connect(&host, oauth(&mock, json!({"type": "oauth"}))).await;
    let row = settle(&m, "srv", State::NeedsLogin).await;
    assert_eq!(row["stage"], "authorize", "{row}");
    assert_eq!(mock.request_count().await, 0);
}

#[tokio::test]
async fn a_configured_client_id_skips_registration() {
    let mock = echo_mock().await;
    let as_mock = AsMock::start(&mock).await;
    let host = FakeHost::new();
    host.set_secret("secret://APP", "shh");
    let auth = json!({"type": "oauth", "client_id": "pre-1", "client_secret": "secret://APP",
        "scopes": ["read"]});
    let m = connect(&host, oauth(&mock, auth)).await;
    settle(&m, "srv", State::NeedsLogin).await;
    let start = m.login_start("srv").await.unwrap();
    let asked = query(&start.authorize_url);
    assert_eq!(asked["client_id"], "pre-1");
    assert!(
        asked["scope"].split(' ').any(|s| s == "read"),
        "{}",
        asked["scope"]
    );
    assert_eq!(as_mock.registrations().await, 0);
}

#[tokio::test]
async fn removing_the_entry_clears_the_session_and_disabling_does_not() {
    let (mock, as_mock, host, m) = challenged().await;
    sign_in(&m, &as_mock).await;
    let disabled =
        json!({"mcpServers": {"srv": {"type": "http", "url": mock.url(), "disabled": true}}});
    m.apply_config(RawConfig::from_value(&disabled)).await;
    assert_eq!(server(&m, "srv").await["state"], "disabled");
    assert_ne!(stored(&host)["credentials"], Value::Null);
    m.apply_config(RawConfig::from_value(&json!({"mcpServers": {}})))
        .await;
    assert_eq!(stored(&host)["credentials"], Value::Null);
}

#[tokio::test]
async fn sign_in_is_refused_where_it_does_not_apply() {
    let mock = echo_mock().await;
    let as_mock = AsMock::start(&mock).await;
    let host = FakeHost::new();
    host.set_secret("secret://KEY", "k1");
    let config = json!({"mcpServers": {
        "key": {"type": "http", "url": mock.url(), "auth": {"type": "bearer", "token": "secret://KEY"}},
        "raw": {"type": "http", "url": mock.url()}
    }});
    let m = connect_unapproved(&host, config).await;
    settle(&m, "raw", State::Unapproved).await;
    let not_sign_in = "`key` does not use sign-in";
    assert_eq!(m.login_start("key").await.unwrap_err(), not_sign_in);
    assert_eq!(m.sign_out("key").await.unwrap_err(), not_sign_in);
    assert_eq!(
        m.login_start("nope").await.unwrap_err(),
        "no server named `nope`"
    );
    assert_eq!(
        m.login_start("raw").await.unwrap_err(),
        "approve `raw` before signing in"
    );
    assert_eq!(mock.request_count().await, 0);
    assert_eq!(as_mock.registrations().await, 0);

    let free = echo_mock().await;
    let other = FakeHost::new();
    let m = connect(
        &other,
        json!({"mcpServers": {"free": {"type": "http", "url": free.url()}}}),
    )
    .await;
    settle(&m, "free", State::Ready).await;
    assert_eq!(
        m.login_start("free").await.unwrap_err(),
        "`free` did not ask for sign-in"
    );
}

#[tokio::test]
async fn a_session_write_does_not_reconnect_the_server() {
    let (mock, as_mock, _host, m) = challenged().await;
    sign_in(&m, &as_mock).await;
    let before = mock.requests("initialize").await.len();
    m.on_secret_change(&SecretChange {
        name: Some("MCP_CLIENT_SRV_OAUTH".into()),
        reference: Some("secret://MCP_CLIENT_SRV_OAUTH".into()),
        action: Some("set".into()),
    })
    .await;
    assert_eq!(mock.requests("initialize").await.len(), before);
    assert_eq!(server(&m, "srv").await["state"], "ready");
}

#[tokio::test]
async fn a_session_does_not_follow_a_secret_url_to_another_host() {
    let first = echo_mock().await;
    let as_first = AsMock::start(&first).await;
    let second = echo_mock().await;
    let _as_second = AsMock::start(&second).await;
    let host = FakeHost::new();
    host.set_secret("secret://U", &first.url());
    let entry = json!({"mcpServers": {"srv": {"type": "http", "url": "secret://U"}}});
    let m = connect(&host, entry).await;
    settle(&m, "srv", State::NeedsLogin).await;
    sign_in(&m, &as_first).await;

    host.set_secret("secret://U", &second.url());
    m.on_secret_change(&SecretChange {
        name: Some("U".into()),
        reference: Some("secret://U".into()),
        action: Some("set".into()),
    })
    .await;
    settle(&m, "srv", State::NeedsLogin).await;
    let received = second.server().received_requests().await.unwrap();
    assert!(!received.is_empty(), "the second host was asked");
    for request in received {
        let sent = request.headers.get("authorization");
        assert!(sent.is_none(), "{} carried {sent:?}", request.url);
    }
}

#[tokio::test]
async fn an_unapproved_sign_in_entry_waits_for_approval_and_starts_nothing() {
    let mock = echo_mock().await;
    let as_mock = AsMock::start(&mock).await;
    let host = FakeHost::new();
    let m = connect_unapproved(&host, oauth(&mock, json!({"type": "oauth"}))).await;
    let row = settle(&m, "srv", State::Unapproved).await;
    assert_eq!(row["stage"], "approval", "{row}");
    assert_eq!(
        m.login_start("srv").await.unwrap_err(),
        "approve `srv` before signing in"
    );
    m.approve("srv", None).await.unwrap();
    let row = settle(&m, "srv", State::NeedsLogin).await;
    assert_eq!(row["stage"], "authorize", "{row}");
    assert_eq!(mock.request_count().await, 0);
    assert_eq!(as_mock.registrations().await, 0);
}

#[tokio::test]
async fn a_401_on_an_oauth_entry_is_sign_in_even_with_a_secret_header() {
    let mock = echo_mock().await;
    let as_mock = AsMock::start(&mock).await;
    let host = FakeHost::new();
    host.set_secret("secret://HK", "hk-1");
    let config = json!({"mcpServers": {"srv": {"type": "http", "url": mock.url(),
        "headers": {"X-Key": "secret://HK"}, "auth": {"type": "oauth"}}}});
    let m = connect(&host, config).await;
    settle(&m, "srv", State::NeedsLogin).await;
    sign_in(&m, &as_mock).await;
    let before = mock.requests("initialize").await.len();
    let challenge = format!(
        r#"Bearer resource_metadata="{}/.well-known/oauth-protected-resource""#,
        mock.server().uri()
    );
    mock.http_status("tools/call", 401, &[("www-authenticate", &challenge)])
        .await;
    assert_eq!(host.call(ECHO, json!({})).await.unwrap_err(), SIGN_IN);
    assert_eq!(server(&m, "srv").await["state"], "needs_login");
    assert_eq!(
        mock.requests("initialize").await.len(),
        before,
        "no credential recovery"
    );
}

#[tokio::test]
async fn the_code_exchange_waits_for_a_refresh_in_flight() {
    let (_mock, as_mock, host, m) = challenged().await;
    sign_in(&m, &as_mock).await;
    let start = m.login_start("srv").await.unwrap();
    let good = as_mock.authorize_redirect(&start.authorize_url);
    let call = call_mid_refresh(&host, &as_mock).await;
    m.login_complete(&good).await.unwrap();
    let _ = call.await;
    let log = as_mock.token_log().await;
    let grant = |g: &str| -> Vec<std::time::Instant> {
        log.iter()
            .filter(|(_, b)| b.contains(g))
            .map(|(t, _)| *t)
            .collect()
    };
    let refresh_at = grant("grant_type=refresh_token")[0];
    let code_at = grant("grant_type=authorization_code")[1];
    assert!(
        code_at >= refresh_at + HOLD,
        "the code went out while the refresh was in flight"
    );
    assert!(
        !refresh_token(&host).starts_with("rt-2-"),
        "the refreshed old session replaced the sign-in"
    );
}

#[tokio::test]
async fn sign_out_during_a_refresh_in_flight_clears_the_session() {
    let (_mock, as_mock, host, m) = challenged().await;
    sign_in(&m, &as_mock).await;
    let call = call_mid_refresh(&host, &as_mock).await;
    let out = tokio::time::timeout(WAIT, m.sign_out("srv")).await;
    assert_eq!(out.expect("sign-out finished"), Ok(State::NeedsLogin));
    let _ = call.await;
    assert_eq!(stored(&host)["credentials"], Value::Null);
}

#[tokio::test]
async fn removing_an_entry_during_a_refresh_in_flight_clears_the_session() {
    let (_mock, as_mock, host, m) = challenged().await;
    sign_in(&m, &as_mock).await;
    let call = call_mid_refresh(&host, &as_mock).await;
    let empty = RawConfig::from_value(&json!({"mcpServers": {}}));
    let removed = tokio::time::timeout(WAIT, m.apply_config(empty)).await;
    removed.expect("the removal finished");
    let _ = call.await;
    assert_eq!(stored(&host)["credentials"], Value::Null);
}

#[tokio::test]
async fn a_configured_client_secret_survives_a_reconnect() {
    let mock = echo_mock().await;
    let as_mock = AsMock::start(&mock).await;
    let host = FakeHost::new();
    host.set_secret("secret://APP", "shh");
    let auth = json!({"type": "oauth", "client_id": "pre-1", "client_secret": "secret://APP"});
    let m = connect(&host, oauth(&mock, auth)).await;
    settle(&m, "srv", State::NeedsLogin).await;
    sign_in(&m, &as_mock).await;
    m.reconnect("srv").await.unwrap();
    settle(&m, "srv", State::Ready).await;
    age_stored_token(&host);
    assert_eq!(host.call(ECHO, json!({})).await, Ok(hi()));
    let sent = as_mock.token_auth().await;
    let of = |grant: &str| {
        let found = sent.iter().find(|(body, _)| body.contains(grant));
        found.expect(grant).1.clone()
    };
    let code = of("grant_type=authorization_code");
    assert!(
        code.as_deref().is_some_and(|a| a.starts_with("Basic ")),
        "{code:?}"
    );
    assert_eq!(
        of("grant_type=refresh_token"),
        code,
        "the refresh lost the client secret"
    );
    assert_eq!(server(&m, "srv").await["state"], "ready");
}

#[tokio::test]
async fn a_sign_in_finished_after_its_removal_leaves_no_session() {
    let (_mock, as_mock, host, m) = challenged().await;
    as_mock.hold_metadata(HOLD).await;
    let started = m.clone();
    let start = tokio::spawn(async move { started.login_start("srv").await });
    eventually("discovery reached the mock", || async {
        as_mock.metadata_gets().await > 0
    })
    .await;
    m.apply_config(RawConfig::from_value(&json!({"mcpServers": {}})))
        .await;
    let start = start.await.unwrap().unwrap();
    let good = as_mock.authorize_redirect(&start.authorize_url);
    assert_eq!(
        m.login_complete(&good).await.unwrap_err(),
        "no server named `srv`"
    );
    assert_eq!(as_mock.token_requests().await.len(), 1, "the exchange ran");
    assert_eq!(stored(&host)["credentials"], Value::Null);
}

#[tokio::test]
async fn a_tampered_approval_list_drops_the_pending_login() {
    let (_mock, as_mock, host, m) = challenged().await;
    let start = m.login_start("srv").await.unwrap();
    let good = as_mock.authorize_redirect(&start.authorize_url);
    host.set_secret(
        "secret://MCP_CLIENT_APPROVALS",
        r#"{"approved":{},"version":1}"#,
    );
    m.on_secret_change(&SecretChange {
        name: Some("MCP_CLIENT_APPROVALS".into()),
        reference: Some("secret://MCP_CLIENT_APPROVALS".into()),
        action: Some("set".into()),
    })
    .await;
    let row = settle(&m, "srv", State::Unapproved).await;
    assert_eq!(row["login"], Value::Null, "{row}");
    assert_eq!(m.login_complete(&good).await.unwrap_err(), NONE_WAITING);
    assert!(as_mock.token_requests().await.is_empty());
}

#[tokio::test]
async fn the_callback_route_completes_a_sign_in() {
    let (_mock, as_mock, host, m) = challenged().await;
    let start = m.login_start("srv").await.unwrap();
    let good = as_mock.authorize_redirect(&start.authorize_url);
    let reply = handle_callback(&m, host.as_ref(), frame(&good)).await;
    assert_eq!(whole(&reply), page(CallbackOutcome::Connected));
    assert_eq!(server(&m, "srv").await["state"], "ready");
}

#[tokio::test]
async fn the_callback_route_reports_an_unconfirmed_connection() {
    let (mock, as_mock, host, m) = challenged().await;
    let start = m.login_start("srv").await.unwrap();
    let good = as_mock.authorize_redirect(&start.authorize_url);
    mock.http_status("initialize", 503, &[]).await;
    let reply = handle_callback(&m, host.as_ref(), frame(&good)).await;
    assert_eq!(whole(&reply), page(CallbackOutcome::NotConfirmed));
    assert_eq!(as_mock.token_requests().await.len(), 1);
}

#[tokio::test]
async fn the_callback_route_answers_before_a_slow_connection_ends() {
    let mock = echo_mock().await;
    let as_mock = AsMock::start(&mock).await;
    let host = FakeHost::new();
    let timings = mcp_client::server::Timings {
        callback_wait: Duration::from_millis(300),
        ..fast_timings()
    };
    let m = connect_with(&host, support::as_mock::open(&mock), timings).await;
    settle(&m, "srv", State::NeedsLogin).await;
    let start = m.login_start("srv").await.unwrap();
    let good = as_mock.authorize_redirect(&start.authorize_url);
    mock.delay("initialize", Duration::from_secs(1)).await;
    let began = std::time::Instant::now();
    let reply = handle_callback(&m, host.as_ref(), frame(&good)).await;
    let took = began.elapsed();
    assert_eq!(whole(&reply), page(CallbackOutcome::NotConfirmed));
    assert!(took < Duration::from_secs(1), "the route waited {took:?}");
    settle(&m, "srv", State::Ready).await;
}

#[tokio::test]
async fn the_callback_route_reports_a_denial() {
    let (_mock, as_mock, host, m) = challenged().await;
    let start = m.login_start("srv").await.unwrap();
    let denied = denial(&as_mock, &start.authorize_url);
    let reply = handle_callback(&m, host.as_ref(), frame(&denied)).await;
    assert_eq!(whole(&reply), page(CallbackOutcome::Denied));
    assert!(as_mock.token_requests().await.is_empty());
}

#[tokio::test]
async fn a_denial_from_another_issuer_gets_the_generic_page() {
    let (_mock, as_mock, host, m) = challenged().await;
    for iss in [Some("https://evil.example"), None] {
        let start = m.login_start("srv").await.unwrap();
        let denied = with(&denial(&as_mock, &start.authorize_url), "iss", iss);
        let reply = handle_callback(&m, host.as_ref(), frame(&denied)).await;
        assert_eq!(whole(&reply), page(CallbackOutcome::Failed), "{iss:?}");
    }
    assert!(as_mock.token_requests().await.is_empty());
}

#[tokio::test]
async fn a_denial_with_a_wrong_state_consumes_nothing() {
    let (_mock, as_mock, host, m) = challenged().await;
    let start = m.login_start("srv").await.unwrap();
    let denied = with(
        &denial(&as_mock, &start.authorize_url),
        "state",
        Some("not-the-state"),
    );
    let reply = handle_callback(&m, host.as_ref(), frame(&denied)).await;
    assert_eq!(whole(&reply), page(CallbackOutcome::Failed));
    assert_eq!(server(&m, "srv").await["login"]["pending"], true);
}

#[tokio::test]
async fn another_provider_error_gets_the_generic_page() {
    let (_mock, as_mock, host, m) = challenged().await;
    let start = m.login_start("srv").await.unwrap();
    let failed = with(
        &denial(&as_mock, &start.authorize_url),
        "error",
        Some("server_error"),
    );
    let reply = handle_callback(&m, host.as_ref(), frame(&failed)).await;
    assert_eq!(whole(&reply), page(CallbackOutcome::Failed));
    assert!(as_mock.token_requests().await.is_empty());
}

#[tokio::test]
async fn invalid_and_repeated_callbacks_get_the_same_generic_page() {
    let (_mock, as_mock, host, m) = challenged().await;
    let start = m.login_start("srv").await.unwrap();
    let good = as_mock.authorize_redirect(&start.authorize_url);
    let wrong = frame(&with(&good, "state", Some("not-the-state")));
    let wrong = whole(&handle_callback(&m, host.as_ref(), wrong).await);
    let empty = CallbackRequest {
        query_params: Default::default(),
    };
    let empty = whole(&handle_callback(&m, host.as_ref(), empty).await);
    assert!(as_mock.token_requests().await.is_empty());
    assert_eq!(server(&m, "srv").await["login"]["pending"], true);

    let first = handle_callback(&m, host.as_ref(), frame(&good)).await;
    assert_eq!(whole(&first), page(CallbackOutcome::Connected));
    let again = whole(&handle_callback(&m, host.as_ref(), frame(&good)).await);
    assert_eq!(wrong, page(CallbackOutcome::Failed));
    assert_eq!(empty, wrong);
    assert_eq!(again, wrong);
    assert_eq!(as_mock.token_requests().await.len(), 1);
}

#[tokio::test]
async fn a_refused_code_gets_the_generic_page() {
    let (_mock, as_mock, host, m) = challenged().await;
    let start = m.login_start("srv").await.unwrap();
    let good = as_mock.authorize_redirect(&start.authorize_url);
    as_mock.reject_code().await;
    let reply = handle_callback(&m, host.as_ref(), frame(&good)).await;
    assert_eq!(whole(&reply), page(CallbackOutcome::Failed));
    assert_eq!(as_mock.token_requests().await.len(), 1, "the code was sent");
}

#[tokio::test]
async fn a_wrong_issuer_gets_the_generic_page() {
    let (_mock, as_mock, host, m) = challenged().await;
    let start = m.login_start("srv").await.unwrap();
    let good = as_mock.authorize_redirect(&start.authorize_url);
    let forged = with(&good, "iss", Some("https://evil.example"));
    let reply = handle_callback(&m, host.as_ref(), frame(&forged)).await;
    assert_eq!(whole(&reply), page(CallbackOutcome::Failed));
    assert!(as_mock.token_requests().await.is_empty());
}

#[tokio::test]
async fn a_removed_server_gets_the_generic_page() {
    let (_mock, as_mock, host, m) = challenged().await;
    as_mock.hold_metadata(HOLD).await;
    let started = m.clone();
    let start = tokio::spawn(async move { started.login_start("srv").await });
    eventually("discovery reached the mock", || async {
        as_mock.metadata_gets().await > 0
    })
    .await;
    m.apply_config(RawConfig::from_value(&json!({"mcpServers": {}})))
        .await;
    let start = start.await.unwrap().unwrap();
    let good = as_mock.authorize_redirect(&start.authorize_url);
    let reply = handle_callback(&m, host.as_ref(), frame(&good)).await;
    assert_eq!(whole(&reply), page(CallbackOutcome::Failed));
}

#[tokio::test]
async fn a_denial_keeps_the_manual_completion_text() {
    let (_mock, as_mock, _host, m) = challenged().await;
    let start = m.login_start("srv").await.unwrap();
    let denied = denial(&as_mock, &start.authorize_url);
    assert_eq!(
        m.login_complete(&denied).await.unwrap_err(),
        "sign-in failed: the authorization response was not accepted"
    );
    assert!(as_mock.token_requests().await.is_empty());
}

/// Two servers `a` and `b` waiting for their sign-in on one provider.
async fn two_pending() -> (McpMock, AsMock, Arc<FakeHost>, Arc<Manager>, String, String) {
    let mock = echo_mock().await;
    let as_mock = AsMock::start(&mock).await;
    let host = FakeHost::new();
    let entry = json!({"type": "http", "url": mock.url()});
    let m = connect(&host, json!({"mcpServers": {"a": entry, "b": entry}})).await;
    settle(&m, "a", State::NeedsLogin).await;
    settle(&m, "b", State::NeedsLogin).await;
    let a = m.login_start("a").await.unwrap().authorize_url;
    let b = m.login_start("b").await.unwrap().authorize_url;
    (mock, as_mock, host, m, a, b)
}

/// A denial of `b`'s sign-in that also carries `code`: the generic page, no
/// token request, `b`'s sign-in ended and `a`'s still pending.
async fn a_denial_with_a_code_is_refused(code: impl Fn(&AsMock, &str) -> String) {
    let (_mock, as_mock, host, m, a, b) = two_pending().await;
    let denied = with(
        &as_mock.authorize_redirect(&b),
        "error",
        Some("access_denied"),
    );
    let denied = with(&denied, "code", Some(&code(&as_mock, &b)));
    let reply = handle_callback(&m, host.as_ref(), frame(&denied)).await;
    assert_eq!(whole(&reply), page(CallbackOutcome::Failed));
    assert!(as_mock.token_requests().await.is_empty());
    assert_eq!(server(&m, "b").await["login"], Value::Null);
    assert_eq!(server(&m, "a").await["login"]["pending"], true);
    let good_a = as_mock.authorize_redirect(&a);
    let done = handle_callback(&m, host.as_ref(), frame(&good_a)).await;
    assert_eq!(whole(&done), page(CallbackOutcome::Connected));
}

#[tokio::test]
async fn empty_code_with_denial_gets_the_generic_page_and_ends_only_that_attempt() {
    a_denial_with_a_code_is_refused(|_, _| String::new()).await;
}

#[tokio::test]
async fn nonempty_code_with_denial_gets_the_generic_page_and_ends_only_that_attempt() {
    a_denial_with_a_code_is_refused(|as_mock, authorize_url| {
        query(&as_mock.authorize_redirect(authorize_url))["code"].clone()
    })
    .await;
}

#[tokio::test]
async fn with_a_public_url_every_sign_in_returns_there_and_completes_from_the_route() {
    let mock = echo_mock().await;
    let as_mock = AsMock::start(&mock).await;
    let host = FakeHost::new();
    host.set_http_port(Some(4321));
    let options = mcp_client::server::ManagerOptions {
        public_url: Some("https://engine.example.com".into()),
        stdio_enabled: true,
        timings: support::fast_timings(),
        worker_cwd: std::env::temp_dir(),
    };
    let m = support::connect_opts(&host, &support::as_mock::open(&mock), options).await;
    assert!(m.wait_for("srv", State::NeedsLogin, WAIT).await);
    const PUBLIC: &str = "https://engine.example.com/mcp-client/oauth/callback";

    // What an operator registers and what the provider is asked for, at sign-in and token exchange, agree.
    assert_eq!(m.list().await.callback_url, PUBLIC);
    let start = m.login_start("srv").await.unwrap();
    assert_eq!(start.redirect_uri, PUBLIC);
    assert_eq!(query(&start.authorize_url)["redirect_uri"], PUBLIC);
    let back = as_mock.authorize_redirect(&start.authorize_url);
    assert!(back.starts_with(PUBLIC), "{back}");
    let query_params = url::Url::parse(&back)
        .unwrap()
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let registered = as_mock.registered().await;
    assert_eq!(registered[0]["application_type"], "web", "{registered:?}");
    assert_eq!(registered[0]["redirect_uris"], json!([PUBLIC]));
    let reply = handle_callback(&m, &*host, CallbackRequest { query_params }).await;
    assert_eq!(reply.status_code, 200);
    assert!(m.wait_for("srv", State::Ready, WAIT).await);
    let token = as_mock.token_requests().await;
    assert!(
        token[0].contains(
            "redirect_uri=https%3A%2F%2Fengine.example.com%2Fmcp-client%2Foauth%2Fcallback"
        ),
        "{}",
        token[0]
    );
}

/// `srv` with a client of its own and `extra` in its `oauth` auth, on a Google-like server.
async fn google_like(extra: Value) -> (McpMock, AsMock, Arc<FakeHost>, Arc<Manager>) {
    let mock = echo_mock().await;
    let as_mock = AsMock::start(&mock).await;
    as_mock.refresh_only_when_offline().await;
    let host = FakeHost::new();
    host.set_secret("secret://APP", "shh");
    let mut auth = json!({"type": "oauth", "client_id": "pre-1", "client_secret": "secret://APP",
        "scopes": ["read"]});
    auth.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let m = connect(&host, oauth(&mock, auth)).await;
    settle(&m, "srv", State::NeedsLogin).await;
    (mock, as_mock, host, m)
}

#[tokio::test]
async fn authorize_params_ask_for_offline_access_and_the_session_refreshes_after_expiry() {
    let params = json!({"authorize_params": {"access_type": "offline", "prompt": "consent"}});
    let (mock, as_mock, host, m) = google_like(params).await;
    let start = m.login_start("srv").await.unwrap();
    let asked = query(&start.authorize_url);
    assert_eq!(asked["access_type"], "offline");
    assert_eq!(asked["prompt"], "consent");
    assert_eq!(asked["client_id"], "pre-1");
    assert_eq!(asked["redirect_uri"], start.redirect_uri);
    let callback = as_mock.authorize_redirect(&start.authorize_url);
    let done = m.login_complete(&callback).await.unwrap();
    assert_eq!(done, ("srv".to_string(), State::Ready));
    assert!(
        refresh_token(&host).starts_with("rt-1-"),
        "a refresh token was issued"
    );
    // rmcp refreshes once per request the server refuses, so the GET stream
    // must have gone out before the token is refused.
    mock.wait_for_get_stream().await;
    // The access token runs out, by the clock and at the server.
    age_stored_token(&host);
    as_mock.expire_access_token().await;
    assert_eq!(host.call(ECHO, json!({})).await, Ok(hi()));
    assert_eq!(refreshes(&as_mock.token_requests().await), 1);
    assert_eq!(server(&m, "srv").await["state"], "ready");
}

#[tokio::test]
async fn without_offline_access_a_google_like_session_ends_at_expiry() {
    let (_mock, as_mock, host, m) = google_like(json!({})).await;
    let start = m.login_start("srv").await.unwrap();
    assert!(!query(&start.authorize_url).contains_key("access_type"));
    let callback = as_mock.authorize_redirect(&start.authorize_url);
    m.login_complete(&callback).await.unwrap();
    assert_eq!(
        refresh_token(&host),
        "",
        "no refresh token without access_type=offline"
    );
    age_stored_token(&host);
    as_mock.expire_access_token().await;
    assert_eq!(host.call(ECHO, json!({})).await.unwrap_err(), SIGN_IN);
    assert_eq!(refreshes(&as_mock.token_requests().await), 0);
}

#[tokio::test]
async fn authorize_params_outside_the_list_are_refused_before_anything_is_sent() {
    for (params, said) in [
        (
            json!({"redirect_uri": "https://elsewhere.example/cb"}),
            "`redirect_uri` is not one of",
        ),
        (
            json!({"access_type": "online"}),
            "`access_type` takes offline",
        ),
        (json!({"prompt": "consent consent"}), "each once"),
        (
            json!({"prompt": "none"}),
            "`prompt` takes consent, select_account",
        ),
        (json!({"access_type": true}), "must be a string"),
        (json!(["access_type"]), "must be an object"),
    ] {
        let auth = json!({"type": "oauth", "authorize_params": params});
        let entry = json!({"type": "http", "url": "https://mcp.example/mcp", "auth": auth});
        let checked = mcp_client::config::check_entry("srv", &entry, false);
        assert!(
            checked.entry.is_none(),
            "{params}: refused entries are not loaded"
        );
        let text = serde_json::to_string(&checked.errors).unwrap();
        assert!(
            text.contains("/auth/authorize_params") && text.contains(said),
            "{params}: {text}"
        );
    }
}
