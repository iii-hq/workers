//! A browser that opens `/` gets the page of `page_function_id`; a client
//! that asks for a WebSocket, another method or another path does not.
//!
//! A stand-in engine takes the proxy's control connection and answers the page
//! function, so no upstream engine is needed.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use rbac_proxy::config::WorkerConfig;
use rbac_proxy::server::{ProxyState, ServerHandle};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::RwLock;
use tokio_tungstenite::tungstenite::Message;

const PAGE_FN: &str = "test::page";

/// An engine whose page function answers `result`; counts its calls and holds
/// each to an empty input.
async fn engine(result: Value) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (result, calls) = (result.clone(), counted.clone());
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
                    if frame["type"] != "invokefunction" || frame["function_id"] != PAGE_FN {
                        continue;
                    }
                    assert_eq!(frame["data"], json!({}), "nothing about the visitor");
                    calls.fetch_add(1, Ordering::SeqCst);
                    let answer = json!({ "type": "invocationresult",
                        "invocation_id": frame["invocation_id"],
                        "function_id": PAGE_FN, "result": result });
                    if ws.send(Message::text(answer.to_string())).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    (url, calls)
}

async fn proxy(control: &str, page: Option<&str>) -> (ServerHandle, u16) {
    let mut cfg = WorkerConfig {
        engine_url: "ws://127.0.0.1:1".to_string(),
        page_function_id: page.map(str::to_string),
        ..WorkerConfig::default()
    };
    cfg.rbac.auth_function_id = Some("test::auth".to_string());
    cfg.rbac.expose_endpoints =
        Some(serde_json::from_value(json!(["match(\"/\")", "match(\"/otel\")"])).unwrap());
    let iii = Arc::new(iii_sdk::register_worker(
        control,
        iii_sdk::InitOptions::default(),
    ));
    let state = ProxyState::new(Arc::new(RwLock::new(Arc::new(cfg))), iii);
    let server = ServerHandle::bind_and_serve(state, "127.0.0.1", 0)
        .await
        .unwrap();
    let port = server.bound_address().await.1;
    (server, port)
}

/// A plain HTTP request: the whole answer, in lower case.
async fn ask(port: u16, method: &str, path: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let request =
        format!("{method} {path} HTTP/1.1\r\nHost: proxy.test\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    tokio::time::timeout(Duration::from_secs(15), stream.read_to_string(&mut answer))
        .await
        .expect("an answer in time")
        .unwrap();
    answer.to_lowercase()
}

#[tokio::test]
async fn a_browser_gets_the_page_with_its_status_and_headers() {
    let (control, calls) = engine(json!({
        "status_code": 404,
        "headers": { "content-type": "text/html", "x-robots-tag": "noindex" },
        "body": "<h1>hello</h1>",
    }))
    .await;
    let (server, port) = proxy(&control, Some(PAGE_FN)).await;

    let answer = ask(port, "GET", "/").await;
    assert!(answer.starts_with("http/1.1 404"), "{answer}");
    assert!(answer.contains("content-type: text/html\r\n"), "{answer}");
    assert!(answer.contains("x-robots-tag: noindex\r\n"), "{answer}");
    assert!(answer.ends_with("<h1>hello</h1>"), "{answer}");
    let answer = ask(port, "HEAD", "/").await;
    assert!(answer.starts_with("http/1.1 404"), "{answer}");
    assert!(answer.ends_with("\r\n\r\n"), "a body for HEAD: {answer}");
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // Anything else is as it was without a page.
    for (method, path, status) in [
        ("POST", "/", 426),
        ("GET", "/otel", 426),
        ("GET", "/other", 404),
    ] {
        let answer = ask(port, method, path).await;
        assert!(
            answer.starts_with(&format!("http/1.1 {status}")) && !answer.contains("hello"),
            "{method} {path}: {answer}"
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    server.shutdown().await;
}

#[tokio::test]
async fn an_answer_that_is_no_page_stays_in_the_log() {
    let (control, _) = engine(json!({ "secret": "of the function" })).await;
    let (server, port) = proxy(&control, Some(PAGE_FN)).await;
    let answer = ask(port, "GET", "/").await;
    assert!(answer.starts_with("http/1.1 502"), "{answer}");
    assert!(!answer.contains("secret"), "{answer}");
    server.shutdown().await;
}

#[tokio::test]
async fn without_the_setting_there_is_no_page() {
    let (control, calls) = engine(json!({ "body": "hello" })).await;
    let (server, port) = proxy(&control, None).await;
    let answer = ask(port, "GET", "/").await;
    assert!(answer.starts_with("http/1.1 426"), "{answer}");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    server.shutdown().await;
}
