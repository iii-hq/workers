//! `ingress::apply` reconciles the bridge transports from the configuration as
//! it is after `auth.test`, so a reload that lands while auth.test is in flight
//! (here: one adding an app_token) is not undone; and a Socket Mode connection
//! follows the default workspace, app token and API root it was opened for.

mod support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use tokio::net::TcpListener;

use iii_sdk::IIIClient;
use serde_json::json;
use tokio::sync::RwLock;

use slack::WorkerConfig;
use slack::configuration::ConfigCell;
use slack::deps::Deps;
use slack::workspaces::WorkspaceConfig;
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
        deps.socket.lock().await.is_some(),
        "socket mode follows the reloaded configuration"
    );
    slack::ingress::shutdown(&deps).await;
}

/// A Socket Mode stand-in: an HTTP stand-in whose `apps.connections.open`
/// (for one app token) hands out a WebSocket URL, and a WebSocket server that
/// counts connections opened and closed and never closes one itself.
struct SocketSlack {
    http: standin::StandIn,
    opened: Arc<AtomicUsize>,
    closed: Arc<AtomicUsize>,
}

async fn socket_slack(app_token: &'static str) -> SocketSlack {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_url = format!("ws://{}/socket", listener.local_addr().unwrap());
    let opened = Arc::new(AtomicUsize::new(0));
    let closed = Arc::new(AtomicUsize::new(0));
    tokio::spawn({
        let (opened, closed) = (opened.clone(), closed.clone());
        async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (opened, closed) = (opened.clone(), closed.clone());
                tokio::spawn(async move {
                    let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                        return;
                    };
                    opened.fetch_add(1, Ordering::SeqCst);
                    // Read until the client goes; the server never disconnects.
                    while let Some(Ok(frame)) = ws.next().await {
                        if frame.is_close() {
                            break;
                        }
                    }
                    closed.fetch_add(1, Ordering::SeqCst);
                });
            }
        }
    });
    let http = standin::start(move |r| {
        if r.path == "/api/apps.connections.open" {
            if r.header("authorization") == Some(&format!("Bearer {app_token}")) {
                Response::json(json!({ "ok": true, "url": ws_url }))
            } else {
                Response::json(json!({ "ok": false, "error": "invalid_auth" }))
            }
        } else {
            Response::json(json!({ "ok": true, "user_id": "UBOT" }))
        }
    })
    .await;
    SocketSlack {
        http,
        opened,
        closed,
    }
}

impl SocketSlack {
    fn counts(&self) -> (usize, usize) {
        (
            self.opened.load(Ordering::SeqCst),
            self.closed.load(Ordering::SeqCst),
        )
    }
}

/// Wait until `slack`'s (opened, closed) counts are `want`.
async fn until(slack: &SocketSlack, want: (usize, usize)) {
    let waited = tokio::time::timeout(Duration::from_secs(5), async {
        while slack.counts() != want {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(
        waited.is_ok(),
        "counts {:?}, wanted {want:?}",
        slack.counts()
    );
}

#[tokio::test]
async fn a_new_default_workspace_moves_the_socket_at_once() {
    let a = socket_slack("xapp-a").await;
    let b = socket_slack("xapp-b").await;
    let in_a = WorkerConfig {
        bot_token: "xoxb-a".into(),
        app_token: Some("xapp-a".into()),
        api_base_url: format!("{}/api", a.http.origin),
        ..WorkerConfig::default()
    };
    let in_b = WorkerConfig {
        app_token: Some("xapp-b".into()),
        default_workspace: Some("b".into()),
        workspaces: [(
            "b".to_string(),
            WorkspaceConfig {
                bot_token: Some("xoxb-b".into()),
                api_base_url: Some(format!("{}/api", b.http.origin)),
                ..WorkspaceConfig::default()
            },
        )]
        .into(),
        ..WorkerConfig::default()
    };
    in_b.validate().unwrap();
    let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(in_a.clone())));
    let iii = Arc::new(IIIClient::new("ws://127.0.0.1:9"));
    let deps = Arc::new(Deps::with_secret_fetch(
        iii,
        cell.clone(),
        fetch(Arc::default()),
    ));

    slack::ingress::apply(&deps).await;
    until(&a, (1, 0)).await;

    // A reload with the same identity keeps the connection.
    *cell.write().await = Arc::new(in_a.clone());
    slack::ingress::apply(&deps).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(a.counts(), (1, 0), "the connection was kept");

    // The default workspace moves to B (another app token, another API root):
    // A's connection closes without A disconnecting it, and B's opens.
    *cell.write().await = Arc::new(in_b);
    slack::ingress::apply(&deps).await;
    until(&a, (1, 1)).await;
    until(&b, (1, 0)).await;

    slack::ingress::shutdown(&deps).await;
    until(&b, (1, 1)).await;
}

#[tokio::test]
async fn a_failed_auth_test_keeps_only_the_same_bots_identity() {
    // Stand-in A answers auth.test once, then refuses it; stand-in B always refuses.
    let a_calls = Arc::new(AtomicUsize::new(0));
    let a = standin::start({
        let a_calls = a_calls.clone();
        move |_| {
            if a_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                Response::json(json!({ "ok": true, "user_id": "UBOT_A" }))
            } else {
                Response::json(json!({ "ok": false, "error": "ratelimited" }))
            }
        }
    })
    .await;
    let b =
        standin::start(|_| Response::json(json!({ "ok": false, "error": "invalid_auth" }))).await;
    let entry = |token: &str, origin: &str| WorkspaceConfig {
        bot_token: Some(token.into()),
        user_token: None,
        observe_as_person: false,
        api_base_url: Some(format!("{origin}/api")),
    };
    let with_default = |name: &str| WorkerConfig {
        default_workspace: Some(name.into()),
        workspaces: [
            ("a".to_string(), entry("xoxb-a", &a.origin)),
            ("b".to_string(), entry("xoxb-b", &b.origin)),
        ]
        .into(),
        ..WorkerConfig::default()
    };
    let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(with_default("a"))));
    let iii = Arc::new(IIIClient::new("ws://127.0.0.1:9"));
    let deps = Arc::new(Deps::with_secret_fetch(
        iii,
        cell.clone(),
        fetch(Arc::default()),
    ));
    let user_id = |deps: &Arc<Deps>| {
        let deps = deps.clone();
        async move {
            deps.identity
                .read()
                .await
                .as_ref()
                .and_then(|i| i.user_id.clone())
        }
    };

    slack::ingress::apply(&deps).await;
    assert_eq!(user_id(&deps).await.as_deref(), Some("UBOT_A"));

    // Same bot, auth.test fails: the cached identity is still this bot's.
    slack::ingress::apply(&deps).await;
    assert_eq!(user_id(&deps).await.as_deref(), Some("UBOT_A"));

    // The default moves to B and B's auth.test fails: A's identity must not stay.
    *cell.write().await = Arc::new(with_default("b"));
    slack::ingress::apply(&deps).await;
    assert_eq!(user_id(&deps).await, None);
}

