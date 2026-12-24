//! `rbac.session_max_age_ms`: a worker (`/`) or telemetry (`/otel`) session
//! older than the bound is closed with 4001 `session expired`, and so is its
//! engine connection; a session under the bound, or with no bound, stays.
//!
//! The proxy admits the test's loopback client through `loopback_auth`, so no
//! auth function is called; the upstream is a stand-in engine that reports
//! when each of its connections ends.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use rbac_proxy::config::WorkerConfig;
use rbac_proxy::endpoints::EndpointFilter;
use rbac_proxy::proxy::{SESSION_EXPIRED_CLOSE_CODE, SESSION_EXPIRED_REASON};
use rbac_proxy::server::{ProxyState, ServerHandle};
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::{RwLock, mpsc};
use tokio_tungstenite::tungstenite::Message;

/// An engine that accepts every WebSocket, sends nothing, and reports on the
/// returned receiver when a connection ends.
async fn engine() -> (String, mpsc::UnboundedReceiver<Instant>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let (ended, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let ended = ended.clone();
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(tcp).await else {
                    return;
                };
                while let Some(Ok(message)) = ws.next().await {
                    if message.is_close() {
                        break;
                    }
                }
                let _ = ended.send(Instant::now());
            });
        }
    });
    (url, rx)
}

struct Proxy {
    server: ServerHandle,
    addr: SocketAddr,
    state: ProxyState,
    engine_ended: mpsc::UnboundedReceiver<Instant>,
}

async fn proxy(session_max_age_ms: Option<u64>) -> Proxy {
    let (engine_url, engine_ended) = engine().await;
    let mut rbac = json!({
        "loopback_auth": {},
        "expose_endpoints": ["match(\"/\")", "match(\"/otel\")"],
    });
    if let Some(ms) = session_max_age_ms {
        rbac["session_max_age_ms"] = json!(ms);
    }
    let cfg = WorkerConfig::from_json(&json!({ "engine_url": engine_url, "rbac": rbac })).unwrap();
    // The control connection is never used: loopback_auth calls no function.
    let iii = Arc::new(iii_sdk::register_worker(
        "ws://127.0.0.1:1",
        iii_sdk::InitOptions::default(),
    ));
    let state = ProxyState::new(Arc::new(RwLock::new(Arc::new(cfg))), iii);
    let server = ServerHandle::bind_and_serve(state.clone(), "127.0.0.1", 0)
        .await
        .unwrap();
    let addr = SocketAddr::from(([127, 0, 0, 1], server.bound_address().await.1));
    Proxy {
        server,
        addr,
        state,
        engine_ended,
    }
}

