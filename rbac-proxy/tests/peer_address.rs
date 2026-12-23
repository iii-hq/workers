//! The auth function is told the peer with its port (`peer_address`) on `/`
//! and `/otel`, next to the unchanged `ip_address`.
//!
//! A stand-in engine takes the proxy's control connection, records the input
//! of every auth function call, and refuses each one (no result), so no
//! upstream engine is needed.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use rbac_proxy::config::WorkerConfig;
use rbac_proxy::server::{ProxyState, ServerHandle};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpSocket};
use tokio::sync::{RwLock, mpsc};
use tokio_tungstenite::tungstenite::Message;

const AUTH_FN: &str = "test::auth";

/// A control-connection engine: every `test::auth` call's input goes to the
/// returned receiver and is answered with no result (a refusal).
async fn auth_recorder() -> (String, mpsc::UnboundedReceiver<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let tx = tx.clone();
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(tcp).await else {
                    return;
                };
                while let Some(Ok(message)) = ws.next().await {
                    let Message::Text(text) = message else {
                        continue;
                    };
                    let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                        continue;
                    };
                    if frame["type"] != "invokefunction" || frame["function_id"] != AUTH_FN {
                        continue;
                    }
                    let _ = tx.send(frame["data"].clone());
                    let answer = json!({ "type": "invocationresult",
                        "invocation_id": frame["invocation_id"],
                        "function_id": frame["function_id"], "result": null });
                    if ws.send(Message::text(answer.to_string())).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    (url, rx)
}

/// A proxy on `host` with an auth function, serving `/` and `/otel`.
async fn proxy(host: &str, control: &str) -> Option<(ServerHandle, SocketAddr)> {
    let mut cfg = WorkerConfig {
        engine_url: "ws://127.0.0.1:1".to_string(),
        ..WorkerConfig::default()
    };
    cfg.rbac.auth_function_id = Some(AUTH_FN.to_string());
    cfg.rbac.expose_endpoints =
        Some(serde_json::from_value(json!(["match(\"/\")", "match(\"/otel\")"])).unwrap());
    let iii = Arc::new(iii_sdk::register_worker(
        control,
        iii_sdk::InitOptions::default(),
    ));
    let state = ProxyState::new(Arc::new(RwLock::new(Arc::new(cfg))), iii);
    let server = ServerHandle::bind_and_serve(state, host, 0).await.ok()?;
    let port = server.bound_address().await.1;
    Some((server, SocketAddr::new(host.parse().unwrap(), port)))
}

/// Open a WebSocket to `proxy` + `path` from a socket bound first, so the
/// test knows the client's port, and return its local address.
async fn upgrade_from(proxy: SocketAddr, path: &str) -> SocketAddr {
    let socket = if proxy.is_ipv4() {
        TcpSocket::new_v4().unwrap()
    } else {
        TcpSocket::new_v6().unwrap()
    };
    let loopback: SocketAddr = if proxy.is_ipv4() {
        "127.0.0.1:0".parse().unwrap()
    } else {
        "[::1]:0".parse().unwrap()
    };
    socket.bind(loopback).unwrap();
    let stream = socket.connect(proxy).await.unwrap();
    let local = stream.local_addr().unwrap();
    let url = format!("ws://{proxy}{path}");
    // `/` answers 101, an error frame and a Close; `/otel` a 401. Either way
    // the auth function has been called.
    if let Ok((mut ws, _)) = tokio_tungstenite::client_async(url, stream).await {
        let _ = tokio::time::timeout(Duration::from_secs(5), ws.next()).await;
    }
    local
}

async fn next_input(rx: &mut mpsc::UnboundedReceiver<Value>) -> Value {
    tokio::time::timeout(Duration::from_secs(10), rx.recv())
        .await
        .expect("the auth function was called")
        .expect("an auth input")
}

#[tokio::test]
async fn the_auth_function_gets_the_peer_with_its_port_on_both_endpoints() {
    let (control, mut inputs) = auth_recorder().await;
    let (server, addr) = proxy("127.0.0.1", &control).await.unwrap();
    for path in ["/", "/otel"] {
        let client = upgrade_from(addr, path).await;
        let input = next_input(&mut inputs).await;
        assert_eq!(input["endpoint"], path);
        assert_eq!(input["ip_address"], "127.0.0.1", "{input}");
        assert_eq!(input["peer_address"], client.to_string(), "{input}");
        assert_eq!(
            input["peer_address"],
            format!("127.0.0.1:{}", client.port())
        );
    }
    server.shutdown().await;
}

#[tokio::test]
async fn an_ipv6_peer_address_is_bracketed() {
    let (control, mut inputs) = auth_recorder().await;
    // Self-skips only where the host has no IPv6 loopback; once [::1] can be
    // bound, a proxy that fails to start there is a failure, not a skip.
    if std::net::TcpListener::bind("[::1]:0").is_err() {
        eprintln!("skipping: no IPv6 loopback on this host");
        return;
    }
    let (server, addr) = proxy("::1", &control)
        .await
        .expect("the proxy binds [::1] where the host can");
    let client = upgrade_from(addr, "/").await;
    let input = next_input(&mut inputs).await;
    assert_eq!(input["ip_address"], "::1", "{input}");
    assert_eq!(input["peer_address"], format!("[::1]:{}", client.port()));
    server.shutdown().await;
}
