//! A Socket Mode connection the configuration has moved away from (another
//! workspace, app token or API root) takes no new work: a frame that reaches it
//! while its replacement is being prepared is left unacknowledged, so Slack
//! delivers it again to the connection now asked for.

mod support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use iii_sdk::IIIClient;
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::RwLock;

use slack::WorkerConfig;
use slack::configuration::ConfigCell;
use slack::deps::Deps;
use support::standin::{self, Response, fetch};

#[tokio::test]
async fn a_frame_for_a_connection_being_replaced_is_left_unacknowledged() {
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;

    // A Socket Mode server that sends the frames it is handed and records the
    // client's acknowledgements.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_url = format!("ws://{}/socket", listener.local_addr().unwrap());
    let (frames, mut to_send) = tokio::sync::mpsc::unbounded_channel::<String>();
    let acks: Arc<Mutex<Vec<String>>> = Arc::default();
    let opened = Arc::new(AtomicUsize::new(0));
    tokio::spawn({
        let (acks, opened) = (acks.clone(), opened.clone());
        async move {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let Ok(ws) = tokio_tungstenite::accept_async(stream).await else {
                return;
            };
            opened.fetch_add(1, Ordering::SeqCst);
            let (mut write, mut read) = ws.split();
            loop {
                tokio::select! {
                    Some(frame) = to_send.recv() => {
                        let _ = write.send(Message::Text(frame.into())).await;
                    }
                    msg = read.next() => match msg {
                        Some(Ok(Message::Text(text))) => acks.lock().unwrap().push(text.to_string()),
                        Some(Ok(_)) => {}
                        _ => break,
                    },
                }
            }
        }
    });
    let http = standin::start(move |r| {
        if r.path == "/api/apps.connections.open" {
            Response::json(json!({ "ok": true, "url": ws_url }))
        } else {
            Response::json(json!({ "ok": true, "user_id": "UBOT" }))
        }
    })
    .await;
    let in_a = WorkerConfig {
        bot_token: "xoxb-a".into(),
        app_token: Some("xapp-a".into()),
        api_base_url: format!("{}/api", http.origin),
        ..WorkerConfig::default()
    };
    let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(in_a.clone())));
    let iii = Arc::new(IIIClient::new("ws://127.0.0.1:9"));
    let deps = Arc::new(Deps::with_secret_fetch(
        iii,
        cell.clone(),
        fetch(Arc::default()),
    ));
    slack::ingress::apply(&deps).await;
    let acked = |id: &str| {
        let acks = acks.clone();
        let id = id.to_string();
        move || acks.lock().unwrap().iter().any(|a| a.contains(&id))
    };
    let within = |seen: Box<dyn Fn() -> bool + Send>| async move {
        tokio::time::timeout(Duration::from_secs(2), async {
            while !seen() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .is_ok()
    };
    assert!(
        within(Box::new({
            let opened = opened.clone();
            move || opened.load(Ordering::SeqCst) == 1
        }))
        .await
    );

    // Still the configured connection: acknowledged.
    frames
        .send(json!({ "envelope_id": "E-kept" }).to_string())
        .unwrap();
    assert!(
        within(Box::new(acked("E-kept"))).await,
        "acknowledged while configured"
    );

    // The configuration moves to another app token; its apply is still waiting
    // on auth.test, so this connection is not stopped yet.
    *cell.write().await = Arc::new(WorkerConfig {
        app_token: Some("xapp-b".into()),
        ..in_a
    });
    frames
        .send(json!({ "envelope_id": "E-moved" }).to_string())
        .unwrap();
    assert!(
        !within(Box::new(acked("E-moved"))).await,
        "left unacknowledged, so Slack sends it again to the connection now asked for"
    );
    slack::ingress::shutdown(&deps).await;
}

#[tokio::test]
async fn a_loop_configured_away_and_back_reconnects() {
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;

    // A Socket Mode server that counts connections and, on demand, tells the
    // current one to reconnect (Slack's routine `disconnect` frame).
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_url = format!("ws://{}/socket", listener.local_addr().unwrap());
    let opened = Arc::new(AtomicUsize::new(0));
    let current: Arc<Mutex<Option<tokio::sync::mpsc::UnboundedSender<String>>>> = Arc::default();
    tokio::spawn({
        let (opened, current) = (opened.clone(), current.clone());
        async move {
            while let Ok((stream, _)) = listener.accept().await {
                let Ok(ws) = tokio_tungstenite::accept_async(stream).await else {
                    continue;
                };
                opened.fetch_add(1, Ordering::SeqCst);
                let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
                *current.lock().unwrap() = Some(tx);
                tokio::spawn(async move {
                    let (mut write, mut read) = ws.split();
                    loop {
                        tokio::select! {
                            Some(frame) = rx.recv() => {
                                let _ = write.send(Message::Text(frame.into())).await;
                            }
                            msg = read.next() => if !matches!(msg, Some(Ok(_))) { break },
                        }
                    }
                });
            }
        }
    });
    let http = standin::start(move |r| {
        if r.path == "/api/apps.connections.open" {
            Response::json(json!({ "ok": true, "url": ws_url }))
        } else {
            Response::json(json!({ "ok": true, "user_id": "UBOT" }))
        }
    })
    .await;
    let in_a = WorkerConfig {
        bot_token: "xoxb-a".into(),
        app_token: Some("xapp-a".into()),
        api_base_url: format!("{}/api", http.origin),
        ..WorkerConfig::default()
    };
    let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(in_a.clone())));
    let iii = Arc::new(IIIClient::new("ws://127.0.0.1:9"));
    let deps = Arc::new(Deps::with_secret_fetch(
        iii,
        cell.clone(),
        fetch(Arc::default()),
    ));
    let opened_reaches = |n: usize| {
        let opened = opened.clone();
        async move {
            tokio::time::timeout(Duration::from_secs(5), async {
                while opened.load(Ordering::SeqCst) < n {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .is_ok()
        }
    };
    slack::ingress::apply(&deps).await;
    assert!(opened_reaches(1).await, "the first connection opens");

    // A reload to another app token lands; Slack then refreshes the connection.
    *cell.write().await = Arc::new(WorkerConfig {
        app_token: Some("xapp-b".into()),
        ..in_a.clone()
    });
    let tx = current.lock().unwrap().clone().expect("a connection");
    tx.send(json!({ "type": "disconnect" }).to_string())
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    // The reload is reverted before its apply: the loop is still the one asked for.
    *cell.write().await = Arc::new(in_a);
    slack::ingress::apply(&deps).await;
    assert!(
        opened_reaches(2).await,
        "the loop reconnects once the configuration asks for it again"
    );
    slack::ingress::shutdown(&deps).await;
}
