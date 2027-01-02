mod support;

use mcp_client::{
    config::fingerprint,
    managed::{Code, Policy, Put, Remove, Reply, Saved},
    server::{Manager, ManagerOptions},
};
use serde_json::{Value, json};
use std::sync::Arc;
use support::{FakeHost, fast_timings, server};

const REGISTRY: &str = "MCP_CLIENT_MANAGED";
const OWNER: Option<&str> = Some("accounts");
const BOOK: &str = "books-one";
const URL: &str = "https://books.example.com/mcp";

fn manager(host: &Arc<FakeHost>) -> Arc<Manager> {
    let rules = json!({"accounts":{"books-":URL},"other":{"notes-":URL}});
    Manager::new_with_policy(
        Policy::parse(&rules.to_string()).unwrap(),
        host.clone(),
        ManagerOptions {
            public_url: None,
            stdio_enabled: false,
            timings: fast_timings(),
            worker_cwd: std::env::current_dir().unwrap(),
        },
    )
}

fn put(name: &str) -> Put {
    let entry = json!({"type":"http","url":URL,"auth":{"type":"oauth"}});
    Put {
        server: name.into(),
        fingerprint: fingerprint(&entry),
        entry,
    }
}

fn remove(name: &str) -> Remove {
    Remove {
        server: name.into(),
        fingerprint: put(name).fingerprint,
    }
}

#[test]
fn rejects_ambiguous_rules_and_variable_destinations() {
    for rules in [
        json!({"accounts":{"books":URL}}),
        json!({"accounts":{"books-":URL},"other":{"books-team-":URL}}),
        json!({"accounts":{"books-":"env://BOOKS"}}),
        json!({"accounts":{"books-":"https://books.example.com/mcp?q=x"}}),
        json!({"accounts":{"books-":"http://example.com/mcp"}}),
    ] {
        assert!(Policy::parse(&rules.to_string()).is_err());
    }
}

#[tokio::test]
async fn only_exact_entries_from_their_owner_can_be_saved() {
    let host = FakeHost::new();
    let m = manager(&host);
    for caller in [None, Some("other"), Some("unknown")] {
        assert_eq!(
            m.managed_put(caller, put(BOOK)).await.err(),
            Some(Code::NotOwner)
        );
    }
    for replacement in [
        json!({"headers":{"Other":"changed"}}),
        json!({"auth":{"type":"bearer"}}),
        json!({"url":"https://other.example.com/mcp"}),
        json!({"command":"other"}),
        json!({"workers_only":true}),
    ] {
        let mut request = put(BOOK);
        request
            .entry
            .as_object_mut()
            .unwrap()
            .extend(replacement.as_object().unwrap().clone());
        request.fingerprint = fingerprint(&request.entry);
        let reply: Reply<Saved> = m.managed_put(OWNER, request).await.into();
        assert_eq!(
            serde_json::to_value(reply).unwrap(),
            json!({"error":{"code":"INVALID_ENTRY"}})
        );
    }
    let mut bad = put(BOOK);
    bad.fingerprint = "0".repeat(64);
    assert_eq!(
        m.managed_put(OWNER, bad).await.err(),
        Some(Code::FingerprintMismatch)
    );
    assert!(host.vault(REGISTRY).is_none());
    m.shutdown().await;
}

#[tokio::test]
async fn concurrent_puts_survive_reload_and_removal_is_scoped() {
    let host = FakeHost::new();
    let m = manager(&host);
    let (one, two, again) = tokio::join!(
        m.managed_put(OWNER, put(BOOK)),
        m.managed_put(OWNER, put("books-two")),
        m.managed_put(OWNER, put(BOOK))
    );
    assert_ne!(one.unwrap().created, again.unwrap().created);
    assert!(two.unwrap().created);
    assert!(
        m.managed_list(Some("other"))
            .await
            .unwrap()
            .servers
            .is_empty()
    );
    assert_eq!(
        m.managed_remove(Some("other"), remove(BOOK)).await.err(),
        Some(Code::NotOwner)
    );
    let mut wrong = remove(BOOK);
    wrong.fingerprint = "1".repeat(64);
    assert_eq!(
        m.managed_remove(OWNER, wrong).await.err(),
        Some(Code::FingerprintMismatch)
    );
    m.shutdown().await;
    let m = manager(&host);
    m.reload().await.unwrap();
    assert_eq!(m.list().await.servers.len(), 2);
    assert!(m.managed_remove(OWNER, remove(BOOK)).await.unwrap().removed);
    assert!(!m.managed_remove(OWNER, remove(BOOK)).await.unwrap().removed);
    assert_eq!(m.list().await.servers[0].name, "books-two");
    assert_eq!(m.managed_list(OWNER).await.unwrap().servers.len(), 1);
    m.shutdown().await;
}

