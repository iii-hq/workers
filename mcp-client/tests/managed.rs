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
