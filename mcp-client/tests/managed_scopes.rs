mod support;

use mcp_client::{
    config::fingerprint,
    functions::OAUTH_CALLBACK,
    managed::{Code, Policy, Put, Remove},
    server::{Manager, ManagerOptions, State},
};
use serde_json::{Value, json};
use std::sync::Arc;
use support::{
    FakeHost, WAIT,
    as_mock::{AsMock, query},
    fast_timings,
    mcp_mock::echo_mock,
};

const OWNER: Option<&str> = Some("accounts");
const NAME: &str = "books-one";
const SLOT: &str = "MCP_CLIENT__BOOKS_ONE_OAUTH";

fn manager(host: &Arc<FakeHost>, target: Value) -> Arc<Manager> {
    let rules = json!({"accounts":{"books-":target,"notes-":"https://notes.example.org/mcp"}});
    let m = Manager::new_with_policy(
        Policy::parse(&rules.to_string()).unwrap(),
        host.clone(),
        ManagerOptions {
            public_url: None,
            stdio_enabled: false,
            timings: fast_timings(),
            worker_cwd: std::env::current_dir().unwrap(),
        },
    );
    m.set_callback_observer("route");
    m
}

async fn put(m: &Arc<Manager>) -> Result<String, Code> {
    let list = m.managed_list(OWNER).await?;
    assert_eq!(list.templates.len(), 2);
    let entry = list.templates[0].entry.clone();
    let req = Put {
        server: NAME.into(),
        fingerprint: fingerprint(&entry),
        entry,
    };
    Ok(m.managed_put(OWNER, req).await?.fingerprint)
}

async fn finish(m: &Manager, issuer: &AsMock, link: &str) -> Result<(String, State), String> {
    let ctx = iii_sdk::InvocationCtx {
        function_id: OAUTH_CALLBACK.into(),
        invocation_id: "callback".into(),
        caller: None,
        activation: Some(iii_sdk::protocol::Activation {
            observer_id: "route".into(),
            activation_id: None,
        }),
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    };
    iii_sdk::scope(ctx, m.login_complete(&issuer.authorize_redirect(link))).await
}

#[test]
fn malformed_limits_never_fall_back_to_discovery() {
    for auth in [
        json!({"scopes":[]}),
        json!({"scopes":["read write"]}),
        json!({"scopes":["a","a"]}),
        json!({"scopes":["read"],"client_id":"other"}),
        json!({"scopes":["read"],"client_metadata_url":"https://example.org/"}),
        json!({"client_metadata_url":"https://example.org/app.json"}),
    ] {
        let rules = json!({"accounts":{"books-":{"url":"https://example.org/mcp","auth":auth}}});
        assert!(Policy::parse(&rules.to_string()).is_err());
    }
}

#[tokio::test]
async fn template_changes_suspend_only_affected_entries_and_require_fresh_approval() {
    let host = FakeHost::new();
    let url = "https://example.org/mcp";
    let m = manager(&host, json!(url));
    let original = put(&m).await.unwrap();
    let notes = m.managed_list(OWNER).await.unwrap().templates[1]
        .entry
        .clone();
    m.managed_put(
        OWNER,
        Put {
            server: "notes-two".into(),
            fingerprint: fingerprint(&notes),
            entry: notes,
        },
    )
    .await
    .unwrap();
    m.shutdown().await;
    let moved = manager(
        &host,
        json!({"url":"https://other.example.org/mcp","auth":{"scopes":["read"]}}),
    );
    moved.reload().await.unwrap();
    assert_eq!(moved.list().await.servers.len(), 1);
    assert!(moved.managed_list(OWNER).await.unwrap().servers[0].stale);
    assert_eq!(put(&moved).await, Err(Code::InvalidEntry));
    moved.shutdown().await;
    let m = manager(&host, json!({"url":url,"auth":{"scopes":["read"]}}));
    m.reload().await.unwrap();
    assert_eq!(m.list().await.servers[0].name, "notes-two");
    let next = put(&m).await.unwrap();
    assert_ne!(original, next);
    assert!(!m.managed_list(OWNER).await.unwrap().servers[0].stale);
    assert!(!m.list().await.servers[0].approved);
    m.shutdown().await;
    let m = manager(&host, json!(url));
    m.reload().await.unwrap();
    assert_eq!(put(&m).await, Err(Code::FingerprintMismatch));
    assert!(
        m.managed_remove(
            OWNER,
            Remove {
                server: NAME.into(),
                fingerprint: next
            }
        )
        .await
        .unwrap()
        .removed
    );
    assert_eq!(m.list().await.servers[0].name, "notes-two");
    m.shutdown().await;
}

