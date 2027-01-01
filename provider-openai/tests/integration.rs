//! Engine-backed integration suite — real engine, real router, real provider,
//! stubbed upstream. Self-skips when no engine is available.
use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_sdk::{CallRequest, IIIClient, register_worker};
use llm_router::register::register_router;
use provider_openai::register::register_provider;
use serde_json::{Value, json};

// ── engine bootstrap ── shared with llm-router and every provider suite; see
// llm-router/tests/support/engine_fixture.rs for what it spawns (bare engine +
// standalone state worker) and the skip-vs-fail policy.
#[path = "../../llm-router/tests/support/engine_fixture.rs"]
mod engine_fixture;
use engine_fixture::*;

async fn call(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
) -> Result<Value, iii_sdk::errors::Error> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(10_000),
    })
    .await
}

/// Consumer-side channel: collect frames + a pump that drives dispatch.
async fn consumer_channel(
    iii: &IIIClient,
) -> (
    iii_sdk::protocol::StreamChannelRef,
    Arc<std::sync::Mutex<Vec<String>>>,
    tokio::task::JoinHandle<()>,
) {
    let pipe = iii.pipe().await.expect("channel");
    // The write end's ref goes to the router; its serialized form is the ref.
    let writer_ref: iii_sdk::protocol::StreamChannelRef =
        serde_json::from_value(serde_json::to_value(&pipe.output).expect("ref")).expect("ref");
    let frames = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let f2 = frames.clone();
    let input = pipe.input;
    let pump = tokio::spawn(async move {
        use futures::StreamExt;
        let mut items = input.frames();
        while let Some(Ok(item)) = items.next().await {
            if let iii_sdk::protocol::ChannelItem::Text(m) = item {
                f2.lock().unwrap().push(m);
            }
        }
    });
    (writer_ref, frames, pump)
}

// ── stub upstream ───────────────────────────────────────────────────────────

/// Routes by request line; loops over connections until dropped.
struct StubUpstream {
    url: String, // generation endpoint written into the router config slice
    handle: tokio::task::JoinHandle<()>,
}

