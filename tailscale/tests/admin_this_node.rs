//! Without `this-device` in the node guard, admin API changes aimed at the node the worker runs
//! on are refused before any change is sent.
#![cfg(unix)]

mod stand_in;

use serde_json::{Value, json};
use stand_in::{World, hook_token, world_with};
use tailscale::functions::devices::{
    self, AuthorizeInput, DeviceInput, IpInput, KeyExpiryInput, RenameInput, RoutesInput, TagsInput,
};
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
            ports: vec![],
            allow,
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