#[tokio::test]
async fn console_collision_neither_adopts_nor_overwrites_an_entry() {
    let host = FakeHost::new();
    let m = manager(&host);
    let hand = json!({"mcpServers":{(BOOK):put(BOOK).entry,"manual":{"disabled":true,"url":URL}}});
    host.set_manual(hand.clone());
    m.reload().await.unwrap();
    assert_eq!(
        m.managed_put(OWNER, put(BOOK)).await.err(),
        Some(Code::ManualConflict)
    );
    assert!(host.vault(REGISTRY).is_none());
    host.set_manual(json!({"mcpServers":{}}));
    m.managed_put(OWNER, put(BOOK)).await.unwrap();
    let before = host.vault(REGISTRY);
    host.set_manual(hand);
    m.reload().await.unwrap();
    assert!(m.managed_list(OWNER).await.unwrap().servers[0].conflict);
    assert_eq!(
        m.managed_remove(OWNER, remove(BOOK)).await.err(),
        Some(Code::ManualConflict)
    );
    assert_eq!(host.vault(REGISTRY), before);
    assert_eq!(m.list().await.servers.len(), 1);
    assert_eq!(server(&m, "manual").await["state"], "disabled");
    host.set_manual(Value::Null);
    m.reload().await.unwrap();
    assert_eq!(server(&m, BOOK).await["approved"], false);
    m.shutdown().await;
}

#[tokio::test]
async fn lost_swap_does_not_publish_and_invalid_storage_is_never_reset() {
    let host = FakeHost::new();
    let m = manager(&host);
    host.refuse_next_swap();
    assert_eq!(
        m.managed_put(OWNER, put(BOOK)).await.err(),
        Some(Code::Unavailable)
    );
    assert!(m.list().await.servers.is_empty());
    assert!(host.vault(REGISTRY).is_none());
    host.set_secret("secret://MCP_CLIENT_MANAGED", "invalid");
    assert_eq!(
        m.managed_put(OWNER, put(BOOK)).await.err(),
        Some(Code::Unavailable)
    );
    assert_eq!(host.vault(REGISTRY).as_deref(), Some("invalid"));
    m.shutdown().await;
}

#[tokio::test]
async fn registry_outage_does_not_block_unrelated_console_edits() {
    let host = FakeHost::new();
    let m = manager(&host);
    host.set_manual(json!({"mcpServers":{"manual":{"url":URL,"disabled":true}}}));
    host.forbid("secret://MCP_CLIENT_MANAGED");
    assert!(m.reload().await.is_err());
    assert_eq!(server(&m, "manual").await["state"], "disabled");
    assert_eq!(m.managed_list(OWNER).await.err(), Some(Code::Unavailable));
    m.shutdown().await;
}