impl Drop for StubUpstream {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

const STUB_SSE: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello\"}}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":2,\"prompt_tokens_details\":{\"cached_tokens\":4}}}\n\ndata: [DONE]\n\n";

const STUB_RESPONSES_SSE: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"Hello from Responses\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":12,\"output_tokens\":3}}}\n\n";

const STUB_401: &str = "HTTP/1.1 401 Unauthorized\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{\"error\":{\"message\":\"Incorrect API key provided.\",\"type\":\"invalid_request_error\",\"code\":\"invalid_api_key\"}}";

const STUB_INPUT_TOKENS: &str = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{\"object\":\"response.input_tokens\",\"input_tokens\":1545}";

const STUB_MODELS: &str = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{\"data\":[{\"id\":\"gpt-5.2\",\"object\":\"model\"},{\"id\":\"gpt-5.2-2025-12-11\",\"object\":\"model\"},{\"id\":\"gpt-5.4-2026-03-05\",\"object\":\"model\"},{\"id\":\"o3-mini\",\"object\":\"model\"},{\"id\":\"text-embedding-3-large\",\"object\":\"model\"}]}";

async fn stub_upstream(messages_response: &'static str) -> StubUpstream {
    stub_upstream_at(messages_response, "/v1/chat/completions").await
}

async fn stub_upstream_at(messages_response: &'static str, endpoint: &str) -> StubUpstream {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 65536];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]);
                let response = if head.starts_with("GET /v1/models") {
                    STUB_MODELS
                } else if head.starts_with("POST /v1/responses/input_tokens ") {
                    STUB_INPUT_TOKENS
                } else {
                    messages_response
                };
                let _ = sock.write_all(response.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    StubUpstream {
        url: format!("http://{addr}{endpoint}"),
        handle,
    }
}

/// A gateway that lists `models` by id only, as OpenAI does, and keeps every
/// generation body it receives.
async fn recording_upstream(
    endpoint: &str,
    reply: &'static str,
    models: &'static [&'static str],
) -> (StubUpstream, Arc<std::sync::Mutex<Vec<Value>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let bodies = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = bodies.clone();
    let handle = tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut chunk = [0u8; 8192];
                // The whole request: headers, then `content-length` bytes.
                let (head, body) = loop {
                    let n = sock.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    raw.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&raw);
                    let Some((head, body)) = text.split_once("\r\n\r\n") else {
                        continue;
                    };
                    let want = head
                        .lines()
                        .filter_map(|line| line.split_once(':'))
                        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                        .and_then(|(_, len)| len.trim().parse().ok())
                        .unwrap_or(0);
                    if body.len() >= want {
                        break (head.to_string(), body.to_string());
                    }
                };
                let response = if head.starts_with("GET /v1/models") {
                    let rows: Vec<Value> = models.iter().map(|id| json!({ "id": id })).collect();
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{}",
                        json!({ "data": rows })
                    )
                } else {
                    seen.lock()
                        .unwrap()
                        .push(serde_json::from_str(&body).expect("a JSON body"));
                    reply.to_string()
                };
                let _ = sock.write_all(response.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    let url = format!("http://{addr}{endpoint}");
    (StubUpstream { url, handle }, bodies)
}

// ── boot + config ───────────────────────────────────────────────────────────

/// Boot router + provider on one engine; wait until the provider is listed.
async fn boot_stack(engine_url: &str) -> (IIIClient, IIIClient) {
    let router_iii = register_worker(engine_url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");
    let provider_iii = register_worker(engine_url, test_init_options());
    register_provider(provider_iii.clone())
        .await
        .expect("provider boots");

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let list = call(&router_iii, "router::provider::list", json!({}))
            .await
            .unwrap();
        let registered = list["providers"]
            .as_array()
            .is_some_and(|p| p.iter().any(|x| x["id"] == "openai"));
        if registered {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "provider never registered: {list}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    (router_iii, provider_iii)
}

/// Point the openai slice at the stub.
async fn configure_stub_key(router_iii: &IIIClient, stub_url: &str) {
    call(
        router_iii,
        "configuration::set",
        json!({ "id": "llm-router", "value": { "providers": {
            "openai": { "api_key": "sk-test", "api_url": stub_url }
        } } }),
    )
    .await
    .expect("config set");
}

/// Pull the live (stubbed) list into the catalog and wait until routing can
/// see it — the declaration carries no models, so tests that route by
/// catalog ownership must refresh first.
async fn refresh_and_wait(router_iii: &IIIClient, provider_iii: &IIIClient, expect_id: &str) {
    let res = call(provider_iii, "provider::openai::refresh_models", json!({}))
        .await
        .expect("refresh succeeds");
    assert_eq!(res["ok"], true, "refresh response: {res}");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let list = call(
            router_iii,
            "router::models::list",
            json!({ "provider": "openai" }),
        )
        .await
        .unwrap();
        let present = list["models"]
            .as_array()
            .is_some_and(|a| a.iter().any(|m| m["id"] == expect_id));
        if present {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "catalog never gained {expect_id}: {list}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

// ── scenarios ───────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn provider_registers_with_persisted_token_and_live_only_catalog() {
    let engine = engine_or_skip!();
    let (router_iii, provider_iii) = boot_stack(&engine.url).await;

    // No static slice: with no key configured the catalog stays empty
    // until live discovery can run (models come from GET /v1/models only).
    let list = call(
        &router_iii,
        "router::models::list",
        json!({ "provider": "openai" }),
    )
    .await
    .unwrap();
    let ids: Vec<&str> = list["models"]
        .as_array()
        .map(|a| a.iter().filter_map(|m| m["id"].as_str()).collect())
        .unwrap_or_default();
    assert!(
        ids.is_empty(),
        "catalog empty before discovery, got {ids:?}"
    );

    // the registration token was persisted to the provider's state scope
    let token = call(
        &provider_iii,
        "state::get",
        json!({ "scope": "provider-openai", "key": "registration_token" }),
    )
    .await
    .unwrap();
    assert!(
        token.as_str().is_some_and(|t| !t.is_empty()),
        "token persisted, got {token}"
    );

    router_iii.shutdown();
    provider_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_streams_end_to_end_with_cost_fill() {
    let engine = engine_or_skip!();
    let stub = stub_upstream(STUB_SSE).await;
    let (router_iii, provider_iii) = boot_stack(&engine.url).await;
    configure_stub_key(&router_iii, &stub.url).await;
    // catalog-ownership routing needs the live slice in place
    refresh_and_wait(&router_iii, &provider_iii, "gpt-5.2").await;

    let consumer = register_worker(&engine.url, test_init_options());
    let (writer_ref, frames, pump) = consumer_channel(&consumer).await;
    let res = consumer
        .call(CallRequest {
            function_id: "router::chat".into(),
            payload: json!({
                "writer_ref": writer_ref,
                "model": "gpt-5.2",
                "messages": [{ "role": "user", "content": [{ "type": "text", "text": "hi" }], "timestamp": 1 }],
            }),
            action: None,
            timeout_ms: Some(30_000),
        })
        .await
        .expect("chat succeeds");
    assert_eq!(res["ok"], true, "chat response: {res}");
    assert_eq!(res["provider"], "openai");
    assert_eq!(res["stop_reason"], "end");
    // the router filled cost_usd from the curated pricing (12 in + 2 out)
    assert!(
        res["usage"]["cost_usd"].as_f64().is_some_and(|c| c > 0.0),
        "cost filled: {res}"
    );

    let _ = tokio::time::timeout(Duration::from_secs(5), pump).await;
    let frames = frames.lock().unwrap();
    let first: Value = serde_json::from_str(frames.first().unwrap()).unwrap();
    assert_eq!(first["type"], "start");
    let last: Value = serde_json::from_str(frames.last().unwrap()).unwrap();
    assert_eq!(last["type"], "done");
    assert_eq!(last["message"]["content"][0]["text"], "Hello");
    assert_eq!(last["message"]["native_stop_reason"], "stop");
    assert_eq!(last["message"]["usage"]["cache_read"], 4);

    consumer.shutdown();
    router_iii.shutdown();
    provider_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn responses_streams_end_to_end() {
    let engine = engine_or_skip!();
    let stub = stub_upstream_at(STUB_RESPONSES_SSE, "/v1/responses").await;
    let (router_iii, provider_iii) = boot_stack(&engine.url).await;
    configure_stub_key(&router_iii, &stub.url).await;
    refresh_and_wait(&router_iii, &provider_iii, "gpt-5.2").await;

    let consumer = register_worker(&engine.url, test_init_options());
    let (writer_ref, frames, pump) = consumer_channel(&consumer).await;
    let response = consumer
        .call(CallRequest {
            function_id: "router::chat".into(),
            payload: json!({
                "writer_ref": writer_ref,
                "model": "gpt-5.2",
                "messages": [{
                    "role": "user",
                    "content": [{ "type": "text", "text": "hi" }],
                    "timestamp": 1
                }],
            }),
            action: None,
            timeout_ms: Some(30_000),
        })
        .await
        .expect("Responses chat succeeds");
    assert_eq!(response["ok"], true, "chat response: {response}");
    assert_eq!(response["provider"], "openai");
    assert_eq!(response["stop_reason"], "end");

    let _ = tokio::time::timeout(Duration::from_secs(5), pump).await;
    let frames = frames.lock().unwrap();
    let last: Value = serde_json::from_str(frames.last().unwrap()).unwrap();
    assert_eq!(last["type"], "done");
    assert_eq!(
        last["message"]["content"][0]["text"],
        "Hello from Responses"
    );
    assert_eq!(last["message"]["usage"]["input"], 12);

    consumer.shutdown();
    router_iii.shutdown();
    provider_iii.shutdown();
}

/// What the picker reads and what the upstream receives, on one API.
/// `effort_at` is where that API's body carries the effort.
async fn a_model_offers_its_efforts_and_the_chosen_one_is_sent(
    engine_url: &str,
    endpoint: &str,
    reply: &'static str,
    effort_at: &str,
) {
    let (stub, bodies) = recording_upstream(
        endpoint,
        reply,
        &["gpt-6.3-astra", "gpt-6.1-terra", "gpt-oss-20b"],
    )
    .await;
    let (router_iii, provider_iii) = boot_stack(engine_url).await;
    configure_stub_key(&router_iii, &stub.url).await;
    refresh_and_wait(&router_iii, &provider_iii, "gpt-6.3-astra").await;

    // What the picker reads: the model's own levels, from the router's file.
    let list = call(
        &router_iii,
        "router::models::list",
        json!({ "provider": "openai" }),
    )
    .await
    .unwrap();
    let row = |id: &str| {
        let rows = list["models"].as_array().unwrap();
        rows.iter().find(|m| m["id"] == id).unwrap().clone()
    };
    for (id, off) in [("gpt-6.3-astra", false), ("gpt-6.1-terra", true)] {
        let efforts: Vec<Value> = row(id)["reasoning_efforts"]
            .as_array()
            .expect("efforts listed")
            .iter()
            .map(|e| e["effort"].clone())
            .collect();
        // Off is a switch of its own, not a level called `none`.
        assert_eq!(efforts, ["low", "medium", "high", "xhigh", "max"], "{id}");
        assert_eq!(row(id)["supports_thinking_off"], off, "{id}");
    }
    // A local model with a similar name gets no invented levels.
    let local = row("gpt-oss-20b");
    assert!(local.get("reasoning_efforts").is_none(), "{local}");
    assert!(local.get("supports_thinking_off").is_none(), "{local}");

    let consumer = register_worker(engine_url, test_init_options());
    let max = json!({ "reasoning_effort": "max" });
    for (model, options, thinking_level, effort) in [
        ("gpt-6.3-astra", max.clone(), None, json!("max")),
        ("gpt-6.3-astra", json!({}), Some("high"), json!("high")),
        // Astra always thinks: off is its lowest effort, `none` would be a 400.
        ("gpt-6.3-astra", json!({}), Some("off"), json!("low")),
        ("gpt-6.1-terra", json!({}), Some("off"), json!("none")),
        // No level named, or none the model is known to take: nothing is sent.
        ("gpt-6.1-terra", json!({}), None, Value::Null),
        ("gpt-oss-20b", max, None, Value::Null),
    ] {
        let (writer_ref, _frames, pump) = consumer_channel(&consumer).await;
        let mut payload = json!({
            "writer_ref": writer_ref,
            "model": model,
            "messages": [{ "role": "user", "content": [{ "type": "text", "text": "hi" }], "timestamp": 1 }],
            "provider_options": { "openai": options },
        });
        if let Some(level) = thinking_level {
            payload["thinking_level"] = json!(level);
        }
        let res = consumer
            .call(CallRequest {
                function_id: "router::chat".into(),
                payload,
                action: None,
                timeout_ms: Some(30_000),
            })
            .await
            .expect("chat succeeds");
        assert_eq!(res["ok"], true, "chat response: {res}");
        let _ = tokio::time::timeout(Duration::from_secs(5), pump).await;
        let body = bodies.lock().unwrap().pop().expect("a request upstream");
        let sent = body.pointer(effort_at).cloned().unwrap_or_default();
        assert_eq!(sent, effort, "{model}: {body}");
    }

    // A misspelt level is refused with the ones to choose from, before the upstream.
    let (writer_ref, frames, pump) = consumer_channel(&consumer).await;
    let res = consumer
        .call(CallRequest {
            function_id: "router::chat".into(),
            payload: json!({
                "writer_ref": writer_ref,
                "model": "gpt-6.3-astra",
                "messages": [{ "role": "user", "content": [{ "type": "text", "text": "hi" }], "timestamp": 1 }],
                "provider_options": { "openai": { "reasoning_effort": "hihg" } },
            }),
            action: None,
            timeout_ms: Some(30_000),
        })
        .await
        .expect("the chat answers");
    assert_eq!(res["ok"], false, "chat response: {res}");
    let _ = tokio::time::timeout(Duration::from_secs(5), pump).await;
    let last = frames
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("an error frame");
    assert!(last.contains("low, medium, high, xhigh, max"), "{last}");
    assert!(bodies.lock().unwrap().is_empty(), "nothing went upstream");

    consumer.shutdown();
    router_iii.shutdown();
    provider_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chosen_effort_reaches_the_responses_api() {
    let engine = engine_or_skip!();
    a_model_offers_its_efforts_and_the_chosen_one_is_sent(
        &engine.url,
        "/v1/responses",
        STUB_RESPONSES_SSE,
        "/reasoning/effort",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chosen_effort_reaches_chat_completions() {
    let engine = engine_or_skip!();
    a_model_offers_its_efforts_and_the_chosen_one_is_sent(
        &engine.url,
        "/v1/chat/completions",
        STUB_SSE,
        "/reasoning_effort",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn count_tokens_meters_through_the_resolved_responses_endpoint() {
    let engine = engine_or_skip!();
    let stub = stub_upstream_at(STUB_RESPONSES_SSE, "/v1/responses").await;
    let (router_iii, provider_iii) = boot_stack(&engine.url).await;
    configure_stub_key(&router_iii, &stub.url).await;
    // Same sequencing as the stream tests: the refresh lands the new slice.
    refresh_and_wait(&router_iii, &provider_iii, "gpt-5.2").await;

    let metered = call(
        &provider_iii,
        "provider::openai::count_tokens",
        json!({
            "model": "gpt-5.2",
            "messages": [{ "role": "user", "content": [{ "type": "text", "text": "hi" }], "timestamp": 1 }],
        }),
    )
    .await
    .expect("count succeeds");
    assert_eq!(metered["estimator"], "metered", "{metered}");
    assert_eq!(metered["tokens"], 1545);

    router_iii.shutdown();
    provider_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn upstream_401_surfaces_as_auth_expired_error_frame() {
    let engine = engine_or_skip!();
    let stub = stub_upstream(STUB_401).await;
    let (router_iii, provider_iii) = boot_stack(&engine.url).await;
    configure_stub_key(&router_iii, &stub.url).await;

    let consumer = register_worker(&engine.url, test_init_options());
    let (writer_ref, frames, pump) = consumer_channel(&consumer).await;
    let res = consumer
        .call(CallRequest {
            function_id: "router::chat".into(),
            payload: json!({
                "writer_ref": writer_ref,
                "model": "gpt-5.2",
                "provider": "openai",
                "messages": [{ "role": "user", "content": [{ "type": "text", "text": "hi" }], "timestamp": 1 }],
            }),
            action: None,
            timeout_ms: Some(30_000),
        })
        .await
        .expect("chat resolves even on upstream failure");
    assert_eq!(res["ok"], false, "chat response: {res}");

    let _ = tokio::time::timeout(Duration::from_secs(5), pump).await;
    let frames = frames.lock().unwrap();
    let last: Value = serde_json::from_str(frames.last().unwrap()).unwrap();
    assert_eq!(last["type"], "error");
    assert_eq!(last["error"]["error_kind"], "auth_expired");

    consumer.shutdown();
    router_iii.shutdown();
    provider_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn refresh_models_reconciles_filtered_live_catalog() {
    let engine = engine_or_skip!();
    let stub = stub_upstream(STUB_SSE).await;
    let (router_iii, provider_iii) = boot_stack(&engine.url).await;
    configure_stub_key(&router_iii, &stub.url).await;
    refresh_and_wait(&router_iii, &provider_iii, "gpt-5.2").await;

    let list = call(
        &router_iii,
        "router::models::list",
        json!({ "provider": "openai" }),
    )
    .await
    .unwrap();
    let models = list["models"].as_array().unwrap().clone();
    let ids: Vec<&str> = models.iter().filter_map(|m| m["id"].as_str()).collect();

    // exactly the filtered live list: the undated alias wins over its dated
    // snapshot, a dated id with no live alias stays, legacy generations and
    // non-chat ids are gone
    assert!(ids.contains(&"gpt-5.2"), "got {ids:?}");
    assert!(
        !ids.contains(&"gpt-5.2-2025-12-11"),
        "dated snapshot should fold into the live alias: {ids:?}"
    );
    assert!(ids.contains(&"gpt-5.4-2026-03-05"), "got {ids:?}");
    assert!(
        !ids.contains(&"o3-mini"),
        "legacy generation should be filtered: {ids:?}"
    );
    assert!(
        !ids.contains(&"text-embedding-3-large"),
        "embedding model should be filtered: {ids:?}"
    );

    let sonnet = models.iter().find(|m| m["id"] == "gpt-5.2").unwrap();
    assert_eq!(sonnet["context_window"], 400_000);
    assert_eq!(sonnet["supports_structured_output"], true);
    assert!(sonnet["pricing"]["input"].as_f64().is_some_and(|p| p > 0.0));
    let dated = models
        .iter()
        .find(|m| m["id"] == "gpt-5.4-2026-03-05")
        .unwrap();
    assert_eq!(dated["context_window"], 1_050_000);
    assert_eq!(dated["max_output_tokens"], 128_000);

    router_iii.shutdown();
    provider_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn provider_redeclares_on_router_ready() {
    let engine = engine_or_skip!();
    let (router_iii, provider_iii) = boot_stack(&engine.url).await;

    // simulate a router restart: drop the first router, boot a fresh one
    router_iii.shutdown();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let router2 = register_worker(&engine.url, test_init_options());
    register_router(router2.clone())
        .await
        .expect("router reboots");

    // router::on-ready → provider re-declares with its persisted token
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let list = call(&router2, "router::provider::list", json!({}))
            .await
            .unwrap();
        let listed = list["providers"]
            .as_array()
            .is_some_and(|p| p.iter().any(|x| x["id"] == "openai"));
        if listed {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "provider never re-declared: {list}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    router2.shutdown();
    provider_iii.shutdown();
}

/// A person adds the key and comes back to talk: no cached "no key" meets them.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_just_added_can_talk_at_once() {
    let engine = engine_or_skip!();
    let (router_iii, _provider_iii) = boot_stack(&engine.url).await;
    let stub = stub_upstream_at(STUB_RESPONSES_SSE, "/v1/responses").await;
    let state = async || {
        call(&router_iii, "router::talk::options", json!({}))
            .await
            .expect("options")["providers"][0]["state"]
            .clone()
    };
    assert_eq!(state().await, "no_key");
    configure_stub_key(&router_iii, &stub.url).await;
    assert_eq!(state().await, "ready");
}
