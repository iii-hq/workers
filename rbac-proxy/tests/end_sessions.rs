//! A key that is taken back: its sessions end at once and it doesn't get back
//! in, while another device's session goes on. A stand-in engine is the proxy's
//! control connection, whose auth function knows the valid keys, and the
//! upstream of every session.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use rbac_proxy::config::WorkerConfig;
use rbac_proxy::proxy::{SESSION_ENDED_CLOSE_CODE, SESSION_ENDED_REASON};
use rbac_proxy::server::{ProxyState, ServerHandle};
use rbac_proxy::sessions::key_digest;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{RwLock, watch};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Message, http};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const AUTH_FN: &str = "test::auth";
const HOOK_FN: &str = "test::hook";
const DECLARE_FN: &str = "engine::workers::register";
type Client = WebSocketStream<MaybeTlsStream<TcpStream>>;
type Keys = Arc<Mutex<HashSet<String>>>;

/// What a test tells the stand-in engine, and what it heard.
#[derive(Clone)]
struct Told {
    /// Calls of this function are answered once `go` is true.
    waits_with: &'static str,
    go: watch::Sender<bool>,
    /// The functions that sessions registered.
    registered: Arc<Mutex<Vec<String>>>,
}

impl Told {
    fn wait_with(function_id: &'static str) -> Self {
        Self {
            waits_with: function_id,
            go: watch::Sender::new(false),
            registered: Arc::default(),
        }
    }
}

async fn engine(keys: Keys) -> String {
    engine_told(keys, Told::wait_with("")).await
}

/// Answers the auth function by `keys`, a declaration and a hook with yes, and a
/// ping, so a client can tell that it is still connected through the proxy.
async fn engine_told(keys: Keys, told: Told) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (keys, told) = (keys.clone(), told.clone());
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(tcp).await else {
                    return;
                };
                while let Some(Ok(message)) = ws.next().await {
                    let Message::Text(text) = message else {
                        continue;
                    };
                    let frame: Value = serde_json::from_str(&text).unwrap_or_default();
                    let is_told_to_wait = frame["function_id"] == told.waits_with;
                    let answer = match frame["type"].as_str() {
                        Some("invokefunction") if frame["function_id"] == AUTH_FN => {
                            let header = frame["data"]["headers"]["authorization"].as_str();
                            let valid = header.is_some_and(|h| keys.lock().unwrap().contains(h));
                            let scoped = header.is_some_and(|h| h.contains("scoped"));
                            let namespaces = if scoped {
                                json!({ "laptop": [] })
                            } else {
                                json!({})
                            };
                            let grant = json!({ "namespaces": namespaces, "allowed_functions": [],
                                "forbidden_functions": [], "allow_function_registration": true,
                                "context": {} });
                            json!({ "type": "invocationresult",
                                "invocation_id": frame["invocation_id"],
                                "function_id": AUTH_FN,
                                "result": if valid { grant } else { Value::Null } })
                        }
                        Some("invokefunction") if frame["function_id"] == DECLARE_FN => {
                            json!({ "type": "invocationresult",
                                "invocation_id": frame["invocation_id"],
                                "function_id": DECLARE_FN,
                                "result": { "success": true } })
                        }
                        Some("invokefunction") if frame["function_id"] == HOOK_FN => {
                            json!({ "type": "invocationresult",
                                "invocation_id": frame["invocation_id"],
                                "function_id": HOOK_FN, "result": {} })
                        }
                        Some("registerfunction") => {
                            let id = frame["id"].as_str().unwrap_or_default().to_string();
                            told.registered.lock().unwrap().push(id);
                            continue;
                        }
                        Some("ping") => json!({ "type": "pong" }),
                        _ => continue,
                    };
                    if is_told_to_wait {
                        let _ = told.go.subscribe().wait_for(|go| *go).await;
                    }
                    if ws.send(Message::text(answer.to_string())).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    url
}

async fn proxy(engine: &str) -> (ServerHandle, SocketAddr, ProxyState) {
    let mut cfg = WorkerConfig {
        engine_url: engine.to_string(),
        ..WorkerConfig::default()
    };
    cfg.rbac.auth_function_id = Some(AUTH_FN.to_string());
    cfg.rbac.expose_endpoints =
        Some(serde_json::from_value(json!(["match(\"/\")", "match(\"/otel\")"])).unwrap());
    let iii = Arc::new(iii_sdk::register_worker(
        engine,
        iii_sdk::InitOptions::default(),
    ));
    let state = ProxyState::new(Arc::new(RwLock::new(Arc::new(cfg))), iii);
    let server = ServerHandle::bind_and_serve(state.clone(), "127.0.0.1", 0)
        .await
        .unwrap();
    let addr = SocketAddr::from(([127, 0, 0, 1], server.bound_address().await.1));
    (server, addr, state)
}

async fn sign_in(proxy: SocketAddr, path: &str, bearer: &str) -> Option<Client> {
    let mut request = format!("ws://{proxy}{path}").into_client_request().unwrap();
    let value = bearer.parse().unwrap();
    request
        .headers_mut()
        .insert(http::header::AUTHORIZATION, value);
    let (ws, _) = tokio_tungstenite::connect_async(request).await.ok()?;
    Some(ws)
}