#[tokio::test]
async fn managed_login_uses_only_the_native_callback_and_its_own_session_slot() {
    use mcp_client::functions::{CallbackOutcome, OAUTH_CALLBACK, callback_page, handle_callback};
    use mcp_client::server::State;
    use support::{
        WAIT,
        as_mock::{AsMock, frame},
        mcp_mock::echo_mock,
    };
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mock = echo_mock().await;
    let issuer = AsMock::start(&mock).await;
    let host = FakeHost::new();
    host.set_http_port(Some(4321));
    let policy = Policy::parse(&json!({"accounts":{"books-":mock.url()}}).to_string()).unwrap();
    let m = Manager::new_with_policy(
        policy,
        host.clone(),
        ManagerOptions {
            public_url: None,
            stdio_enabled: false,
            timings: fast_timings(),
            worker_cwd: std::env::current_dir().unwrap(),
        },
    );
    let mut req = put(BOOK);
    req.entry["url"] = json!(mock.url());
    req.fingerprint = fingerprint(&req.entry);
    let saved = m.managed_put(OWNER, req).await.unwrap();
    m.approve(BOOK, Some(&saved.fingerprint)).await.unwrap();
    assert!(m.wait_for(BOOK, State::NeedsLogin, WAIT).await);
    let start = m.login_start(BOOK).await.unwrap();
    let callback = issuer.authorize_redirect(&start.authorize_url);
    assert!(m.login_complete(&callback).await.is_err());
    assert!(issuer.token_requests().await.is_empty());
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
    m.set_callback_observer("route");
    let mut unrelated = ctx.clone();
    unrelated.activation.as_mut().unwrap().observer_id = "other".into();
    assert!(
        iii_sdk::scope(unrelated, m.login_complete(&callback))
            .await
            .is_err()
    );
    assert!(issuer.token_requests().await.is_empty());
    let page = iii_sdk::scope(ctx, handle_callback(&m, &*host, frame(&callback))).await;
    assert_eq!(
        serde_json::to_value(page).unwrap(),
        serde_json::to_value(callback_page(CallbackOutcome::Connected)).unwrap()
    );
    assert!(host.vault("MCP_CLIENT_BOOKS_ONE_OAUTH").is_none());
    assert!(host.vault("MCP_CLIENT__BOOKS_ONE_OAUTH").is_some());
    m.managed_remove(
        OWNER,
        Remove {
            server: BOOK.into(),
            fingerprint: saved.fingerprint,
        },
    )
    .await
    .unwrap();
    let saved: Value =
        serde_json::from_str(&host.vault("MCP_CLIENT__BOOKS_ONE_OAUTH").unwrap()).unwrap();
    assert_eq!(saved.get("credentials"), Some(&Value::Null));
    m.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn the_vault_can_start_after_the_configuration_observer() {
    let host = FakeHost::new();
    let m = manager(&host);
    m.managed_put(OWNER, put(BOOK)).await.unwrap();
    m.shutdown().await;
    let fresh = manager(&host);
    host.set_unreachable(true);
    assert!(fresh.reload_after_change().await.is_err());
    // Let the first three retries fail. Recovery must not need another edit.
    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
    assert!(fresh.list().await.servers.is_empty());
    host.set_unreachable(false);
    tokio::time::sleep(std::time::Duration::from_secs(6)).await;
    assert_eq!(server(&fresh, BOOK).await["state"], "unapproved");
    fresh.shutdown().await;
}

#[tokio::test]
async fn retired_owner_does_not_reserve_a_console_name() {
    use mcp_client::functions::SessionRequest;
    let host = FakeHost::new();
    let original = manager(&host);
    original.managed_put(OWNER, put(BOOK)).await.unwrap();
    original.shutdown().await;
    let saved = host.vault(REGISTRY);
    let manual = put(BOOK);
    host.set_manual(json!({"mcpServers":{(BOOK):manual.entry}}));
    let policy = Policy::parse(&json!({"other":{"books-":URL}}).to_string()).unwrap();
    let m = Manager::new_with_policy(
        policy,
        host.clone(),
        ManagerOptions {
            public_url: None,
            stdio_enabled: false,
            timings: fast_timings(),
            worker_cwd: std::env::current_dir().unwrap(),
        },
    );
    m.reload().await.unwrap();
    assert_eq!(server(&m, BOOK).await["manual"], true);
    assert_eq!(server(&m, BOOK).await["approved"], false);
    m.approve(BOOK, Some(&manual.fingerprint)).await.unwrap();
    let selected: SessionRequest = serde_json::from_value(
        json!({"manual_server":BOOK,"manual_fingerprint":manual.fingerprint}),
    )
    .unwrap();
    assert!(selected.select(&m).await.is_ok());
    assert_eq!(host.vault(REGISTRY), saved);
    m.shutdown().await;
}

#[tokio::test]
async fn one_session_does_not_serialize_other_accounts() {
    use mcp_client::functions::SessionRequest;
    let host = FakeHost::new();
    let m = manager(&host);
    let select =
        |name: &str| serde_json::from_value::<SessionRequest>(json!({"server":name})).unwrap();
    let first = select("one");
    let (_, held) = first.select(&m).await.unwrap();
    assert!(held.is_some());
    // Poll a writer until it waits for the first name. A global read
    // lease would now put all later readers behind that writer.
    host.set_manual(json!({"mcpServers":{"one":{"disabled":true,"url":URL}}}));
    let edit = m.reload();
    tokio::pin!(edit);
    assert!(futures::poll!(&mut edit).is_pending());
    let second = select("two");
    assert!(
        tokio::time::timeout(support::WAIT, second.select(&m))
            .await
            .unwrap()
            .is_ok()
    );
    assert!(futures::FutureExt::now_or_never(first.select(&m)).is_none());
    drop(held);
    edit.await.unwrap();
    assert_eq!(server(&m, "one").await["state"], "disabled");
    m.shutdown().await;
}
