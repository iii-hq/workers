//! What the original suite leaves to tests of its own sources: talk, pictures and vectors, on an engine, against a
//! service on this machine.

#[path = "../../../../../llm-router/tests/support/engine_fixture.rs"]
mod engine_fixture;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use engine_fixture::*;
use futures::{SinkExt, StreamExt};
use iii_sdk::protocol::ChannelItem;
use iii_sdk::{CallRequest, IIIClient, register_worker};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

async fn call(iii: &IIIClient, id: &str, payload: Value) -> Result<Value, String> {
    let request = CallRequest {
        function_id: id.into(),
        payload,
        action: None,
        timeout_ms: Some(25_000),
    };
    iii.call(request).await.map_err(|e| e.to_string())
}

async fn ready(iii: &IIIClient, id: &str, is: impl Fn(&Value) -> bool) {
    for _ in 0..200 {
        if call(iii, id, json!({})).await.is_ok_and(|v| is(&v)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{id} did not come");
}

/// How the service behaves once the session began.
#[derive(Clone, Copy, PartialEq)]
enum Mood {
    Agreeable,
    HangsUp,
    Refuses,
}

#[derive(Default)]
struct Got {
    key: String,
    said: Vec<Value>,
}

async fn talker(mood: Mood) -> (String, Arc<Mutex<Got>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/responses", listener.local_addr().unwrap());
    let got = Arc::new(Mutex::new(Got::default()));
    let g = got.clone();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            // The list of models, which the provider asks for when it gets its key.
            let mut first = [0; 14];
            while tcp.peek(&mut first).await.is_ok_and(|n| n < 14) {}
            if &first == b"GET /v1/models" {
                let _ = tcp
                    .write_all(b"HTTP/1.1 500 X\r\ncontent-length: 0\r\n\r\n")
                    .await;
                continue;
            }
            if mood == Mood::Refuses {
                let mut b = [0; 4096];
                let _ = tcp.read(&mut b).await;
                let body = r#"{"error":{"message":"Incorrect API key","code":"invalid_api_key"}}"#;
                let head = "HTTP/1.1 401 Unauthorized\r\ncontent-type: application/json";
                let all = format!("{head}\r\ncontent-length: {}\r\n\r\n{body}", body.len());
                let _ = tcp.write_all(all.as_bytes()).await;
                continue;
            }
            #[allow(clippy::result_large_err)]
            let shake = |r: &tokio_tungstenite::tungstenite::handshake::server::Request, a| {
                assert_eq!(r.uri().path(), "/v1/live/sessions");
                g.lock().unwrap().key = r.headers()["authorization"].to_str().unwrap().into();
                Ok(a)
            };
            let mut ws = tokio_tungstenite::accept_hdr_async(tcp, shake)
                .await
                .unwrap();
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                let event: Value = serde_json::from_str(&text).unwrap();
                g.lock().unwrap().said.push(event.clone());
                let end = |reason: &str| json!({ "type": "session.closed", "reason": reason, "usage": { "seconds": 12.5 } });
                let says = match event["type"].as_str().unwrap() {
                    "session.start" => {
                        let mut all = vec![
                            json!({ "type": "session.started", "session": { "expires_at": 7 } }),
                        ];
                        if mood == Mood::HangsUp {
                            all.push(end("expired"))
                        }
                        all
                    }
                    "session.input_audio.append" => vec![
                        json!({ "type": "session.output_audio.delta", "delta": "AQID" }),
                        json!({ "type": "session.input_transcript.delta", "delta": "hello", "start_ms": 1, "end_ms": 2 }),
                        json!({ "type": "session.delegation.created", "delegation": { "id": "d1" } }),
                    ],
                    "session.commentary.append" => vec![
                        json!({ "type": "session.commentary.appended", "client_event_id": event["event_id"] }),
                    ],
                    "session.close" => vec![end("close_requested")],
                    _ => vec![],
                };
                for s in says {
                    let _ = ws.send(Message::text(s.to_string())).await;
                }
            }
        }
    });
    (url, got)
}