#[tokio::test]
async fn an_auth_test_for_a_bot_replaced_during_the_call_is_discarded() {
    let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(WorkerConfig::default())));
    let reloaded: Arc<Mutex<Option<WorkerConfig>>> = Arc::default();
    let slack = standin::start({
        let cell = cell.clone();
        let reloaded = reloaded.clone();
        move |r| {
            if r.path == "/api/auth.test"
                && let Some(next) = reloaded.lock().unwrap().take()
            {
                // The default bot is replaced while the old bot's auth.test is in flight.
                *cell.try_write().expect("nobody holds the config") = Arc::new(next);
            }
            Response::json(json!({ "ok": true, "user_id": "UBOT_OLD" }))
        }
    })
    .await;
    let boot = WorkerConfig {
        bot_token: "xoxb-old".into(),
        api_base_url: format!("{}/api", slack.origin),
        ..WorkerConfig::default()
    };
    *reloaded.lock().unwrap() = Some(WorkerConfig {
        bot_token: "xoxb-new".into(),
        ..boot.clone()
    });
    *cell.write().await = Arc::new(boot);

    let iii = Arc::new(IIIClient::new("ws://127.0.0.1:9"));
    let deps = Arc::new(Deps::with_secret_fetch(iii, cell, fetch(Arc::default())));
    slack::ingress::apply(&deps).await;

    assert!(
        deps.identity.read().await.is_none(),
        "the old bot's identity is not kept for the new bot's events"
    );
    assert!(deps.identity_bot.lock().await.is_none());
}

#[test]
fn two_spellings_of_one_api_root_are_one_bot() {
    let with_root = |root: &str| WorkerConfig {
        bot_token: "xoxb-bot".into(),
        api_base_url: root.into(),
        ..WorkerConfig::default()
    };
    let key = |root: &str| slack::ingress::bot_key(&with_root(root));
    assert_eq!(key("https://slack.com/api"), key("https://SLACK.COM/api/"));
    assert_ne!(
        key("https://slack.com/api"),
        key("https://slack-gov.com/api")
    ); // The Socket Mode connection's identity keys the root the same way.
    let socket = |root: &str| {
        slack::ingress::SocketIdentity::of(&WorkerConfig {
            app_token: Some("xapp-1".into()),
            ..with_root(root)
        })
    };
    assert!(socket("https://slack.com/api").is_some());
    assert_eq!(
        socket("https://slack.com/api"),
        socket("https://SLACK.COM/api/")
    );
    assert_ne!(
        socket("https://slack.com/api"),
        socket("https://slack-gov.com/api")
    );
}

#[tokio::test]
async fn a_failed_auth_test_while_the_bot_changes_keeps_no_identity() {
    let calls = Arc::new(AtomicUsize::new(0));
    let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(WorkerConfig::default())));
    let reloaded: Arc<Mutex<Option<WorkerConfig>>> = Arc::default();
    let slack = standin::start({
        let (calls, cell, reloaded) = (calls.clone(), cell.clone(), reloaded.clone());
        move |_| {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                return Response::json(json!({ "ok": true, "user_id": "UBOT_B" }));
            }
            // The second check fails while a reload to another bot lands.
            if let Some(next) = reloaded.lock().unwrap().take() {
                *cell.try_write().expect("nobody holds the config") = Arc::new(next);
            }
            Response::json(json!({ "ok": false, "error": "ratelimited" }))
        }
    })
    .await;
    let bot_b = WorkerConfig {
        bot_token: "xoxb-b".into(),
        api_base_url: format!("{}/api", slack.origin),
        ..WorkerConfig::default()
    };
    *cell.write().await = Arc::new(bot_b.clone());
    let iii = Arc::new(IIIClient::new("ws://127.0.0.1:9"));
    let deps = Arc::new(Deps::with_secret_fetch(iii, cell, fetch(Arc::default())));

    slack::ingress::apply(&deps).await;
    assert!(
        deps.identity.read().await.is_some(),
        "B's identity is cached"
    );

    *reloaded.lock().unwrap() = Some(WorkerConfig {
        bot_token: "xoxb-c".into(),
        ..bot_b
    });
    slack::ingress::apply(&deps).await;
    assert!(
        deps.identity.read().await.is_none(),
        "B's id is not kept for C's events"
    );
}