fn digest(bearer: &str) -> String {
    key_digest(bearer).unwrap()
}

/// How the proxy closed this session, and when.
async fn closed(ws: &mut Client) -> (u16, String, Instant) {
    let wait = async {
        while let Some(Ok(message)) = ws.next().await {
            if let Message::Close(frame) = message {
                let (code, reason) = frame
                    .map(|f| (u16::from(f.code), f.reason.as_str().to_string()))
                    .unwrap_or_default();
                return (code, reason, Instant::now());
            }
        }
        (0, "without a close frame".into(), Instant::now())
    };
    tokio::time::timeout(Duration::from_secs(5), wait)
        .await
        .expect("the session is still open")
}

/// Whether nothing closes this session for a while.
async fn stays_open(ws: &mut Client) -> bool {
    let end = async {
        while let Some(Ok(message)) = ws.next().await {
            if message.is_close() {
                return;
            }
        }
    };
    tokio::time::timeout(Duration::from_millis(1200), end)
        .await
        .is_err()
}

#[tokio::test]
async fn a_key_taken_back_is_out_within_a_second_and_the_other_device_stays() {
    let keys: Keys = Arc::new(Mutex::new(HashSet::from([
        "Bearer lost".to_string(),
        "Bearer kept".to_string(),
    ])));
    let (server, addr, state) = proxy(&engine(keys.clone()).await).await;
    let mut lost = sign_in(addr, "/", "Bearer lost").await.unwrap();
    let mut again = sign_in(addr, "/", "Bearer lost").await.unwrap();
    let mut kept = sign_in(addr, "/", "Bearer kept").await.unwrap();
    let mut telemetry = sign_in(addr, "/otel", "Bearer lost").await.unwrap();
    let all_in = async {
        while state.active.load(std::sync::atomic::Ordering::Relaxed) < 4 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), all_in)
        .await
        .expect("four sessions are open");

    // First the key stops being valid, then its sessions end.
    keys.lock().unwrap().remove("Bearer lost");
    let started = Instant::now();
    let ends = tokio::spawn({
        let sessions = state.sessions.clone();
        async move { sessions.end(&digest("Bearer lost")).await }
    });
    for ws in [&mut lost, &mut again] {
        let (code, reason, at) = closed(ws).await;
        assert_eq!(code, SESSION_ENDED_CLOSE_CODE);
        assert_eq!(reason, SESSION_ENDED_REASON);
        assert!(at - started < Duration::from_secs(1), "{:?}", at - started);
    }
    closed(&mut telemetry).await;
    assert_eq!(ends.await.unwrap(), (3, 0));
    assert!(
        stays_open(&mut kept).await,
        "the other device was closed too"
    );

    // It can't come back: `/` closes after an error frame, `/otel` refuses.
    let mut back = sign_in(addr, "/", "Bearer lost").await.unwrap();
    let (code, _, _) = closed(&mut back).await;
    assert_ne!(code, SESSION_ENDED_CLOSE_CODE);
    assert!(sign_in(addr, "/otel", "Bearer lost").await.is_none());
    server.shutdown().await;
}

/// Why an upgrade with these `Authorization` headers was refused, or `None` when
/// it was let in. Written by hand: a WebSocket client sends no value that isn't
/// text.
async fn refusal(proxy: SocketAddr, path: &str, values: &[&[u8]]) -> Option<String> {
    let mut request = format!(
        "GET {path} HTTP/1.1\r\nHost: {proxy}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n"
    )
    .into_bytes();
    for value in values {
        request.extend([&b"Authorization: "[..], *value, b"\r\n"].concat());
    }
    request.extend(b"\r\n");
    let mut tcp = TcpStream::connect(proxy).await.unwrap();
    tcp.write_all(&request).await.unwrap();
    let mut answer = Vec::new();
    let to_its_end = async { while tcp.read_buf(&mut answer).await.is_ok_and(|n| n > 0) {} };
    let closed = tokio::time::timeout(Duration::from_millis(1200), to_its_end)
        .await
        .is_ok();
    let answer = String::from_utf8_lossy(&answer).into_owned();
    let let_in = answer.starts_with("HTTP/1.1 101") && !closed;
    (!let_in).then_some(answer)
}

