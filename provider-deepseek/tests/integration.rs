//! Engine-backed integration suite — real engine, real router, real provider,
//! stubbed upstream. Self-skips when no engine is available.
use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_sdk::{CallRequest, IIIClient, register_worker};
use llm_router::register::register_router;
use provider_deepseek::register::register_provider;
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

/// Serves DeepSeek's two endpoints: `GET /models` for discovery and
/// `POST /chat/completions` for generation, the latter with a canned response
/// per test.
struct StubUpstream {
    url: String, // http://addr/chat/completions — what goes in the config slice
    handle: tokio::task::JoinHandle<()>,
}

impl Drop for StubUpstream {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

const STUB_SSE: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello\"}}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":2,\"prompt_cache_hit_tokens\":4,\"prompt_cache_miss_tokens\":8}}\n\ndata: [DONE]\n\n";

const STUB_401: &str = "HTTP/1.1 401 Unauthorized\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{\"error\":{\"message\":\"Authentication Fails\",\"type\":\"authentication_error\",\"code\":\"invalid_request_error\"}}";

/// The `GET /models` payload, in DeepSeek's documented shape. Carries one id
/// the local table knows and one it does not, so discovery is exercised on
/// both paths.
const STUB_MODELS: &str = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{\"object\":\"list\",\"data\":[{\"id\":\"deepseek-flash\",\"object\":\"model\",\"owned_by\":\"deepseek\"},{\"id\":\"deepseek-v4-flash\",\"object\":\"model\",\"owned_by\":\"deepseek\"},{\"id\":\"deepseek-vNext\",\"object\":\"model\",\"owned_by\":\"deepseek\"}]}";

async fn stub_upstream(completions_response: &'static str) -> StubUpstream {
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
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                // The auth-failure stub answers every path the same way, so
                // discovery and generation both see the 401.
                let body = if head.starts_with("GET /models") && completions_response != STUB_401 {
                    STUB_MODELS
                } else {
                    completions_response
                };
                let _ = sock.write_all(body.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    StubUpstream {
        url: format!("http://{addr}/chat/completions"),
        handle,
    }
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
            .is_some_and(|p| p.iter().any(|x| x["id"] == "deepseek"));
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

/// Point the deepseek slice at the stub.
async fn configure_stub_key(router_iii: &IIIClient, stub_url: &str) {
    call(
        router_iii,
        "configuration::set",
        json!({ "id": "llm-router", "value": { "providers": {
            "deepseek": { "api_key": "sk-test", "api_url": stub_url }
        } } }),
    )
    .await
    .expect("config set");
}

/// Discover the catalog and wait until routing can see it — the declaration
/// carries no models and the slice is credential-gated, so tests that route by
/// catalog ownership must configure a key and refresh first.
async fn refresh_and_wait(router_iii: &IIIClient, provider_iii: &IIIClient, expect_id: &str) {
    let res = call(
        provider_iii,
        "provider::deepseek::refresh_models",
        json!({}),
    )
    .await
    .expect("refresh succeeds");
    assert_eq!(res["ok"], true, "refresh response: {res}");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let list = call(
            router_iii,
            "router::models::list",
            json!({ "provider": "deepseek" }),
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
async fn provider_registers_with_persisted_token_and_credential_gated_catalog() {
    // A real key exported on the host would leak into the in-process router's
    // env-var fallback and defeat the no-credential assertions below.
    // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
    unsafe { std::env::remove_var("DEEPSEEK_API_KEY") };
    let engine = engine_or_skip!();
    let (router_iii, provider_iii) = boot_stack(&engine.url).await;

    // No static slice + credential gating: an explicit refresh with no key
    // configured reconciles an empty slice without ever calling the upstream
    // (deterministic — the boot-time refresh may still be in flight).
    let res = call(
        &provider_iii,
        "provider::deepseek::refresh_models",
        json!({}),
    )
    .await
    .expect("refresh succeeds");
    assert_eq!(res["ok"], true, "refresh response: {res}");
    assert_eq!(res["count"], 0, "no key → empty reconcile: {res}");
    let list = call(
        &router_iii,
        "router::models::list",
        json!({ "provider": "deepseek" }),
    )
    .await
    .unwrap();
    let ids: Vec<&str> = list["models"]
        .as_array()
        .map(|a| a.iter().filter_map(|m| m["id"].as_str()).collect())
        .unwrap_or_default();
    assert!(ids.is_empty(), "catalog empty without a key, got {ids:?}");

    // The registration token lands in the provider's state scope; the write
    // races provider visibility (the router lists the provider before the
    // register response returns), so poll.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let token = call(
            &provider_iii,
            "state::get",
            json!({ "scope": "provider-deepseek", "key": "registration_token" }),
        )
        .await
        .unwrap();
        if token.as_str().is_some_and(|t| !t.is_empty()) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "token never persisted, got {token}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    router_iii.shutdown();
    provider_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn direct_stream_refuses_choices_it_cannot_apply() {
    let engine = engine_or_skip!();
    let stub = stub_upstream(STUB_SSE).await;
    let (router, provider) = boot_stack(&engine.url).await;
    configure_stub_key(&router, &stub.url).await;
    refresh_and_wait(&router, &provider, "deepseek-flash").await;
    let consumer = register_worker(&engine.url, test_init_options());
    let stream = "provider::deepseek::stream";
    let tools =
        json!([{"name": "todo::add", "description": "Add", "parameters": {"type": "object"}}]);

    // A refusal must leave the writer available to the next, valid call.
    for (choice, offered) in [(json!("none"), json!([])), (json!("auto"), tools.clone())] {
        let (writer, frames, pump) = consumer_channel(&consumer).await;
        let mut request = json!({
            "writer_ref": writer, "model": "deepseek-flash", "tools": tools,
            "messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}], "timestamp": 1}],
        });
        for refused in [
            json!("required"),
            json!({"function_id": "todo::add"}),
            json!("none"),
        ] {
            request["tool_choice"] = refused;
            let error = call(&consumer, stream, request.clone())
                .await
                .expect_err("unsupported choice");
            assert!(
                matches!(&error, iii_sdk::errors::Error::Remote { code, message, .. }
                if code == "provider/invalid_request" && message.contains("tool_choice")),
                "{error:?}"
            );
        }
        request["tool_choice"] = choice;
        request["tools"] = offered;
        // An allowed choice must still pass through the media check.
        let mut media = request.clone();
        media["messages"][0]["content"][0] =
            json!({"type": "audio", "mime": "audio/wav", "data": "c2VjcmV0"});
        let error = call(&consumer, stream, media)
            .await
            .expect_err("unsupported audio");
        assert!(
            matches!(&error, iii_sdk::errors::Error::Remote { code, message, .. }
                if code == "provider/invalid_request" && message.contains("messages[0].content[0]")
                    && !message.contains("c2VjcmV0")),
            "{error:?}"
        );
        let ack = call(&consumer, stream, request)
            .await
            .expect("choice is a no-op");
        assert_eq!(ack["ok"], true);
        tokio::time::timeout(Duration::from_secs(5), pump)
            .await
            .unwrap()
            .unwrap();
        let frames = frames.lock().unwrap();
        let last: Value = serde_json::from_str(frames.last().unwrap()).unwrap();
        assert_eq!(last["type"], "done", "{last}");
    }
    consumer.shutdown();
    provider.shutdown();
    router.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_streams_end_to_end_with_cost_fill() {
    let engine = engine_or_skip!();
    let stub = stub_upstream(STUB_SSE).await;
    let (router_iii, provider_iii) = boot_stack(&engine.url).await;
    configure_stub_key(&router_iii, &stub.url).await;
    // catalog-ownership routing needs the discovered slice in place
    refresh_and_wait(&router_iii, &provider_iii, "deepseek-flash").await;

    let consumer = register_worker(&engine.url, test_init_options());
    let (writer_ref, frames, pump) = consumer_channel(&consumer).await;
    let res = consumer
        .call(CallRequest {
            function_id: "router::chat".into(),
            payload: json!({
                "writer_ref": writer_ref,
                "model": "deepseek-flash",
                "messages": [{ "role": "user", "content": [{ "type": "text", "text": "hi" }], "timestamp": 1 }],
            }),
            action: None,
            timeout_ms: Some(30_000),
        })
        .await
        .expect("chat succeeds");
    assert_eq!(res["ok"], true, "chat response: {res}");
    assert_eq!(res["provider"], "deepseek");
    assert_eq!(res["stop_reason"], "end");
    // the router filled cost_usd from the discovered pricing (12 in + 2 out)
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
    // DeepSeek's own cache-split spelling survived the whole path: the hit
    // slice is cache_read and `input` is the miss slice, so the router billed
    // each of the 12 prompt tokens exactly once.
    assert_eq!(last["message"]["usage"]["cache_read"], 4);
    assert_eq!(last["message"]["usage"]["input"], 8);

    consumer.shutdown();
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
                "model": "deepseek-flash",
                "provider": "deepseek",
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
async fn refresh_models_discovers_the_live_catalog() {
    let engine = engine_or_skip!();
    let stub = stub_upstream(STUB_SSE).await;
    let (router_iii, provider_iii) = boot_stack(&engine.url).await;
    configure_stub_key(&router_iii, &stub.url).await;
    refresh_and_wait(&router_iii, &provider_iii, "deepseek-flash").await;

    let list = call(
        &router_iii,
        "router::models::list",
        json!({ "provider": "deepseek" }),
    )
    .await
    .unwrap();
    let models = list["models"].as_array().unwrap().clone();
    let ids: Vec<&str> = models.iter().filter_map(|m| m["id"].as_str()).collect();

    // exactly what the upstream listed — including the id the local metadata
    // table does not know
    assert_eq!(
        ids,
        ["deepseek-flash", "deepseek-v4-flash", "deepseek-vNext"],
        "got {ids:?}"
    );

    // the known row carries the hand-maintained metadata — a row keyed on
    // the retired `deepseek-v4-flash` left the live flash id on the 65K/8K
    // unknown-model defaults — and the retired alias keeps its own id while
    // borrowing that row's metadata
    let flash = models.iter().find(|m| m["id"] == "deepseek-flash").unwrap();
    assert_eq!(flash["display_name"], "DeepSeek V4.1 Flash");
    assert_eq!(flash["context_window"], 1_000_000);
    assert_eq!(flash["max_output_tokens"], 384_000);
    assert_eq!(flash["supports_structured_output"], false);
    assert_eq!(flash["supports_thinking"], true);
    assert_eq!(flash["supports_xhigh"], true);
    assert_eq!(flash["pricing"]["input"], 0.30, "peak list price");
    let alias = models
        .iter()
        .find(|m| m["id"] == "deepseek-v4-flash")
        .unwrap();
    assert_eq!(alias["context_window"], 1_000_000, "alias must not degrade");
    assert_eq!(alias["pricing"], flash["pricing"]);

    // the unknown row survives on conservative defaults rather than vanishing
    let next = models.iter().find(|m| m["id"] == "deepseek-vNext").unwrap();
    assert_eq!(next["context_window"], 65_536);
    assert!(next.get("pricing").is_none() || next["pricing"].is_null());

    router_iii.shutdown();
    provider_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn provider_redeclares_on_router_ready() {
    let engine = engine_or_skip!();
    let (router_iii, provider_iii) = boot_stack(&engine.url).await;

    // simulate a router restart that LOST its registry: wipe the persisted
    // record so only a real re-declare (router::on-ready → on_router_ready →
    // declare_and_refresh) can bring the provider back — a durable-registry
    // restore alone must not satisfy this test.
    router_iii.shutdown();
    call(
        &provider_iii,
        "state::set",
        json!({ "scope": "llm-router", "key": "registry", "value": {} }),
    )
    .await
    .expect("wipe persisted registry");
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
            .is_some_and(|p| p.iter().any(|x| x["id"] == "deepseek"));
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