async fn boot(api_url: Option<&str>) -> (Engine, IIIClient) {
    let engine = spawn_engine().await.expect("an engine");
    let iii = register_worker(&engine.url, test_init_options());
    llm_router::register::register_router(iii.clone())
        .await
        .expect("router boots");
    provider_shim::register::start_all(&iii, "provider-openai");
    ready(&iii, "router::provider::list", |l| {
        l.to_string().contains("\"openai\"")
    })
    .await;
    if let Some(url) = api_url {
        let entry = json!({ "openai": { "api_key": "sk-test", "api_url": url } });
        call(
            &iii,
            "configuration::set",
            json!({ "id": "llm-router", "value": { "providers": entry } }),
        )
        .await
        .unwrap();
    }
    (engine, iii)
}

type Output = Arc<Mutex<Vec<Option<ChannelItem>>>>;

/// A talk whose caller says `says` and then ends its stream, or holds it open.
async fn talk(
    iii: &IIIClient,
    says: Vec<ChannelItem>,
    hold: bool,
) -> (Result<Value, String>, Output) {
    let (to, from) = (iii.pipe().await.unwrap(), iii.pipe().await.unwrap());
    let request = json!({ "input": to.input, "output": from.output, "instructions": "Be kind." });
    let output = Output::default();
    let out = output.clone();
    tokio::spawn(async move {
        let mut items = from.input.frames();
        while let Some(Ok(item)) = items.next().await {
            out.lock().unwrap().push(Some(item));
        }
        out.lock().unwrap().push(None);
    });
    let writer = to.output;
    tokio::spawn(async move {
        for s in says {
            match s {
                ChannelItem::Text(t) => writer.send_text(&t).await.unwrap(),
                ChannelItem::Binary(b) => writer.write(&b).await.unwrap(),
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if hold {
            tokio::time::sleep(Duration::from_secs(30)).await
        }
        let _ = writer.close().await;
    });
    let end = call(iii, "provider::openai::talk", request).await;
    for _ in 0..100 {
        if matches!(output.lock().unwrap().last(), Some(None)) {
            return (end, output);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("who reads the output is left waiting: {end:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_talk_goes_both_ways_with_the_routers_key() {
    let (url, got) = talker(Mood::Agreeable).await;
    let (_engine, iii) = boot(Some(&url)).await;
    let answer =
        json!({ "type": "tell", "id": "a1", "how": "answer", "for": "d1", "text": "Noon." });
    let says = vec![
        ChannelItem::Binary(vec![7; 320]),
        ChannelItem::Text(answer.to_string()),
    ];
    let (end, output) = talk(&iii, says, false).await;
    let end = end.unwrap();
    assert_eq!(
        (&end["seconds"], &end["confirmed"], &end["reason"]),
        (&json!(12.5), &json!(true), &json!("close_requested")),
        "{end}"
    );
    let output = output.lock().unwrap();
    let texts: Vec<Value> = output
        .iter()
        .flatten()
        .filter_map(|i| {
            if let ChannelItem::Text(t) = i {
                serde_json::from_str(t).ok()
            } else {
                None
            }
        })
        .collect();
    let kinds: Vec<&str> = texts.iter().map(|t| t["type"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["started", "heard", "asks", "told"], "{texts:?}");
    assert_eq!(texts[3]["id"], "a1");
    assert!(
        output
            .iter()
            .flatten()
            .any(|i| matches!(i, ChannelItem::Binary(b) if b[..] == [1, 2, 3])),
        "no voice"
    );
    let got = got.lock().unwrap();
    assert_eq!(got.key, "Bearer sk-test");
    let kinds: Vec<&str> = got
        .said
        .iter()
        .map(|t| t["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "session.start",
            "session.input_audio.append",
            "session.commentary.append",
            "session.close"
        ]
    );
    assert!(got.said[0].to_string().contains("Be kind."));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_talk_that_they_end_does_not_wait_for_the_caller() {
    let (url, _) = talker(Mood::HangsUp).await;
    let (_engine, iii) = boot(Some(&url)).await;
    let from = std::time::Instant::now();
    let (end, _) = talk(&iii, vec![], true).await;
    assert_eq!(end.unwrap()["reason"], "expired");
    assert!(
        from.elapsed() < Duration::from_secs(5),
        "{:?}",
        from.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_talk_without_a_good_key_says_so() {
    let (url, _) = talker(Mood::Refuses).await;
    let (_engine, iii) = boot(None).await;
    let (end, _) = talk(&iii, vec![], true).await;
    assert!(
        end.as_ref()
            .unwrap_err()
            .contains("provider/not_configured"),
        "{end:?}"
    );
    let entry = json!({ "openai": { "api_key": "sk-test", "api_url": url } });
    call(
        &iii,
        "configuration::set",
        json!({ "id": "llm-router", "value": { "providers": entry } }),
    )
    .await
    .unwrap();
    let (end, _) = talk(&iii, vec![], true).await;
    assert!(
        end.as_ref()
            .unwrap_err()
            .contains("provider/auth_expired: Incorrect API key"),
        "{end:?}"
    );
}

/// Answers each request by its path.
async fn service(answer: fn(&str) -> String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/responses", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            let mut b = vec![0; 65536];
            let n = tcp.read(&mut b).await.unwrap_or(0);
            let body = answer(
                String::from_utf8_lossy(&b[..n])
                    .lines()
                    .next()
                    .unwrap_or(""),
            );
            let head = "HTTP/1.1 200 OK\r\ncontent-type: application/json";
            let _ = tcp
                .write_all(
                    format!("{head}\r\ncontent-length: {}\r\n\r\n{body}", body.len()).as_bytes(),
                )
                .await;
        }
    });
    url
}

#[tokio::test(flavor = "multi_thread")]
async fn texts_as_vectors_and_words_as_a_picture() {
    let url = service(|line| {
        if line.starts_with("POST /v1/embeddings ") {
            json!({ "model": "m", "data": [{ "index": 1, "embedding": [3.5] }, { "index": 0, "embedding": [1.5] }] }).to_string()
        } else if !line.starts_with("POST /v1/images/generations ") {
            "{}".into()
        } else {
            json!({ "data": [{ "b64_json": include_str!("picture.b64") }] }).to_string()
        }
    })
    .await;
    let (engine, iii) = boot(Some(&url)).await;
    let v = call(
        &iii,
        "provider::openai::embed",
        json!({ "input": ["a", "b"] }),
    )
    .await
    .unwrap();
    assert_eq!(v, json!({ "model": "m", "embeddings": [[1.5], [3.5]] }));
    let draw = |inline: &str| json!({ "model": "gpt-image-2.5-flare", "prompt": "squares", "inline": inline });
    let alone = call(&iii, "provider::openai::image::generate", draw("preview"))
        .await
        .unwrap();
    assert!(
        alone.to_string().contains("inline preview unavailable"),
        "{alone}"
    );
    let Ok(program) = std::env::var("III_IMAGE_RESIZE_BIN") else {
        return;
    };
    let mut resize = std::process::Command::new(program)
        .args(["--url", &engine.url])
        .spawn()
        .unwrap();
    let mut p = Value::Null;
    for _ in 0..50 {
        p = call(&iii, "provider::openai::image::generate", draw("preview"))
            .await
            .unwrap();
        if p["details"]["preview"].is_object() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let _ = resize.kill();
    let _ = resize.wait();
    assert_eq!(
        (&p["details"]["width"], &p["details"]["preview"]["width"]),
        (&json!(1024), &json!(512)),
        "{p}"
    );
    for d in [&alone, &p] {
        let _ = std::fs::remove_file(d["details"]["path"].as_str().unwrap());
    }
}
