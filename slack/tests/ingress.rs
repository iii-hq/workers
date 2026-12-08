//! `ingress::apply` reconciles the bridge transports from the configuration as
//! it is after `auth.test`, so a reload that lands while auth.test is in flight
//! (here: one adding an app_token) is not undone.

mod support;

use std::sync::{Arc, Mutex};

use iii_sdk::IIIClient;
use serde_json::json;
use tokio::sync::RwLock;

use slack::WorkerConfig;
use slack::configuration::ConfigCell;
use slack::deps::Deps;
use support::standin::{self, Response, fetch};

#[tokio::test]
async fn a_reload_during_auth_test_is_not_undone() {
    let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(WorkerConfig::default())));
    // The configuration the reload installs, filled in once the stand-in's
    // address is known.
    let reloaded: Arc<Mutex<Option<WorkerConfig>>> = Arc::default();
    let slack = standin::start({
        let cell = cell.clone();
        let reloaded = reloaded.clone();
        move |r| {
            if r.path == "/api/auth.test"
                && let Some(next) = reloaded.lock().unwrap().take()
            {
                // The reload lands while auth.test is in flight.
                *cell.try_write().expect("nobody holds the config") = Arc::new(next);
            }
            Response::json(json!({ "ok": true, "user_id": "UBOT" }))
        }
    })
    .await;
    let boot = WorkerConfig {
        bot_token: "xoxb-bot".into(),
        api_base_url: format!("{}/api", slack.origin),
        ..WorkerConfig::default()
    };
    *reloaded.lock().unwrap() = Some(WorkerConfig {
        app_token: Some("xapp-1".into()),
        ..boot.clone()
    });
    *cell.write().await = Arc::new(boot);

    let iii = Arc::new(IIIClient::new("ws://127.0.0.1:9"));
    let deps = Arc::new(Deps::with_secret_fetch(iii, cell, fetch(Arc::default())));
    slack::ingress::apply(&deps).await;

    assert!(
        deps.socket_cancel.lock().await.is_some(),
        "socket mode follows the reloaded configuration"
    );
    slack::ingress::shutdown(&deps).await;
}