#[tokio::test]
async fn exact_registration_consent_exchange_and_refresh_across_restart() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mock = echo_mock().await;
    let issuer = AsMock::with_metadata(
        &mock,
        json!({"scopes_supported":["read","write"]}),
        json!({"scopes_supported":["read","write","offline_access"]}),
    )
    .await;
    let host = FakeHost::new();
    let target = json!({"url":mock.url(),"auth":{"scopes":["read"]}});
    let m = manager(&host, target.clone());
    let fp = put(&m).await.unwrap();
    m.approve(NAME, Some(&fp)).await.unwrap();
    assert!(m.wait_for(NAME, State::NeedsLogin, WAIT).await);
    let start = m.login_start(NAME).await.unwrap();
    assert_eq!(issuer.registered().await[0]["scope"], "read");
    assert_eq!(query(&start.authorize_url)["scope"], "read");
    issuer.return_scope("read write");
    assert_eq!(
        finish(&m, &issuer, &start.authorize_url).await.unwrap_err(),
        "sign-in refused: the provider granted more scopes than the entry permits"
    );
    assert!(host.vault(SLOT).is_none());
    issuer.return_scope("read");
    let second = m.login_start(NAME).await.unwrap();
    assert_eq!(query(&second.authorize_url)["scope"], "read");
    assert_eq!(
        finish(&m, &issuer, &second.authorize_url).await.unwrap().1,
        State::Ready
    );
    m.shutdown().await;
    let mut row: Value = serde_json::from_str(&host.vault(SLOT).unwrap()).unwrap();
    row["credentials"]["token_received_at"] = json!(1);
    let expired = row.to_string();
    host.set_secret(&format!("secret://{SLOT}"), &expired);
    issuer.return_scope("read offline_access");
    let m = manager(&host, target);
    m.reload().await.unwrap();
    support::eventually("refresh", || async {
        issuer.token_requests().await.len() >= 3
    })
    .await;
    let requests = issuer.token_requests().await;
    assert!(requests[2].contains("grant_type=refresh_token"));
    assert!(requests[2].split('&').any(|p| p == "scope=read"));
    m.shutdown().await;
    assert!(host.vault(SLOT).as_ref() == Some(&expired));
}

#[tokio::test]
async fn pinned_document_requires_issuer_support_before_registration() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    for supported in [false, true] {
        let mock = echo_mock().await;
        let issuer = AsMock::with_metadata(
            &mock,
            json!({}),
            json!({"client_id_metadata_document_supported":supported}),
        )
        .await;
        let doc = "https://client.example.org/app.json";
        let host = FakeHost::new();
        let m = manager(
            &host,
            json!({"url":mock.url(),"auth":{"scopes":["read","offline_access"],"client_metadata_url":doc}}),
        );
        let fp = put(&m).await.unwrap();
        m.approve(NAME, Some(&fp)).await.unwrap();
        assert!(m.wait_for(NAME, State::NeedsLogin, WAIT).await);
        let start = m.login_start(NAME).await;
        if supported {
            let q = query(&start.unwrap().authorize_url);
            assert_eq!(q["client_id"], doc);
            assert_eq!(q["scope"], "read offline_access");
        } else {
            assert!(start.is_err());
        }
        assert_eq!(issuer.registrations().await, 0);
        m.shutdown().await;
    }
}
