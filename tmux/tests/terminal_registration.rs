//! `tmux::terminal::*` against a scripted engine: every Console terminal
//! function registers with `observable: false`, since `open` returns the
//! terminal's access key, every other call carries it, `write` carries the
//! keystrokes and `upload` the file being pasted. So do the account functions
//! that carry a token, a sign-in's link or its code.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tmux::accounts::codex_home::Homes;
use tmux::accounts::project::Projects;
use tmux::collector::{Collector, ConsoleClients};
use tmux::config::WorkerConfig;
use tmux::events::Monitor;
use tmux::functions::{Ctx, accounts};
use tmux::terminal::{self, TerminalManager};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMessage;

/// A loopback engine that advertises observe.v2 and hands every frame the
/// worker sends to the returned receiver.
async fn engine() -> (String, mpsc::UnboundedReceiver<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("ws://{}", listener.local_addr().unwrap());
    let (captured_tx, captured) = mpsc::unbounded_channel::<Value>();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        let hello = json!({
            "type": "workerregistered",
            "worker_id": "tmux-test",
            "features": ["observe.v1", "observe.v2"],
        });
        if ws
            .send(WsMessage::Text(hello.to_string().into()))
            .await
            .is_err()
        {
            return;
        }
        while let Some(Ok(message)) = ws.next().await {
            match message {
                WsMessage::Text(text) => {
                    let _ = captured_tx.send(serde_json::from_str(&text).unwrap());
                }
                WsMessage::Ping(data) => {
                    if ws.send(WsMessage::Pong(data)).await.is_err() {
                        break;
                    }
                }
                WsMessage::Close(_) => break,
                _ => {}
            }
        }
    });
    (address, captured)
}

/// The first `count` functions registered, by id.
async fn registered(
    captured: &mut mpsc::UnboundedReceiver<Value>,
    count: usize,
) -> BTreeMap<String, Value> {
    let mut registrations = BTreeMap::new();
    tokio::time::timeout(Duration::from_secs(10), async {
        while registrations.len() < count {
            let frame = captured.recv().await.unwrap();
            if frame["type"] == "registerfunction" {
                registrations.insert(frame["id"].as_str().unwrap().to_string(), frame);
            }
        }
    })
    .await
    .expect("every function registers");
    registrations
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_token_and_the_code_take_no_observers() {
    let (address, mut captured) = engine().await;
    let iii = register_worker(&address, InitOptions::default());
    let collector = Arc::new(Collector::sandboxed(
        WorkerConfig::default().into_shared(),
        ConsoleClients::default(),
    ));
    assert!(!collector.accounts().can_fetch());
    let ctx = Ctx {
        monitor: Monitor::new(iii.clone(), collector.clone()),
        collector,
        transcripts: Default::default(),
        projects: Projects::of(iii.clone()),
        codex_homes: Homes::of(iii.clone()),
    };
    accounts::register(&iii, &Arc::new(ctx));

    let all = accounts::catalog().len() + accounts::internal_catalog().len();
    for (id, registration) in registered(&mut captured, all).await {
        let closed = [
            "tmux::accounts::credential",
            "tmux::accounts::login_start",
            "tmux::accounts::login_code",
        ]
        .contains(&id.as_str());
        let observable = &registration["observable"];
        assert_eq!(*observable == false, closed, "{registration}");
    }

    tokio::task::spawn_blocking(move || iii.shutdown())
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn console_terminal_functions_cannot_be_observed() {
    let (address, mut captured) = engine().await;
    let iii = register_worker(&address, InitOptions::default());
    let config = WorkerConfig::default().into_shared();
    let console = ConsoleClients::default();
    let collector = Arc::new(Collector::sandboxed(config, console.clone()));
    // No test reads this computer's Claude Code sign-in or reaches the network.
    assert!(!collector.accounts().can_fetch());
    let manager = TerminalManager::new(
        Arc::new(iii.clone()),
        collector,
        console,
        Arc::new(|| {}),
        Arc::new(|| Some(true)),
    );
    terminal::register(&iii, manager);

    let expected: Vec<&str> = terminal::FUNCTIONS.iter().map(|(id, _)| *id).collect();
    // It carries the image the person pastes, like write carries keystrokes.
    assert!(expected.contains(&"tmux::terminal::upload"));
    assert!(!expected.contains(&"tmux::terminal::upload-image"));
    let registrations = registered(&mut captured, expected.len()).await;
    for id in expected {
        let registration = &registrations[id];
        assert_eq!(registration["observable"], false, "{registration}");
        assert!(registration.get("private").is_none(), "{registration}");
        assert_eq!(registration["metadata"]["internal"], true, "{registration}");
    }

    tokio::task::spawn_blocking(move || iii.shutdown())
        .await
        .unwrap();
}
