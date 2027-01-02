//! Without `this-device` in the node guard, admin API changes that can cut off the node the worker
//! runs on are refused before any change is sent.
#![cfg(unix)]

mod stand_in;

use serde_json::{Value, json};
use stand_in::{World, hook_token, world_with};
use tailscale::functions::devices::{
    self, AuthorizeInput, DeviceInput, IpInput, KeyExpiryInput, RenameInput, RoutesInput, TagsInput,
};
use tailscale::functions::tailnet::{self, DnsSetInput, SettingsSetInput, UserInput};
use tailscale::guard::{NodeAction, NodeGuard};
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

const THIS_NODE: &str = "nThisCNTRL";

/// A worker with a guard, on a node whose local client answers `status`.
async fn guarded(name: &str, status: Value, allow: Vec<NodeAction>) -> World {
    let dir = std::env::temp_dir().join(format!("ts-this-node-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("status.json"), status.to_string()).unwrap();
    let cli = dir.join("tailscale");
    std::os::unix::fs::symlink(
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fakes/tailscale"),
        &cli,
    )
    .unwrap();
    world_with(hook_token(), |config| {
        config.tailscale_binary = cli.display().to_string();
        config.node_guard = Some(NodeGuard {
            allow,
            ..NodeGuard::default()
        });
    })
    .await
}

async fn names(w: &World, device: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(format!("/api/v2/device/{device}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(&w.server)
        .await;
}

async fn writes(w: &World) -> usize {
    let requests = w.server.received_requests().await.unwrap();
    requests
        .iter()
        .filter(|request| request.method.as_str() != "GET")
        .count()
}

/// Every device change, asked for `device`.
async fn change_all(w: &World, device: &str) -> Vec<Result<(), String>> {
    let api = &w.api;
    let device = || device.to_string();
    vec![
        devices::authorize(
            api,
            AuthorizeInput {
                device: device(),
                authorized: false,
            },
        )
        .await
        .map(drop),
        devices::delete(api, DeviceInput { device: device() })
            .await
            .map(drop),
        devices::expire(api, DeviceInput { device: device() })
            .await
            .map(drop),
        devices::rename(
            api,
            RenameInput {
                device: device(),
                name: "other".into(),
            },
        )
        .await
        .map(drop),
        devices::tags_set(
            api,
            TagsInput {
                device: device(),
                tags: vec!["tag:other".into()],
            },
        )
        .await
        .map(drop),
        devices::routes_set(
            api,
            RoutesInput {
                device: device(),
                routes: vec![],
            },
        )
        .await
        .map(drop),
        devices::key_expiry_set(
            api,
            KeyExpiryInput {
                device: device(),
                disabled: false,
            },
        )
        .await
        .map(drop),
        devices::ip_set(
            api,
            IpInput {
                device: device(),
                ipv4: "100.64.0.9".into(),
            },
        )
        .await
        .map(drop),
    ]
}

#[tokio::test]
async fn no_change_reaches_the_node_the_worker_runs_on() {
    let w = guarded("self", json!({"Self": {"ID": THIS_NODE}}), vec![]).await;
    // The API also takes a numeric id for the same device.
    names(&w, "92960230385", json!({"nodeId": THIS_NODE})).await;
    for device in [THIS_NODE, "92960230385"] {
        for result in change_all(&w, device).await {
            let error = result.unwrap_err();
            assert!(
                error.starts_with("refused:") && error.contains("`this-device`"),
                "{error}"
            );
        }
    }
    assert_eq!(writes(&w).await, 0);
}

#[tokio::test]
async fn another_device_changes_as_usual() {
    let w = guarded("other", json!({"Self": {"ID": THIS_NODE}}), vec![]).await;
    names(&w, "111", json!({"nodeId": "nOther"})).await;
    for verb in ["POST", "DELETE"] {
        Mock::given(method(verb))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .mount(&w.server)
            .await;
    }
    let results = change_all(&w, "111").await;
    assert!(results.iter().all(Result::is_ok), "{results:?}");
    assert_eq!(writes(&w).await, results.len());
}

#[tokio::test]
async fn a_device_that_cannot_be_told_apart_is_refused() {
    // The local client does not say which node this is.
    let w = guarded("unknown-self", json!({}), vec![]).await;
    for result in change_all(&w, "111").await {
        let error = result.unwrap_err();
        assert!(error.contains("which node this is"), "{error}");
    }
    assert_eq!(writes(&w).await, 0);

    // The API does not say which node the device is.
    let w = guarded("unknown-device", json!({"Self": {"ID": THIS_NODE}}), vec![]).await;
    names(&w, "111", json!({"id": "111"})).await;
    for result in change_all(&w, "111").await {
        let error = result.unwrap_err();
        assert!(error.contains("could not tell whether"), "{error}");
    }
    assert_eq!(writes(&w).await, 0);
}

#[tokio::test]
async fn the_guard_can_allow_this_device() {
    let w = guarded("allowed", json!({}), vec![NodeAction::ThisDevice]).await;
    Mock::given(method("DELETE"))
        .and(path(format!("/api/v2/device/{THIS_NODE}")))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&w.server)
        .await;
    let device = THIS_NODE.to_string();
    devices::delete(&w.api, DeviceInput { device })
        .await
        .unwrap();
}

/// `person@example.com` owns the node.
fn owned() -> Value {
    json!({
        "Self": {"ID": THIS_NODE, "UserID": 7},
        "User": {"7": {"LoginName": "person@example.com"}}
    })
}

/// Has the API answer every write, and `user` with `body`.
async fn answers(w: &World, user: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(format!("/api/v2/users/{user}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(&w.server)
        .await;
    for verb in ["POST", "PATCH"] {
        Mock::given(method(verb))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .mount(&w.server)
            .await;
    }
}

/// Suspending and deleting `user`.
async fn cut_off(w: &World, user: &str) -> [Result<(), String>; 2] {
    let input = || -> UserInput { serde_json::from_value(json!({"user": user})).unwrap() };
    [
        tailnet::users_suspend(&w.api, input()).await.map(drop),
        tailnet::users_delete(&w.api, input()).await.map(drop),
    ]
}

#[tokio::test]
async fn the_owner_of_this_node_is_not_suspended_or_deleted() {
    let w = guarded("owner", owned(), vec![]).await;
    answers(
        &w,
        "u1",
        json!({"id": "u1", "loginName": "Person@example.com"}),
    )
    .await;
    for result in cut_off(&w, "u1").await {
        let error = result.unwrap_err();
        assert!(
            error.starts_with("refused:") && error.contains("`this-device`"),
            "{error}"
        );
    }
    assert_eq!(writes(&w).await, 0);

    // Anyone else is changed as usual, and so is anyone when the node is tagged.
    let w = guarded("not-owner", owned(), vec![]).await;
    answers(
        &w,
        "u2",
        json!({"id": "u2", "loginName": "other@example.com"}),
    )
    .await;
    let tagged = json!({"Self": {"ID": THIS_NODE, "UserID": 9, "Tags": ["tag:server"]}});
    let t = guarded("tagged", tagged, vec![]).await;
    answers(
        &t,
        "u1",
        json!({"id": "u1", "loginName": "person@example.com"}),
    )
    .await;
    for (w, user) in [(&w, "u2"), (&t, "u1")] {
        let results = cut_off(w, user).await;
        assert!(results.iter().all(Result::is_ok), "{results:?}");
        assert_eq!(writes(w).await, 2);
    }
}

#[tokio::test]
async fn a_user_who_may_own_this_node_is_refused() {
    // The local client does not say who owns the node.
    let w = guarded(
        "unknown-owner",
        json!({"Self": {"ID": THIS_NODE, "UserID": 7}}),
        vec![],
    )
    .await;
    answers(
        &w,
        "u1",
        json!({"id": "u1", "loginName": "person@example.com"}),
    )
    .await;
    for result in cut_off(&w, "u1").await {
        let error = result.unwrap_err();
        assert!(error.contains("who owns this node"), "{error}");
    }
    assert_eq!(writes(&w).await, 0);

    // The API does not say who the user is.
    let w = guarded("unknown-user", owned(), vec![]).await;
    answers(&w, "u1", json!({"id": "u1"})).await;
    for result in cut_off(&w, "u1").await {
        let error = result.unwrap_err();
        assert!(error.contains("could not tell whether"), "{error}");
    }
    assert_eq!(writes(&w).await, 0);
}

#[tokio::test]
async fn magicdns_and_https_stay_on() {
    let dns = |magic_dns: bool| -> DnsSetInput {
        serde_json::from_value(json!({"config": {
            "nameservers": [], "split_dns": {}, "search_paths": [],
            "magic_dns": magic_dns, "override_local_dns": false,
        }}))
        .unwrap()
    };
    let https = |https_enabled: Option<bool>| -> SettingsSetInput {
        serde_json::from_value(json!({"settings": {
            "https_enabled": https_enabled, "devices_approval_on": true,
        }}))
        .unwrap()
    };
    let w = guarded("tailnet-wide", owned(), vec![]).await;
    answers(&w, "u1", json!({})).await;
    let error = tailnet::dns_set(&w.api, dns(false)).await.unwrap_err();
    assert!(
        error.starts_with("refused:") && error.contains("MagicDNS"),
        "{error}"
    );
    let error = tailnet::settings_set(&w.api, https(Some(false)))
        .await
        .unwrap_err();
    assert!(
        error.starts_with("refused:") && error.contains("HTTPS"),
        "{error}"
    );
    assert_eq!(writes(&w).await, 0);

    // Everything else about them can change.
    tailnet::dns_set(&w.api, dns(true)).await.unwrap();
    for enabled in [None, Some(true)] {
        tailnet::settings_set(&w.api, https(enabled)).await.unwrap();
    }
    assert_eq!(writes(&w).await, 3);

    // With `this-device`, both can be turned off, and the owner suspended.
    let w = guarded("all-allowed", owned(), vec![NodeAction::ThisDevice]).await;
    answers(
        &w,
        "u1",
        json!({"id": "u1", "loginName": "person@example.com"}),
    )
    .await;
    tailnet::dns_set(&w.api, dns(false)).await.unwrap();
    tailnet::settings_set(&w.api, https(Some(false)))
        .await
        .unwrap();
    let results = cut_off(&w, "u1").await;
    assert!(results.iter().all(Result::is_ok), "{results:?}");
}