#[tokio::test]
async fn an_upgrade_has_one_authorization_as_text_with_a_bearer() {
    // All of them are valid for the auth function, so it is the proxy that refuses.
    let keys: Keys = Arc::new(Mutex::new(HashSet::from([
        "Bearer kept".to_string(),
        "Bearer kept, Bearer kept".to_string(),
        "Bearer\tkept".to_string(),
        "Basic kept".to_string(),
    ])));
    let (server, addr, state) = proxy(&engine(keys).await).await;
    let twice_or_not_text: [&[&[u8]]; 4] = [
        &[b"Bearer kept", b"\xff"],
        &[b"\xff", b"Bearer kept"],
        &[b"Bearer kept", b"Bearer kept"],
        &[b"Bearer kept\xff"],
    ];
    let without_a_bearer: [&[&[u8]]; 2] = [&[b"Bearer\tkept"], &[b"Basic kept"]];
    for sessions_are_ended in [false, true] {
        let mut cfg = WorkerConfig::clone(&*state.config.read().await.clone());
        cfg.rbac.sessions_ended_by = sessions_are_ended.then(|| "my-keys".to_string());
        *state.config.write().await = Arc::new(cfg);
        let mut upgrades = Vec::new();
        for path in ["/", "/otel"] {
            let good: &[&[u8]] = &[b"Bearer kept"];
            upgrades.push((path, good, false));
            upgrades.extend(twice_or_not_text.map(|values| (path, values, true)));
            // Only where a session may be ended does it have to be known.
            upgrades.extend(without_a_bearer.map(|values| (path, values, sessions_are_ended)));
        }
        let asked = upgrades
            .iter()
            .map(|(path, values, _)| refusal(addr, path, values));
        let answers = futures_util::future::join_all(asked).await;
        for ((path, values, refused), answer) in upgrades.iter().zip(answers) {
            assert_eq!(answer.is_some(), *refused, "{path} {values:?}: {answer:?}");
            // By the sign-in, not by a server that couldn't read the request.
            let by = if *path == "/" { "AUTH_ERROR" } else { " 401 " };
            assert!(
                answer.is_none_or(|said| said.contains(by)),
                "{path} {values:?}"
            );
        }
    }
    let said = refusal(addr, "/", twice_or_not_text[0]).await.unwrap();
    assert!(said.contains("more than one"), "{said}");
    server.shutdown().await;
}

#[tokio::test]
async fn an_open_channel_that_says_whose_it_is_ends_with_its_key() {
    let keys: Keys = Arc::default();
    let (server, addr, state) = proxy(&engine(keys).await).await;
    let mut cfg = WorkerConfig::clone(&*state.config.read().await.clone());
    cfg.rbac.expose_endpoints =
        Some(serde_json::from_value(json!(["match(\"/ws/channels/*\")"])).unwrap());
    *state.config.write().await = Arc::new(cfg);
    let path = "/ws/channels/one";
    let mut mine = sign_in(addr, path, "Bearer lost").await.unwrap();
    let mut other = sign_in(addr, path, "Bearer kept").await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(state.sessions.end(&digest("Bearer lost")).await, (1, 0));
    closed(&mut mine).await;
    assert!(stays_open(&mut other).await);
    let unclear: [&[u8]; 2] = [b"Bearer kept", b"\xff"];
    let said = refusal(addr, path, &unclear).await.unwrap();
    assert!(said.contains(" 401 "), "{said}");
    server.shutdown().await;
}

/// A worker that declares `laptop` and registers `id`.
async fn register(ws: &mut Client, id: &str) {
    for frame in [
        json!({ "type": "invokefunction", "function_id": DECLARE_FN,
            "data": { "name": "w", "namespace": "laptop", "features": ["observe.v1"] },
            "action": { "type": "void" } }),
        json!({ "type": "registerfunction", "id": id }),
    ] {
        ws.send(Message::text(frame.to_string())).await.unwrap();
    }
}

/// Whether the engine hears of `id` within two seconds.
async fn arrives(told: &Told, id: &str) -> bool {
    let heard = async {
        while !told.registered.lock().unwrap().iter().any(|it| it == id) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(2), heard)
        .await
        .is_ok()
}

/// What the proxy holds for a session until the engine or a hook has answered
/// goes with the session.
#[tokio::test]
async fn what_a_session_waits_to_register_ends_with_its_key() {
    for (waits_with, ended, stays) in [
        (DECLARE_FN, "Bearer scoped-ended", "Bearer scoped-stays"),
        (HOOK_FN, "Bearer ended", "Bearer stays"),
    ] {
        let keys: Keys = Arc::new(Mutex::new(HashSet::from([ended.into(), stays.into()])));
        let told = Told::wait_with(waits_with);
        let (server, addr, state) = proxy(&engine_told(keys, told.clone()).await).await;
        if waits_with == HOOK_FN {
            let mut cfg = WorkerConfig::clone(&*state.config.read().await.clone());
            cfg.rbac.on_function_registration_function_id = Some(HOOK_FN.to_string());
            *state.config.write().await = Arc::new(cfg);
        }
        let mut gone = sign_in(addr, "/", ended).await.unwrap();
        let mut here = sign_in(addr, "/", stays).await.unwrap();
        register(&mut gone, "gone::run").await;
        register(&mut here, "here::run").await;
        // Both are held, for longer than anything here takes to arrive.
        assert!(!arrives(&told, "here::run").await, "{waits_with}");
        assert_eq!(state.sessions.end(&digest(ended)).await, (1, 0));
        told.go.send_replace(true);
        assert!(arrives(&told, "here::run").await, "{waits_with}");
        assert!(!arrives(&told, "gone::run").await, "{waits_with}");
        server.shutdown().await;
    }
}