async fn eventually(mut check: impl FnMut() -> bool) -> bool {
    for _ in 0..150 {
        if check() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

#[tokio::test]
async fn a_session_is_closed_at_the_bound_with_its_own_code() {
    for path in ["/", "/otel"] {
        let mut p = proxy(Some(1000)).await;
        let started = Instant::now();
        let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{}{path}", p.addr))
            .await
            .unwrap();
        assert!(
            eventually(|| p.state.active.load(Ordering::Relaxed) == 1).await,
            "{path}: the session never reached the engine"
        );
        let frame = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .unwrap_or_else(|_| panic!("{path}: still open 5 s after a 1 s bound"));
        let closed_at = Instant::now();
        let Some(Ok(Message::Close(Some(close)))) = frame else {
            panic!("{path}: expected a close frame, got {frame:?}");
        };
        assert_eq!(u16::from(close.code), SESSION_EXPIRED_CLOSE_CODE, "{path}");
        assert_eq!(close.reason.as_str(), "session expired", "{path}");
        assert_eq!(SESSION_EXPIRED_CLOSE_CODE, 4001);
        assert_eq!(SESSION_EXPIRED_REASON, "session expired");
        // Not before the bound: the session was authenticated after `started`.
        assert!(
            closed_at - started >= Duration::from_millis(1000),
            "{path}: closed after {:?}",
            closed_at - started
        );
        // Nor long after it: the bound is a deadline, not a hint. Generous for a loaded runner.
        assert!(
            closed_at - started < Duration::from_millis(3000),
            "{path}: closed only after {:?}",
            closed_at - started
        );
        // Its engine connection is closed too, and the slot is released.
        let engine_end = tokio::time::timeout(Duration::from_secs(5), p.engine_ended.recv())
            .await
            .unwrap_or_else(|_| panic!("{path}: the engine connection outlived the session"))
            .unwrap();
        assert!(
            engine_end - started >= Duration::from_millis(1000),
            "{path}"
        );
        assert!(
            eventually(|| p.state.active.load(Ordering::Relaxed) == 0).await,
            "{path}: the session still counts as active"
        );
        p.server.shutdown().await;
    }
}

#[tokio::test]
async fn a_session_under_the_bound_or_without_one_stays_open() {
    // A bound far off, no key (the default) and `0` all leave it open.
    for bound in [Some(60_000), None, Some(0)] {
        for path in ["/", "/otel"] {
            let mut p = proxy(bound).await;
            let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{}{path}", p.addr))
                .await
                .unwrap();
            assert!(
                eventually(|| p.state.active.load(Ordering::Relaxed) == 1).await,
                "{bound:?} {path}: the session never reached the engine"
            );
            let quiet = tokio::time::timeout(Duration::from_millis(1500), ws.next()).await;
            assert!(quiet.is_err(), "{bound:?} {path}: got {quiet:?}");
            assert!(
                p.engine_ended.try_recv().is_err(),
                "{bound:?} {path}: the engine connection ended"
            );
            assert_eq!(p.state.active.load(Ordering::Relaxed), 1);
            ws.close(None).await.unwrap();
            p.server.shutdown().await;
        }
    }
}

#[tokio::test]
async fn a_reload_applies_the_bound_to_sessions_opened_after_it() {
    let mut p = proxy(None).await;
    let (mut before, _) = tokio_tungstenite::connect_async(format!("ws://{}/", p.addr))
        .await
        .unwrap();
    assert!(eventually(|| p.state.active.load(Ordering::Relaxed) == 1).await);
    let mut cfg = (**p.state.config.read().await).clone();
    cfg.rbac.session_max_age_ms = Some(1000);
    rbac_proxy::configuration::apply_config(&p.state.config, cfg).await;
    let (mut after, _) = tokio_tungstenite::connect_async(format!("ws://{}/", p.addr))
        .await
        .unwrap();
    let frame = tokio::time::timeout(Duration::from_secs(5), after.next())
        .await
        .expect("the session opened after the reload is bounded");
    let Some(Ok(Message::Close(Some(close)))) = frame else {
        panic!("expected a close frame, got {frame:?}");
    };
    assert_eq!(u16::from(close.code), SESSION_EXPIRED_CLOSE_CODE);
    tokio::time::timeout(Duration::from_secs(5), p.engine_ended.recv())
        .await
        .expect("the bounded session's engine connection ends")
        .expect("the engine end is reported");
    // The one opened before keeps the snapshot it was admitted under.
    let quiet = tokio::time::timeout(Duration::from_millis(500), before.next()).await;
    assert!(quiet.is_err(), "got {quiet:?}");
    before.close(None).await.unwrap();
    p.server.shutdown().await;
}

/// Connects to `path` and sends small frames without a pause until the socket
/// fails. On `/` the proxy drops them, on `/otel` it relays them.
async fn flood(p: &Proxy, path: &str) -> tokio::task::JoinHandle<()> {
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{}{path}", p.addr))
        .await
        .unwrap();
    tokio::spawn(
        async move { while ws.send(Message::Binary(vec![0u8; 16].into())).await.is_ok() {} },
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_that_never_stops_sending_is_closed_at_the_bound_too() {
    for path in ["/", "/otel"] {
        let mut p = proxy(Some(1000)).await;
        let started = Instant::now();
        let flooding = flood(&p, path).await;
        assert!(
            eventually(|| p.state.active.load(Ordering::Relaxed) == 1).await,
            "{path}: the session never reached the engine"
        );
        let ended = tokio::time::timeout(Duration::from_secs(5), p.engine_ended.recv())
            .await
            .unwrap_or_else(|_| panic!("{path}: the flood held the session open"))
            .unwrap();
        assert!(ended - started >= Duration::from_millis(1000), "{path}");
        assert!(
            eventually(|| p.state.active.load(Ordering::Relaxed) == 0).await,
            "{path}: the session still counts as active"
        );
        flooding.abort();
        p.server.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_flood_does_not_hold_off_a_withdrawn_endpoint_without_a_bound() {
    let mut p = proxy(None).await;
    let flooding = flood(&p, "/otel").await;
    assert!(eventually(|| p.state.active.load(Ordering::Relaxed) == 1).await);
    let mut cfg = (**p.state.config.read().await).clone();
    cfg.rbac.expose_endpoints = Some(vec![EndpointFilter::new("/").unwrap()]);
    rbac_proxy::configuration::apply_config(&p.state.config, cfg).await;
    tokio::time::timeout(Duration::from_secs(5), p.engine_ended.recv())
        .await
        .expect("the flood held the withdrawn endpoint open")
        .expect("the engine end is reported");
    assert!(eventually(|| p.state.active.load(Ordering::Relaxed) == 0).await);
    flooding.abort();
    p.server.shutdown().await;
}
